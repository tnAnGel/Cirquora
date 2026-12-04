//! The relay allow-list loop (security-critical, `docs/relay-allowlist.md`).
//!
//! The kill switch permits the engine's own egress by process identity and, where identity is weak, by
//! destination: the Tor relays the engine dials. An engine that can intercept its dials (Arti) *announces* a new
//! address BEFORE it connects and waits (bounded, 3 s) until the orchestrator acknowledged the generation. This
//! module is the orchestrator side of that handshake:
//!
//! ```text
//!   engine: announce(addr) -> generation G, watch fires, dial waits
//!   here:   snapshot = engine.relay_endpoints()            (generation >= G)
//!           netd.update_relay_allowlist(snapshot)          (atomic replace in the kernel)
//!           engine.ack_relay_endpoints(snapshot.generation)   <- ONLY after the helper said OK
//! ```
//!
//! Rules that the tests pin:
//!
//! * **Never ack on failure.** A helper error, a timeout or a vanished rule set leaves the generation
//!   unacknowledged, the engine's dial blocked (it proceeds after its own 3 s and the firewall drops it: safe),
//!   the session `Degraded`, a typed `relay_allowlist_failed` error and an event; the update is retried with
//!   exponential backoff.
//! * **Ordering.** Only the latest snapshot is ever applied (a burst of changes is coalesced), a snapshot older
//!   than what is applied is ignored, the ack carries the generation that was actually applied.
//! * **Bounded.** At most `MAX_RELAYS` addresses reach the helper; unicast-only; more than that marks the list
//!   incomplete.
//! * **Incomplete lists** (`complete == false`: C Tor, truncation, engine not started): with protection on the
//!   tunnel is not permitted unless the caller accepted it (`accept_incomplete_relay_list`), and a typed warning
//!   (`relay_list_incomplete`) is surfaced either way.
//! * **Protection off:** no rules exist, so nothing needs permitting; the list is only remembered in the plan
//!   (so that enabling protection later installs the current one) and acknowledged.

use crate::core::{ErrInfo, Inner};
use crate::error::SystemError;
use crate::events::SystemEvent;
use crate::state::Phase;
use cirquora_core::EngineKind;
use cirquora_engine::{RelayEndpoints, MAX_RELAY_ENDPOINTS};
use cirquora_netd::{NetdError, RelayAddr, MAX_RELAYS};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Snapshot of what the loop knows (diagnostics, tests, UI).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayStatus {
    /// Generation the firewall is known to permit (the engine was acknowledged for it).
    pub applied_generation: u64,
    pub endpoints: usize,
    /// `None`: not looked at yet.
    pub complete: Option<bool>,
    /// Cause of the last failed update, until the next success.
    pub failed: Option<String>,
}

/// Convert and bound an engine snapshot for the helper. Returns the list and whether it is still a faithful and
/// complete image of the snapshot (`false` when addresses had to be dropped).
pub(crate) fn sanitize(snap: &RelayEndpoints) -> (Vec<RelayAddr>, bool) {
    let mut faithful = true;
    let mut out: Vec<RelayAddr> = Vec::with_capacity(snap.endpoints.len().min(MAX_RELAYS));
    for a in &snap.endpoints {
        if !usable(a) {
            faithful = false;
            continue;
        }
        if out.len() >= MAX_RELAYS.min(MAX_RELAY_ENDPOINTS) {
            faithful = false;
            break;
        }
        out.push(RelayAddr::new(a.ip(), a.port()));
    }
    (out, faithful)
}

/// What the helper accepts (`validate_relay`): unicast, port != 0.
fn usable(a: &SocketAddr) -> bool {
    if a.port() == 0 {
        return false;
    }
    match a.ip() {
        IpAddr::V4(v) => {
            !(v.is_unspecified() || v.is_loopback() || v.is_multicast() || v.is_broadcast())
        }
        IpAddr::V6(v) => !(v.is_unspecified() || v.is_loopback() || v.is_multicast()),
    }
}

enum Outcome {
    /// Nothing to do (same generation, stale snapshot, or no session).
    Skipped,
    Applied,
    Failed,
}

struct LoopState {
    applied_gen: u64,
    force: bool,
    backoff: std::time::Duration,
    retry_at: Option<Instant>,
}

impl Inner {
    /// Is the engine a real Tor? A mock engine dials nothing, so its (vacuous) list never blocks anything.
    pub(crate) fn engine_dials_network(&self) -> bool {
        self.tor.kind() != EngineKind::Mock
    }

    pub(crate) fn accepts_incomplete(&self) -> bool {
        self.accept_incomplete.load(Ordering::SeqCst)
    }

    /// With protection on and an engine that dials the network: may the tunnel be permitted given the last
    /// relay snapshot? (`None` = not looked at yet counts as "no".)
    pub(crate) fn relay_list_blocks_tunnel(&self) -> bool {
        if !self.engine_dials_network() || self.accepts_incomplete() {
            return false;
        }
        let rt = self.rt();
        rt.protection_on && rt.relay_complete != Some(true)
    }

    pub(crate) fn relay_status(&self) -> RelayStatus {
        let rt = self.rt();
        RelayStatus {
            applied_generation: rt.relay_gen,
            endpoints: rt.relay_count,
            complete: rt.relay_complete,
            failed: rt.relay_failed.clone(),
        }
    }

    pub(crate) async fn relay_loop(
        self: Arc<Self>,
        cancel: CancellationToken,
        mut rx: watch::Receiver<u64>,
    ) {
        let t = self.cfg.timing.clone();
        let mut st = LoopState {
            applied_gen: 0,
            force: true,
            backoff: t.restart_min,
            retry_at: None,
        };
        let mut rx_open = true;
        loop {
            match self.relay_sync(&mut st).await {
                Outcome::Applied => {
                    st.backoff = t.restart_min;
                    st.retry_at = None;
                }
                Outcome::Skipped => {}
                Outcome::Failed => {
                    st.retry_at = Some(Instant::now() + st.backoff);
                    st.backoff = (st.backoff * 2).min(t.restart_max);
                    st.force = true;
                }
            }
            let retry = st.retry_at;
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                r = rx.changed(), if rx_open => {
                    if r.is_err() { rx_open = false; }
                }
                _ = self.relay_kick.notified() => { st.force = true; }
                _ = async { tokio::time::sleep_until(retry.expect("guarded")).await }, if retry.is_some() => {
                    st.retry_at = None;
                }
                _ = tokio::time::sleep(t.relay_poll) => {}
            }
        }
    }

    /// Record what the last snapshot says about completeness; surface the typed warning once per condition.
    pub(crate) fn note_completeness(&self, complete: bool, truncated: bool) {
        let accepted = self.accepts_incomplete();
        let ready = matches!(
            *self.tor.state().borrow(),
            cirquora_core::EngineState::Ready
        );
        let warn_needed = !complete && ready && self.engine_dials_network();
        let (protection_on, warned) = {
            let mut rt = self.rt();
            rt.relay_complete = Some(complete);
            let w = rt.relay_warned;
            if !warn_needed {
                rt.relay_warned = false;
            }
            (rt.protection_on, w)
        };
        if complete {
            let mut rt = self.rt();
            if rt
                .last_error
                .as_ref()
                .is_some_and(|e| e.code == "relay_list_incomplete")
            {
                rt.last_error = None;
            }
            return;
        }
        if !warn_needed || !protection_on || warned {
            return;
        }
        self.rt().relay_warned = true;
        let reason = if truncated {
            "the engine's relay set exceeded the helper's limit or held unusable addresses"
                .to_string()
        } else {
            "the engine cannot announce every relay address it will dial".to_string()
        };
        self.emit(SystemEvent::RelayListIncomplete {
            reason: reason.clone(),
            accepted,
        });
        if !accepted {
            let e = SystemError::RelayListIncomplete(format!(
                "{reason}; the tunnel is not permitted until the caller accepts an incomplete relay list"
            ));
            self.rt().last_error = Some(ErrInfo {
                code: e.code().to_string(),
                message: e.to_string(),
            });
        }
    }

    /// The caller's acceptance changed: re-evaluate the warning (and drop a typed error that no longer applies).
    pub(crate) fn relay_acceptance_changed(&self, accepted: bool) {
        {
            let mut rt = self.rt();
            rt.relay_warned = false;
            if accepted
                && rt
                    .last_error
                    .as_ref()
                    .is_some_and(|e| e.code == "relay_list_incomplete")
            {
                rt.last_error = None;
            }
        }
        self.relay_resync();
        self.wake.notify_one();
    }

    async fn relay_sync(&self, st: &mut LoopState) -> Outcome {
        let snap = match self.tor.relay_endpoints().await {
            Ok(s) => s,
            Err(e) => {
                // Silence is never coverage.
                tracing::debug!("engine relay endpoints unavailable: {e}");
                self.note_completeness(false, false);
                self.republish();
                return Outcome::Skipped;
            }
        };
        let force = std::mem::take(&mut st.force);
        if snap.generation < st.applied_gen {
            return Outcome::Skipped; // stale
        }
        let (list, faithful) = sanitize(&snap);
        let complete = snap.complete && faithful;
        self.note_completeness(complete, !faithful);
        if snap.generation == st.applied_gen && !force {
            self.republish();
            return Outcome::Skipped;
        }
        // Desired state first: a re-arm (repair, resume, enabling protection) installs the newest list.
        {
            let mut rt = self.rt();
            if let Some(p) = rt.plan.as_mut() {
                p.relay_allowlist = list.clone();
            }
        }
        let (phase, protection_on, plane_up) = {
            let rt = self.rt();
            (rt.phase, rt.protection_on, rt.plane_up)
        };
        if phase != Phase::Active {
            st.force = true;
            return Outcome::Skipped;
        }
        if !protection_on {
            // No rules exist: nothing to permit. Remember the list and release the engine.
            self.relay_applied(st, &snap, list.len());
            return Outcome::Applied;
        }
        if !plane_up {
            st.force = true;
            return Outcome::Skipped;
        }
        let _n = self.net.lock().await;
        {
            let rt = self.rt();
            if rt.phase != Phase::Active || !rt.protection_on || !rt.plane_up {
                st.force = true;
                return Outcome::Skipped;
            }
        }
        let r = self
            .with_timeout(
                self.cfg.timing.relay_apply_timeout,
                "update_relay_allowlist",
                self.netd.update_relay_allowlist(&list),
            )
            .await;
        match r {
            Ok(_) => {
                self.relay_applied(st, &snap, list.len());
                Outcome::Applied
            }
            Err(e) => {
                // NO ack: the engine's dial stays held back.
                let err = match &e {
                    NetdError::Order(m) => SystemError::RelayAllowlist(format!(
                        "the kill switch is not armed ({m}); the repair path re-installs it"
                    )),
                    other => SystemError::RelayAllowlist(other.to_string()),
                };
                {
                    let mut rt = self.rt();
                    rt.relay_failed = Some(err.to_string());
                }
                self.record_error(&err);
                self.emit(SystemEvent::RelayAllowlistFailed {
                    generation: snap.generation,
                    message: err.to_string(),
                });
                self.republish();
                Outcome::Failed
            }
        }
    }

    /// The permit set covers `snap`: remember it, THEN acknowledge the engine.
    fn relay_applied(&self, st: &mut LoopState, snap: &RelayEndpoints, count: usize) {
        st.applied_gen = snap.generation;
        let recovered = {
            let mut rt = self.rt();
            rt.relay_gen = snap.generation;
            rt.relay_count = count;
            let had = rt.relay_failed.take().is_some();
            if had
                && rt
                    .last_error
                    .as_ref()
                    .is_some_and(|e| e.code == "relay_allowlist_failed")
            {
                rt.last_error = None;
            }
            had
        };
        self.tor.ack_relay_endpoints(snap.generation);
        self.emit(SystemEvent::RelayAllowlistApplied {
            generation: snap.generation,
            count,
        });
        if recovered {
            tracing::info!("relay allow-list is up to date again");
        }
        self.republish();
    }

    /// Ask the loop to push the current list again (call after anything that re-installed rules from the plan).
    pub(crate) fn relay_resync(&self) {
        self.relay_kick.notify_one();
    }
}
