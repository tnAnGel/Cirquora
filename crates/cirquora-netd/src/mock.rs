//! In-memory backend with an event log and a model of the packet-permit state, used by the orchestrator
//! tests and by this crate's invariant tests.
//!
//! Model: the machine's *direct* (non-Tor) traffic is permitted iff the kill switch is not installed
//! (`fw == Disarmed`) and the default route does not (yet) point into the TUN. A session that asked for
//! protection (`intent_protected`, set by `prepare` of a plan with `ip_protection`, or by `arm_protection`)
//! must never be in a state where direct traffic is permitted: every state change records a [`LeakRecord`]
//! when it is. `prepare`/`teardown` are modelled as sub-steps (TUN, routes, DNS) because that is where real
//! backends have windows, and faults can be injected between sub-steps.

use crate::backend::{NetBackend, OpOutcome};
use crate::error::{NetdError, Result};
use crate::exec::{Cmd, OpCtx};
use crate::proto::*;
use async_trait::async_trait;
use cirquora_core::Ipv6Policy;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FaultWhen {
    /// Fail before any effect.
    Before,
    /// Fail after sub-step `k` (0-based) of the operation was applied (partial effect).
    AfterSubstep(usize),
    /// The whole effect was applied but an error is reported (e.g. verification timeout).
    After,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub op: String,
    /// 1-based index of the call of this op that fails.
    pub nth: usize,
    pub when: FaultWhen,
}

impl Fault {
    pub fn new(op: &str, nth: usize, when: FaultWhen) -> Self {
        Self {
            op: op.into(),
            nth,
            when,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockState {
    pub fw: Posture,
    pub relays: Vec<RelayAddr>,
    pub ipv6_blocked: bool,
    pub tun_up: bool,
    pub tun_name: Option<String>,
    pub routes: bool,
    pub dns: bool,
    /// The current session asked for protection.
    pub intent_protected: bool,
    pub plan_routes: bool,
    pub plan_dns: bool,
}

impl MockState {
    fn new() -> Self {
        Self {
            fw: Posture::Disarmed,
            relays: vec![],
            ipv6_blocked: false,
            tun_up: false,
            tun_name: None,
            routes: false,
            dns: false,
            intent_protected: false,
            plan_routes: false,
            plan_dns: false,
        }
    }
    /// Packet-permit model: may a packet go out directly (not through Tor)?
    pub fn direct_permitted(&self) -> bool {
        self.fw == Posture::Disarmed && !(self.tun_up && self.routes)
    }
    fn tunnel_present(&self) -> bool {
        self.tun_up || self.routes || self.dns
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockEvent {
    pub seq: usize,
    pub op: String,
    /// What happened: `applied`, `substep:<n>`, `failed:<msg>`, `noop`.
    pub what: String,
    pub direct_permitted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeakRecord {
    pub seq: usize,
    pub op: String,
    pub what: String,
}

type Mutator = Box<dyn Fn(&mut ProtectionReport) + Send + Sync>;

struct Inner {
    st: MockState,
    faults: Vec<Fault>,
    counts: HashMap<String, usize>,
    effects: usize,
    dead_after: Option<usize>,
    events: Vec<MockEvent>,
    leaks: Vec<LeakRecord>,
    ok_ops: Vec<String>,
    disarm_with_tunnel: u32,
    verify_mutator: Option<Mutator>,
}

pub struct MockBackend {
    inner: Mutex<Inner>,
    /// The "application" end of the descriptor/port handed out by `open_tun`.
    handoff: Mutex<MockHandoffPeer>,
    /// Hand out a packet port (the Windows shape) even on unix.
    force_port: std::sync::atomic::AtomicBool,
}

/// What the test keeps after `open_tun`.
#[derive(Default)]
pub struct MockHandoffPeer {
    #[cfg(unix)]
    pub unix: Option<std::os::unix::net::UnixStream>,
    pub app: Option<crate::datapipe::LoopbackApp>,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MockBackend {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                st: MockState::new(),
                faults: vec![],
                counts: HashMap::new(),
                effects: 0,
                dead_after: None,
                events: vec![],
                leaks: vec![],
                ok_ops: vec![],
                disarm_with_tunnel: 0,
                verify_mutator: None,
            }),
            handoff: Mutex::new(MockHandoffPeer::default()),
            force_port: std::sync::atomic::AtomicBool::new(false),
        }
    }
    pub fn shared() -> Arc<Self> {
        Arc::new(Self::new())
    }
    pub fn inject(&self, f: Fault) {
        self.inner.lock().unwrap().faults.push(f);
    }
    pub fn clear_faults(&self) {
        let mut i = self.inner.lock().unwrap();
        i.faults.clear();
        i.dead_after = None;
    }
    /// After `n` more backend calls (any op incl. status/verify) every call fails with `Io` ("helper gone");
    /// the OS state stays as it is (a crashed helper does not undo kernel rules).
    pub fn kill_after(&self, n: usize) {
        let mut i = self.inner.lock().unwrap();
        i.dead_after = Some(i.effects + n);
    }
    pub fn revive(&self) {
        self.inner.lock().unwrap().dead_after = None;
    }
    pub fn set_verify_mutator(&self, m: Option<Mutator>) {
        self.inner.lock().unwrap().verify_mutator = m;
    }
    /// Another tool removed the kill switch behind our back (nft flush, pf reload, BFE restart).
    pub fn tamper_flush(&self) {
        let mut i = self.inner.lock().unwrap();
        i.st.fw = Posture::Disarmed;
    }
    /// The TUN device vanished (interface removed by someone else).
    pub fn tamper_tun_gone(&self) {
        let mut i = self.inner.lock().unwrap();
        i.st.tun_up = false;
        i.st.routes = false;
    }
    /// Routes/DNS drifted (gateway change, wake from sleep) while the TUN stayed.
    pub fn tamper_routes_gone(&self) {
        let mut i = self.inner.lock().unwrap();
        i.st.routes = false;
        i.st.dns = false;
    }
    pub fn set_handoff_port(&self, on: bool) {
        self.force_port
            .store(on, std::sync::atomic::Ordering::SeqCst);
    }
    /// The test's end of the TUN handed out by `open_tun`.
    pub fn take_handoff_peer(&self) -> MockHandoffPeer {
        std::mem::take(&mut *self.handoff.lock().unwrap())
    }
    pub fn state(&self) -> MockState {
        self.inner.lock().unwrap().st.clone()
    }
    pub fn direct_permitted(&self) -> bool {
        self.inner.lock().unwrap().st.direct_permitted()
    }
    pub fn events(&self) -> Vec<MockEvent> {
        self.inner.lock().unwrap().events.clone()
    }
    pub fn leaks(&self) -> Vec<LeakRecord> {
        self.inner.lock().unwrap().leaks.clone()
    }
    /// Names of the mutating operations that completed without error, in order.
    pub fn ok_ops(&self) -> Vec<String> {
        self.inner.lock().unwrap().ok_ops.clone()
    }
    /// How many times `disarm` executed while the tunnel was still present.
    pub fn disarm_with_tunnel(&self) -> u32 {
        self.inner.lock().unwrap().disarm_with_tunnel
    }

    fn record(i: &mut Inner, op: &str, what: &str) {
        let seq = i.events.len();
        let direct = i.st.direct_permitted();
        i.events.push(MockEvent {
            seq,
            op: op.into(),
            what: what.into(),
            direct_permitted: direct,
        });
        if direct && i.st.intent_protected {
            i.leaks.push(LeakRecord {
                seq,
                op: op.into(),
                what: what.into(),
            });
        }
    }

    /// Common prologue: dead helper, `Before` faults. Returns the matching `After*` fault, if any.
    fn begin(i: &mut Inner, op: &str) -> Result<Option<FaultWhen>> {
        i.effects += 1;
        if let Some(d) = i.dead_after {
            if i.effects > d {
                Self::record(i, op, "failed:helper gone");
                return Err(NetdError::Io("mock: helper is gone".into()));
            }
        }
        let n = {
            let c = i.counts.entry(op.to_string()).or_insert(0);
            *c += 1;
            *c
        };
        let f = i.faults.iter().find(|f| f.op == op && f.nth == n).cloned();
        match f {
            Some(f) if f.when == FaultWhen::Before => {
                Self::record(i, op, "failed:injected before");
                Err(NetdError::backend(op, "injected fault (before)"))
            }
            Some(f) => Ok(Some(f.when)),
            None => Ok(None),
        }
    }

    fn finish(
        i: &mut Inner,
        op: &str,
        fault: Option<FaultWhen>,
        changed: bool,
    ) -> Result<OpOutcome> {
        if let Some(FaultWhen::After) = fault {
            Self::record(i, op, "failed:injected after");
            return Err(NetdError::backend(op, "injected fault (after effect)"));
        }
        i.ok_ops.push(op.to_string());
        Self::record(i, op, if changed { "applied" } else { "noop" });
        Ok(if changed {
            OpOutcome::changed()
        } else {
            OpOutcome::unchanged()
        })
    }

    /// Run `steps` sub-steps; each is applied then recorded; a `AfterSubstep(k)` fault aborts after step k.
    fn substeps(
        i: &mut Inner,
        op: &str,
        fault: &Option<FaultWhen>,
        steps: &[&dyn Fn(&mut MockState)],
    ) -> Result<()> {
        for (k, s) in steps.iter().enumerate() {
            s(&mut i.st);
            Self::record(i, op, &format!("substep:{k}"));
            if let Some(FaultWhen::AfterSubstep(n)) = fault {
                if *n == k {
                    Self::record(i, op, "failed:injected mid-op");
                    return Err(NetdError::backend(op, "injected fault (mid-operation)"));
                }
            }
        }
        Ok(())
    }

    async fn dry(&self, ctx: &OpCtx, op: &str) -> Result<bool> {
        if ctx.is_dry_run() {
            ctx.run(Cmd::new("mock", [op])).await?;
            return Ok(true);
        }
        Ok(false)
    }
}

#[async_trait]
impl NetBackend for MockBackend {
    fn name(&self) -> &'static str {
        "mock"
    }

    async fn capabilities(&self, _ctx: &OpCtx) -> Result<Capabilities> {
        Ok(Capabilities {
            backend: "mock".into(),
            can_arm: true,
            can_tun: true,
            persistent_rules: false,
            notes: vec![],
        })
    }

    async fn arm_protection(&self, plan: &ProtectionPlan, ctx: &OpCtx) -> Result<OpOutcome> {
        if self.dry(ctx, "arm_protection").await? {
            return Ok(OpOutcome::unchanged());
        }
        let mut i = self.inner.lock().unwrap();
        let f = Self::begin(&mut i, "arm_protection")?;
        let want = if plan.permit_tunnel {
            Posture::Armed
        } else {
            Posture::Blocking
        };
        let changed = i.st.fw != want
            || i.st.relays != plan.relay_allowlist
            || i.st.ipv6_blocked != (plan.ipv6 == Ipv6Policy::Block);
        // Atomic ruleset replacement: one transition.
        i.st.fw = want;
        i.st.relays = plan.relay_allowlist.clone();
        i.st.ipv6_blocked = plan.ipv6 == Ipv6Policy::Block;
        i.st.intent_protected = true;
        i.st.tun_name = Some(plan.tun_name.clone());
        Self::finish(&mut i, "arm_protection", f, changed)
    }

    async fn open_tun(&self, ctx: &OpCtx) -> Result<crate::tunfd::TunEndpoint> {
        if ctx.is_dry_run() {
            return Err(NetdError::Unsupported(
                "dry-run: no TUN to hand over".into(),
            ));
        }
        let name = {
            let mut i = self.inner.lock().unwrap();
            let _ = Self::begin(&mut i, "open_tun")?;
            if !i.st.tun_up {
                return Err(NetdError::Order("mock: no TUN is up".into()));
            }
            i.st.tun_name.clone().unwrap_or_else(|| "cirquora0".into())
        };
        #[cfg(unix)]
        if !self.force_port.load(std::sync::atomic::Ordering::SeqCst) {
            let (a, b) = std::os::unix::net::UnixStream::pair()?;
            self.handoff.lock().unwrap().unix = Some(b);
            return Ok(crate::tunfd::TunEndpoint::Fd {
                fd: a.into(),
                framing: TunFraming::Raw,
                name,
            });
        }
        let (port, app) = crate::datapipe::LoopbackPort::pair();
        self.handoff.lock().unwrap().app = Some(app);
        Ok(crate::tunfd::TunEndpoint::Port { port, name })
    }

    async fn update_relay_allowlist(&self, relays: &[RelayAddr], ctx: &OpCtx) -> Result<OpOutcome> {
        if self.dry(ctx, "update_relay_allowlist").await? {
            return Ok(OpOutcome::unchanged());
        }
        let mut i = self.inner.lock().unwrap();
        let f = Self::begin(&mut i, "update_relay_allowlist")?;
        if i.st.fw == Posture::Disarmed {
            return Err(NetdError::backend("update_relay_allowlist", "not armed"));
        }
        let changed = i.st.relays != relays;
        i.st.relays = relays.to_vec();
        Self::finish(&mut i, "update_relay_allowlist", f, changed)
    }

    async fn block(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        if self.dry(ctx, "block").await? {
            return Ok(OpOutcome::unchanged());
        }
        let mut i = self.inner.lock().unwrap();
        let f = Self::begin(&mut i, "block")?;
        if i.st.fw == Posture::Disarmed {
            return Err(NetdError::backend("block", "not armed"));
        }
        let changed = i.st.fw != Posture::Blocking;
        i.st.fw = Posture::Blocking;
        Self::finish(&mut i, "block", f, changed)
    }

    async fn unblock(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        if self.dry(ctx, "unblock").await? {
            return Ok(OpOutcome::unchanged());
        }
        let mut i = self.inner.lock().unwrap();
        let f = Self::begin(&mut i, "unblock")?;
        if i.st.fw == Posture::Disarmed {
            return Err(NetdError::backend("unblock", "not armed"));
        }
        let changed = i.st.fw != Posture::Armed;
        i.st.fw = Posture::Armed;
        Self::finish(&mut i, "unblock", f, changed)
    }

    async fn prepare(&self, plan: &NetPlan, ctx: &OpCtx) -> Result<OpOutcome> {
        if self.dry(ctx, "prepare").await? {
            return Ok(OpOutcome::unchanged());
        }
        let mut i = self.inner.lock().unwrap();
        let f = Self::begin(&mut i, "prepare")?;
        if plan.ip_protection {
            i.st.intent_protected = true;
        }
        let changed = !(i.st.tun_up
            && i.st.routes == plan.default_route_via_tun
            && i.st.dns == plan.dns_redirect);
        let (r, d) = (plan.default_route_via_tun, plan.dns_redirect);
        let name = plan.tun_name.clone();
        let s0 = |s: &mut MockState| {
            s.tun_up = true;
            s.tun_name = Some(name.clone());
        };
        let s1 = |s: &mut MockState| s.routes = r;
        let s2 = |s: &mut MockState| s.dns = d;
        Self::substeps(&mut i, "prepare", &f, &[&s0, &s1, &s2])?;
        i.st.plan_routes = r;
        i.st.plan_dns = d;
        Self::finish(&mut i, "prepare", f, changed)
    }

    async fn teardown(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        if self.dry(ctx, "teardown").await? {
            return Ok(OpOutcome::unchanged());
        }
        let mut i = self.inner.lock().unwrap();
        let f = Self::begin(&mut i, "teardown")?;
        let changed = i.st.tunnel_present();
        let s0 = |s: &mut MockState| s.dns = false;
        let s1 = |s: &mut MockState| s.routes = false;
        let s2 = |s: &mut MockState| s.tun_up = false;
        Self::substeps(&mut i, "teardown", &f, &[&s0, &s1, &s2])?;
        Self::finish(&mut i, "teardown", f, changed)
    }

    async fn disarm(&self, ctx: &OpCtx) -> Result<OpOutcome> {
        if self.dry(ctx, "disarm").await? {
            return Ok(OpOutcome::unchanged());
        }
        let mut i = self.inner.lock().unwrap();
        let f = Self::begin(&mut i, "disarm")?;
        if i.st.tunnel_present() {
            i.disarm_with_tunnel += 1;
        }
        let changed = i.st.fw != Posture::Disarmed;
        i.st.fw = Posture::Disarmed;
        i.st.relays.clear();
        // The session's protection intent ends with an explicit, completed disarm.
        i.st.intent_protected = false;
        Self::finish(&mut i, "disarm", f, changed)
    }

    async fn restore(&self, ctx: &OpCtx) -> Result<RestoreReport> {
        if self.dry(ctx, "restore").await? {
            return Ok(RestoreReport {
                dry_run: true,
                ..Default::default()
            });
        }
        let mut i = self.inner.lock().unwrap();
        let _ = Self::begin(&mut i, "restore")?;
        let mut removed = vec![];
        if i.st.dns {
            removed.push("dns override".to_string());
        }
        if i.st.routes {
            removed.push("default route via tun".to_string());
        }
        if i.st.tun_up {
            removed.push(format!(
                "tun device {}",
                i.st.tun_name.clone().unwrap_or_default()
            ));
        }
        if i.st.fw != Posture::Disarmed {
            removed.push("kill-switch rules".to_string());
        }
        let already_clean = removed.is_empty();
        i.st = MockState::new();
        i.ok_ops.push("restore".into());
        Self::record(
            &mut i,
            "restore",
            if already_clean { "noop" } else { "applied" },
        );
        Ok(RestoreReport {
            dry_run: false,
            removed,
            already_clean,
            errors: vec![],
            commands: vec![],
        })
    }

    async fn verify(&self, ctx: &OpCtx) -> Result<ProtectionReport> {
        if self.dry(ctx, "verify").await? {
            return Ok(ProtectionReport::unmeasured());
        }
        let mut i = self.inner.lock().unwrap();
        let _ = Self::begin(&mut i, "verify")?;
        let s = &i.st;
        let armed = s.fw != Posture::Disarmed;
        let mut r = ProtectionReport {
            measured: true,
            posture: s.fw,
            rules_present: armed,
            rules_active: armed,
            default_deny: armed,
            tun_up: s.tun_up,
            routes_ok: s.routes == s.plan_routes && s.tun_up,
            dns_ok: s.dns == s.plan_dns && s.tun_up,
            ipv6_blocked: armed && s.ipv6_blocked,
            udp_blocked: armed,
            relay_rules: s.relays.len() as u32,
            blocked_udp_packets: Some(0),
            leaks: vec![],
        };
        if let Some(m) = &i.verify_mutator {
            m(&mut r);
        }
        Ok(r)
    }

    async fn status(&self, ctx: &OpCtx) -> Result<NetStatus> {
        if ctx.is_dry_run() {
            return Ok(NetStatus {
                backend: "mock".into(),
                dry_run: true,
                measured: false,
                posture: Posture::Disarmed,
                tun_up: false,
                tun_name: None,
                routes_installed: false,
                dns_installed: false,
                relay_rules: 0,
            });
        }
        let mut i = self.inner.lock().unwrap();
        let _ = Self::begin(&mut i, "status")?;
        let s = &i.st;
        Ok(NetStatus {
            backend: "mock".into(),
            dry_run: false,
            measured: true,
            posture: s.fw,
            tun_up: s.tun_up,
            tun_name: s.tun_name.clone().filter(|_| s.tun_up),
            routes_installed: s.routes,
            dns_installed: s.dns,
            relay_rules: s.relays.len() as u32,
        })
    }
}
