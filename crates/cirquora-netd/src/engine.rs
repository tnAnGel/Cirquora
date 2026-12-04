//! The shared wrapper around a [`NetBackend`] that ENFORCES the order invariant.
//!
//! Two layers:
//! * guarded primitives (`arm_protection`, `prepare`, `block`, ...): validate input, check measured
//!   preconditions (`prepare` with `ip_protection` is refused unless the kill switch is armed; `disarm` is
//!   refused while the tunnel is up; ...), run the backend op with a fresh [`OpCtx`], persist/clear the plan.
//!   The privileged server dispatches every request through these, so a buggy or malicious controller cannot
//!   open a window.
//! * flows (`connect`, `disconnect`, `tor_unusable`, `tor_usable`, `set_protection`): the sequences with
//!   rollback to the SAFE side.
//!
//! Engine is stateless w.r.t. the OS: it measures via `backend.status()` instead of remembering.

use crate::backend::{NetBackend, SharedBackend};
use crate::config::IdentityPin;
use crate::error::{NetdError, Result};
use crate::exec::{CommandRunner, OpCtx, SystemRunner};
use crate::proto::*;
use crate::store::{MemStore, StateStore};
use crate::tunfd::TunEndpoint;
use std::fmt;
use std::sync::Arc;

pub struct Engine {
    backend: SharedBackend,
    dry_run: bool,
    runner: Arc<dyn CommandRunner>,
    store: Arc<dyn StateStore>,
    lock: tokio::sync::Mutex<()>,
    pin: IdentityPin,
    /// Production: a plan naming an engine identity is refused when the install pinned none.
    require_pin: bool,
    /// The tunnel plan last prepared successfully (cleared by teardown/disarm/restore): what `reconcile` repairs.
    last_plan: std::sync::Mutex<Option<NetPlan>>,
}

/// How long `restore` waits for an operation in flight before it proceeds anyway (emergency path: a hung
/// backend call must never keep the user from getting the network back).
pub const RESTORE_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Result of the boot-time / startup re-arm.
#[derive(Debug)]
pub enum Reapply {
    /// Nothing persisted: nothing to re-arm.
    Nothing,
    /// The persisted plan was applied in posture `Blocking`.
    Rearmed(OpReport),
    /// Re-arming the persisted plan FAILED (`cause`); the minimal emergency default-deny was installed instead
    /// (`installed` is its result; `Err` = even that failed: the machine may be OPEN). Callers must exit non-zero
    /// (one-shot) / log loudly (service).
    EmergencyBlock {
        cause: NetdError,
        installed: Result<OpReport>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectOutcome {
    /// Posture after connect: `Blocking` (protected; call `tor_usable` when Tor is ready) or `Disarmed`
    /// (session without kill switch).
    pub posture: Posture,
    pub report: ProtectionReport,
    pub ops: Vec<OpReport>,
}

/// A failed flow. `posture` is the MEASURED kill-switch posture after the rollback (`None` = could not be
/// measured: treat as `ProtectionState::Unavailable` and offer "Restore network").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowError {
    pub step: &'static str,
    pub cause: NetdError,
    pub posture: Option<Posture>,
}

impl fmt::Display for FlowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} failed: {} (protection posture: {:?})",
            self.step, self.cause, self.posture
        )
    }
}
impl std::error::Error for FlowError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisconnectOptions {
    /// Remove the kill switch at the end (normal disconnect). `false`: tear the tunnel down but keep the
    /// network blocked.
    pub disarm: bool,
    /// Afterwards run the stateless `restore` too (`--restore-network`).
    pub full_restore: bool,
}

impl Default for DisconnectOptions {
    fn default() -> Self {
        Self {
            disarm: true,
            full_restore: false,
        }
    }
}

impl Engine {
    pub fn new(backend: SharedBackend) -> Self {
        Self {
            backend,
            dry_run: false,
            runner: Arc::new(SystemRunner),
            store: Arc::new(MemStore::default()),
            lock: tokio::sync::Mutex::new(()),
            pin: IdentityPin::default(),
            require_pin: false,
            last_plan: std::sync::Mutex::new(None),
        }
    }
    /// Pin the engine egress identity (`netd.json`): plans naming another identity are rejected.
    pub fn with_identity_pin(mut self, pin: IdentityPin) -> Self {
        self.pin = pin;
        self
    }
    /// Refuse plans that name an engine identity while no pin is configured (production helper; tests that
    /// drive the engine directly leave it off).
    pub fn with_require_pin(mut self, on: bool) -> Self {
        self.require_pin = on;
        self
    }
    pub fn dry_run(mut self, on: bool) -> Self {
        self.dry_run = on;
        self
    }
    pub fn with_runner(mut self, r: Arc<dyn CommandRunner>) -> Self {
        self.runner = r;
        self
    }
    pub fn with_store(mut self, s: Arc<dyn StateStore>) -> Self {
        self.store = s;
        self
    }
    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }
    pub fn backend_name(&self) -> &'static str {
        self.backend.name()
    }
    pub fn store(&self) -> &Arc<dyn StateStore> {
        &self.store
    }
    fn ctx(&self) -> OpCtx {
        OpCtx::new(self.dry_run, self.runner.clone())
    }
    fn done(&self, op: &str, ctx: &OpCtx, o: crate::backend::OpOutcome) -> OpReport {
        OpReport {
            op: op.into(),
            changed: o.changed,
            dry_run: self.dry_run,
            commands: ctx.take_log(),
            notes: o.notes,
        }
    }

    // ---- guarded primitives ------------------------------------------------------------------

    pub async fn capabilities(&self) -> Result<Capabilities> {
        let _g = self.lock.lock().await;
        self.backend.capabilities(&self.ctx()).await
    }

    pub async fn status(&self) -> Result<NetStatus> {
        let _g = self.lock.lock().await;
        self.backend.status(&self.ctx()).await
    }

    pub async fn verify(&self) -> Result<ProtectionReport> {
        let _g = self.lock.lock().await;
        let mut r = self.backend.verify(&self.ctx()).await?;
        if self.dry_run {
            r = ProtectionReport::unmeasured();
        }
        Ok(r)
    }

    /// Measured status for guards; `None` in dry-run (nothing can be measured, guards are skipped).
    async fn guard_status(&self, ctx: &OpCtx) -> Result<Option<NetStatus>> {
        if self.dry_run {
            return Ok(None);
        }
        Ok(Some(self.backend.status(ctx).await?))
    }

    /// Engine identity check on EVERY plan (arm, prepare, boot re-arm, reconcile): the identity must be what the install pinned,
    /// and a production helper without a pin refuses identity-bearing plans outright.
    fn check_identity(&self, id: &ProcessIdentity) -> Result<()> {
        if self.require_pin && self.pin.is_empty() {
            return Err(NetdError::Invalid(
                "no engine identity is pinned in netd.json: refusing a plan that exempts a process from the kill \
                 switch (pin the dedicated engine account first)"
                    .into(),
            ));
        }
        self.pin.check(id)
    }

    fn check_protection(&self, plan: &ProtectionPlan) -> Result<()> {
        plan.validate()?;
        crate::validate::validate_tun_name_for(self.backend.name(), &plan.tun_name)?;
        self.check_identity(&plan.identity)
    }

    fn check_net(&self, plan: &NetPlan) -> Result<()> {
        plan.validate()?;
        crate::validate::validate_tun_name_for(self.backend.name(), &plan.tun_name)?;
        self.check_identity(&plan.identity)
    }

    pub async fn arm_protection(&self, plan: &ProtectionPlan) -> Result<OpReport> {
        self.check_protection(plan)?;
        let _g = self.lock.lock().await;
        let ctx = self.ctx();
        if !self.dry_run {
            // Persist first: if we crash right after arming, the boot-time re-arm knows the plan.
            let mut p = plan.clone();
            p.permit_tunnel = false;
            self.store.save(&p)?;
        }
        let o = self.backend.arm_protection(plan, &ctx).await?;
        Ok(self.done("arm_protection", &ctx, o))
    }

    pub async fn update_relay_allowlist(&self, relays: &[RelayAddr]) -> Result<OpReport> {
        validate_relays_pub(relays)?;
        let _g = self.lock.lock().await;
        let ctx = self.ctx();
        if let Some(s) = self.guard_status(&ctx).await? {
            if s.posture == Posture::Disarmed {
                return Err(NetdError::Order("protection is not armed".into()));
            }
        }
        let o = self.backend.update_relay_allowlist(relays, &ctx).await?;
        if !self.dry_run {
            if let Some(mut p) = self.store.load()? {
                p.relay_allowlist = relays.to_vec();
                self.store.save(&p)?;
            }
        }
        Ok(self.done("update_relay_allowlist", &ctx, o))
    }

    pub async fn block(&self) -> Result<OpReport> {
        let _g = self.lock.lock().await;
        let ctx = self.ctx();
        if let Some(s) = self.guard_status(&ctx).await? {
            if s.posture == Posture::Disarmed {
                return Err(NetdError::Order("block: protection is not armed".into()));
            }
        }
        let o = self.backend.block(&ctx).await?;
        Ok(self.done("block", &ctx, o))
    }

    pub async fn unblock(&self) -> Result<OpReport> {
        let _g = self.lock.lock().await;
        let ctx = self.ctx();
        if let Some(s) = self.guard_status(&ctx).await? {
            if s.posture == Posture::Disarmed {
                return Err(NetdError::Order("unblock: protection is not armed".into()));
            }
        }
        let o = self.backend.unblock(&ctx).await?;
        Ok(self.done("unblock", &ctx, o))
    }

    pub async fn prepare(&self, plan: &NetPlan) -> Result<OpReport> {
        self.check_net(plan)?;
        let _g = self.lock.lock().await;
        let ctx = self.ctx();
        if plan.ip_protection {
            if let Some(s) = self.guard_status(&ctx).await? {
                if s.posture == Posture::Disarmed {
                    return Err(NetdError::Order(
                        "prepare refused: ip_protection is requested but the kill switch is not armed \
                         (rules before TUN/routes)"
                            .into(),
                    ));
                }
            }
        }
        let o = self.backend.prepare(plan, &ctx).await?;
        if !self.dry_run {
            *self.last_plan.lock().unwrap() = Some(plan.clone());
        }
        Ok(self.done("prepare", &ctx, o))
    }

    pub async fn teardown(&self) -> Result<OpReport> {
        let _g = self.lock.lock().await;
        let ctx = self.ctx();
        let o = self.backend.teardown(&ctx).await?;
        *self.last_plan.lock().unwrap() = None;
        Ok(self.done("teardown", &ctx, o))
    }

    pub async fn disarm(&self, allow_tunnel_up: bool) -> Result<OpReport> {
        let _g = self.lock.lock().await;
        let ctx = self.ctx().with_allow_tunnel_up(allow_tunnel_up);
        if !allow_tunnel_up {
            if let Some(s) = self.guard_status(&ctx).await? {
                if s.tunnel_present() {
                    return Err(NetdError::Order(
                        "disarm refused: the tunnel is still up (teardown first)".into(),
                    ));
                }
            }
        }
        let o = self.backend.disarm(&ctx).await?;
        if !self.dry_run {
            self.store.clear()?;
            if !allow_tunnel_up {
                *self.last_plan.lock().unwrap() = None;
            }
        }
        Ok(self.done("disarm", &ctx, o))
    }

    /// Emergency, always allowed. Clears the persisted plan even when parts of the cleanup failed
    /// (the user explicitly asked for their network back; errors are in the report).
    pub async fn restore(&self) -> Result<RestoreReport> {
        // Do not queue behind a hung operation forever: after RESTORE_LOCK_WAIT the emergency proceeds.
        let _g = match tokio::time::timeout(RESTORE_LOCK_WAIT, self.lock.lock()).await {
            Ok(g) => Some(g),
            Err(_) => {
                tracing::error!(
                    "restore: another operation holds the engine lock for {}s; proceeding without it",
                    RESTORE_LOCK_WAIT.as_secs()
                );
                None
            }
        };
        let ctx = self.ctx();
        let res = self.backend.restore(&ctx).await;
        if !self.dry_run {
            let _ = self.store.clear();
            *self.last_plan.lock().unwrap() = None;
        }
        let mut r = res?;
        r.dry_run = self.dry_run;
        r.commands = ctx.take_log();
        Ok(r)
    }

    /// After a reboot / helper restart: re-arm the persisted plan in posture `Blocking` (fail closed until
    /// a daemon asks otherwise). Returns `None` when nothing is persisted.
    pub async fn reapply_persisted(&self) -> Result<Option<OpReport>> {
        // Take the lock FIRST: a concurrent disarm/restore (user turning protection off) holds it while it removes
        // the rules and clears the store, so a fast-check re-arm that was already on its way cannot resurrect a
        // plan that was just cleared (it re-reads the store after the lock).
        let _g = self.lock.lock().await;
        self.store.check_helper_version()?;
        let Some(persisted) = self.store.load_persisted()? else {
            return Ok(None);
        };
        let mut plan = persisted.plan;
        // A persisted plan naming an identity the install did not pin is not applied (fail closed by caller).
        self.check_protection(&plan)?;
        plan.permit_tunnel = false;
        let ctx = self.ctx();
        let o = self.backend.arm_protection(&plan, &ctx).await?;
        Ok(Some(self.done("arm_protection", &ctx, o)))
    }

    /// FAIL-CLOSED boot re-arm: apply the persisted plan; if that fails for ANY reason (corrupt, rolled-back,
    /// newer-format or rejected state, backend error) install the minimal emergency default-deny instead, so a
    /// failed re-arm never leaves the machine open. See [`Reapply`].
    pub async fn reapply_or_block(&self) -> Reapply {
        match self.reapply_persisted().await {
            Ok(None) => Reapply::Nothing,
            Ok(Some(r)) => Reapply::Rearmed(r),
            Err(cause) => {
                tracing::error!(
                    "FAIL-CLOSED: re-arming the persisted protection failed ({cause}); installing the emergency default-deny"
                );
                let installed = self.emergency_block().await;
                Reapply::EmergencyBlock { cause, installed }
            }
        }
    }

    /// Install the minimal emergency default-deny (loopback + DHCP/ARP/ND only), independent of any plan.
    pub async fn emergency_block(&self) -> Result<OpReport> {
        let _g = self.lock.lock().await;
        let ctx = self.ctx();
        let o = self.backend.emergency_block(&ctx).await?;
        Ok(self.done("emergency_block", &ctx, o))
    }

    /// Hand the prepared TUN to the controller (see `tunfd`). Refused unless the tunnel is up.
    pub async fn open_tun(&self) -> Result<(TunEndpoint, u16)> {
        if self.dry_run {
            return Err(NetdError::Unsupported(
                "dry-run: no TUN to hand over".into(),
            ));
        }
        let _g = self.lock.lock().await;
        let ctx = self.ctx();
        let st = self.backend.status(&ctx).await?;
        if !st.tun_up {
            return Err(NetdError::Order(
                "tun_handoff refused: the tunnel is not prepared (prepare first)".into(),
            ));
        }
        let ep = self.backend.open_tun(&ctx).await?;
        let mtu = self
            .last_plan
            .lock()
            .unwrap()
            .as_ref()
            .map(|p| p.mtu)
            .unwrap_or(1500);
        Ok((ep, mtu))
    }

    /// Cheap self-check used by the helper's periodic loop: one `status`; a deep `verify` only when
    /// `deep` (every Nth tick) or when the cheap view already shows a problem. See [`Engine::reconcile`].
    pub async fn reconcile_tick(&self, deep: bool) -> Result<ReconcileReport> {
        self.reconcile_inner(deep).await
    }

    /// The once-per-second liveness check: ONE cheap backend measurement (`nft list table`). `None` = the kill
    /// switch is in place (nothing to do); `Some(report)` = it was gone and the full reconcile path ran (re-arm in
    /// posture `Blocking` from the persisted plan, else the emergency default-deny).
    pub async fn fast_check(&self) -> Result<Option<ReconcileReport>> {
        if self.dry_run {
            return Ok(None);
        }
        let ctx = self.ctx();
        if self.backend.quick_posture(&ctx).await? != Posture::Disarmed {
            return Ok(None);
        }
        // Disarmed: only a problem when a plan is persisted (nothing persisted = protection is not wanted).
        if self.store.load_persisted()?.is_none() {
            return Ok(None);
        }
        Ok(Some(self.reconcile_inner(false).await?))
    }

    /// Re-measure after wake-from-sleep / gateway or interface change / foreign firewall reload and repair, ALWAYS
    /// on the safe side: a vanished kill switch is re-armed in `Blocking` (never `Armed`), drifted routes/DNS are
    /// re-prepared with the last plan (prepare is idempotent), a vanished TUN is re-created (the controller then
    /// has to `tun_handoff` again: `tun_recreated`).
    pub async fn reconcile(&self) -> Result<ReconcileReport> {
        self.reconcile_inner(true).await
    }

    async fn reconcile_inner(&self, deep: bool) -> Result<ReconcileReport> {
        let mut rep = ReconcileReport::default();
        if self.dry_run {
            rep.notes.push("dry-run: nothing measured".into());
            return Ok(rep);
        }
        let mut st = self.status().await?;
        if st.posture == Posture::Disarmed {
            match self.store.load_persisted() {
                Ok(Some(_)) => match self.reapply_or_block().await {
                    Reapply::Rearmed(_) => {
                        rep.rearmed = true;
                        rep.notes
                            .push("kill switch was gone: re-armed in posture blocking".into());
                    }
                    Reapply::EmergencyBlock { cause, installed } => {
                        rep.errors.push(format!(
                            "re-arm failed ({cause}); emergency default-deny {}",
                            if installed.is_ok() {
                                "installed"
                            } else {
                                "FAILED"
                            }
                        ));
                    }
                    Reapply::Nothing => {}
                },
                Ok(None) => {}
                Err(e) => {
                    rep.errors.push(format!(
                        "persisted state unusable ({e}); installing the emergency default-deny"
                    ));
                    if let Err(e2) = self.emergency_block().await {
                        rep.errors
                            .push(format!("emergency default-deny failed: {e2}"));
                    }
                }
            }
            st = self.status().await?;
        }
        rep.posture = Some(st.posture);
        let plan = self.last_plan.lock().unwrap().clone();
        let Some(plan) = plan else {
            return Ok(rep);
        };
        let cheap_ok = st.tun_up
            && (!plan.default_route_via_tun || st.routes_installed)
            && (!plan.dns_redirect || st.dns_installed);
        let mut drift = !cheap_ok;
        let mut tun_up = st.tun_up;
        if !drift && deep {
            let v = self.verify().await?;
            tun_up = v.tun_up;
            drift = !v.tun_up
                || (plan.default_route_via_tun && !v.routes_ok)
                || (plan.dns_redirect && !v.dns_ok)
                || v.leaks.iter().any(|l| l.kind == LeakKind::RouteBypass);
        }
        if drift {
            match self.prepare(&plan).await {
                Ok(_) => {
                    rep.reprepared = true;
                    rep.tun_recreated = !tun_up;
                    rep.notes
                        .push("routes/DNS/TUN drifted: prepare re-run".into());
                }
                Err(e) => rep.errors.push(format!("re-prepare failed: {e}")),
            }
        }
        Ok(rep)
    }

    // ---- flows -------------------------------------------------------------------------------

    /// Best-effort measured posture; `None` when the helper does not answer.
    async fn measured_posture(&self) -> Option<Posture> {
        self.status().await.ok().map(|s| s.posture)
    }

    /// Roll back to the SAFE side after a failed connect step: remove partial tunnel state (safe: deny
    /// rules stay), make sure an armed kill switch is in `Blocking`, never disarm.
    async fn rollback_connect(&self) -> Option<Posture> {
        let _ = self.teardown().await;
        match self.measured_posture().await {
            Some(Posture::Armed) => {
                let _ = self.block().await;
                self.measured_posture().await
            }
            other => other,
        }
    }

    /// Connect: arm (if `plan.ip_protection`) -> prepare -> verify. Leaves the kill switch in `Blocking`
    /// (Tor is not ready yet); call [`Engine::tor_usable`] once lanes are alive.
    pub async fn connect(&self, plan: &NetPlan) -> std::result::Result<ConnectOutcome, FlowError> {
        let mut ops = vec![];
        let fail = |step, cause, posture| FlowError {
            step,
            cause,
            posture,
        };
        if let Err(e) = plan.validate() {
            return Err(fail("validate", e, self.measured_posture().await));
        }
        if plan.ip_protection {
            match self.arm_protection(&plan.protection_plan(false)).await {
                Ok(r) => ops.push(r),
                Err(e) => {
                    // The failure may have happened after the rules were applied: make it safe.
                    let p = self.rollback_connect().await;
                    return Err(fail("arm_protection", e, p));
                }
            }
        }
        match self.prepare(plan).await {
            Ok(r) => ops.push(r),
            Err(e) => {
                let p = self.rollback_connect().await;
                return Err(fail("prepare", e, p));
            }
        }
        let report = match self.verify().await {
            Ok(r) => r,
            Err(e) => {
                let p = self.rollback_connect().await;
                return Err(fail("verify", e, p));
            }
        };
        if !self.dry_run {
            let exp = Expectation::for_plan(
                plan,
                if plan.ip_protection {
                    Some(Posture::Blocking)
                } else {
                    Some(Posture::Disarmed)
                },
            );
            let why = report.why_not(&exp);
            if !why.is_empty() {
                let p = self.rollback_connect().await;
                return Err(fail(
                    "verify",
                    NetdError::backend("verify", why.join("; ")),
                    p,
                ));
            }
        }
        Ok(ConnectOutcome {
            posture: if plan.ip_protection {
                Posture::Blocking
            } else {
                Posture::Disarmed
            },
            report,
            ops,
        })
    }

    /// Disconnect in reverse order: block -> teardown -> disarm (-> restore). A failing step stops the flow
    /// with the kill switch still armed.
    pub async fn disconnect(
        &self,
        opts: DisconnectOptions,
    ) -> std::result::Result<Vec<OpReport>, FlowError> {
        let mut ops = vec![];
        let armed = if self.dry_run {
            true
        } else {
            match self.status().await {
                Ok(s) => s.posture != Posture::Disarmed,
                // Unknown: assume armed (the safe assumption: never skip protecting steps).
                Err(_) => true,
            }
        };
        if armed {
            match self.block().await {
                Ok(r) => ops.push(r),
                // Not armed after all (status raced / unknown): continue, teardown is safe.
                Err(NetdError::Order(_)) => {}
                Err(e) => {
                    return Err(FlowError {
                        step: "block",
                        cause: e,
                        posture: self.measured_posture().await,
                    })
                }
            }
        }
        match self.teardown().await {
            Ok(r) => ops.push(r),
            Err(e) => {
                return Err(FlowError {
                    step: "teardown",
                    cause: e,
                    posture: self.measured_posture().await,
                })
            }
        }
        if armed && opts.disarm {
            match self.disarm(false).await {
                Ok(r) => ops.push(r),
                Err(e) => {
                    return Err(FlowError {
                        step: "disarm",
                        cause: e,
                        posture: self.measured_posture().await,
                    })
                }
            }
        }
        if opts.full_restore {
            match self.restore().await {
                Ok(r) => ops.push(OpReport {
                    op: "restore".into(),
                    changed: !r.already_clean,
                    dry_run: r.dry_run,
                    commands: r.commands,
                    notes: r.removed,
                }),
                Err(e) => {
                    return Err(FlowError {
                        step: "restore",
                        cause: e,
                        posture: self.measured_posture().await,
                    })
                }
            }
        }
        Ok(ops)
    }

    /// Tor is not usable (bootstrapping, crash, 0 live lanes): stop permitting the TUN. No-op error
    /// `Order` (not armed) is returned when protection is off (traffic is not blocked then).
    pub async fn tor_unusable(&self) -> Result<OpReport> {
        self.block().await
    }

    /// Tor carries traffic: permit the TUN and MEASURE that the posture is `Armed`. If the measurement
    /// disagrees the TUN is blocked again and the error is returned (fail closed).
    pub async fn tor_usable(&self) -> std::result::Result<OpReport, FlowError> {
        let r = match self.unblock().await {
            Ok(r) => r,
            Err(e) => {
                return Err(FlowError {
                    step: "unblock",
                    cause: e,
                    posture: self.measured_posture().await,
                })
            }
        };
        if self.dry_run {
            return Ok(r);
        }
        match self.verify().await {
            Ok(rep) if rep.measured && rep.posture == Posture::Armed && rep.leaks.is_empty() => {
                Ok(r)
            }
            other => {
                let _ = self.block().await;
                let cause = match other {
                    Ok(rep) => NetdError::backend(
                        "verify",
                        format!(
                            "after unblock: posture {:?}, {} leaks",
                            rep.posture,
                            rep.leaks.len()
                        ),
                    ),
                    Err(e) => e,
                };
                Err(FlowError {
                    step: "verify",
                    cause,
                    posture: self.measured_posture().await,
                })
            }
        }
    }

    /// Toggle the kill switch during a connected session (the UI confirms disabling).
    /// Enabling arms with `permit_tunnel = tunnel_carrying_traffic` (no interruption of working traffic) and
    /// verifies; disabling disarms while the tunnel stays up (no leak: all traffic is in the TUN).
    pub async fn set_protection(
        &self,
        enable: bool,
        plan: &ProtectionPlan,
        tunnel_carrying_traffic: bool,
    ) -> std::result::Result<OpReport, FlowError> {
        if enable {
            let mut p = plan.clone();
            p.permit_tunnel = tunnel_carrying_traffic;
            let r = self.arm_protection(&p).await.map_err(|e| FlowError {
                step: "arm_protection",
                cause: e,
                posture: None,
            })?;
            if !self.dry_run {
                let want = if tunnel_carrying_traffic {
                    Posture::Armed
                } else {
                    Posture::Blocking
                };
                let ok = matches!(self.verify().await, Ok(rep) if rep.measured && rep.posture == want && rep.satisfies(&Expectation { protection: true, posture: Some(want), ..Default::default() }));
                if !ok {
                    let _ = self.block().await;
                    return Err(FlowError {
                        step: "verify",
                        cause: NetdError::backend("verify", "kill switch not measured as armed"),
                        posture: self.measured_posture().await,
                    });
                }
            }
            self.record_protection(true, Some(&plan.relay_allowlist));
            Ok(r)
        } else {
            let r = self.disarm(true).await.map_err(|e| FlowError {
                step: "disarm",
                cause: e,
                posture: None,
            })?;
            self.record_protection(false, None);
            Ok(r)
        }
    }

    /// Keep the remembered plan in step with a runtime protection toggle: `reconcile` re-runs `prepare(last_plan)`,
    /// which is refused when `ip_protection` is set but the kill switch is not armed (and the other way round
    /// would forget a requirement). A fresh relay list (when enabling) replaces the stored one.
    fn record_protection(&self, enable: bool, relays: Option<&[RelayAddr]>) {
        if self.dry_run {
            return;
        }
        if let Some(p) = self.last_plan.lock().unwrap().as_mut() {
            p.ip_protection = enable;
            if let Some(r) = relays {
                p.relay_allowlist = r.to_vec();
            }
        }
    }
}

fn validate_relays_pub(r: &[RelayAddr]) -> Result<()> {
    crate::validate::validate_relays(r)
}

/// Engine needs `NetBackend` only through the trait object.
impl<B: NetBackend + 'static> From<Arc<B>> for Engine {
    fn from(b: Arc<B>) -> Self {
        Engine::new(b)
    }
}
