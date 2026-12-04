//! The relay allow-list loop against the netd mock's permit model: a mock engine that announces dials (like Arti
//! does), the mock helper that records the permitted relay set, and fault injection on `update_relay_allowlist`.
//!
//! Property under test: the engine is acknowledged for generation G only after the helper permits exactly the
//! set the engine had at G. Nothing here touches the machine's network, firewall, routes or DNS.
mod common;

use async_trait::async_trait;
use cirquora_core::{EngineKind, EngineState, ExitInfo, Result, SystemState};
use cirquora_engine::{
    BoxStream, IsolationKey, RelayEndpoints, StreamOptions, TargetAddr, TorEngine,
};
use cirquora_netd::mock::{Fault, FaultWhen};
use cirquora_netd::{MockBackend, RelayAddr};
use cirquora_system::{SystemError, SystemEvent};
use common::*;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// Wraps the recording engine; remembers (a) the set the engine reported for every generation the orchestrator
/// asked about and (b) the helper's permitted set at the moment of every acknowledgement.
struct Probe {
    inner: Kinded,
    mock: Arc<MockBackend>,
    hist: Mutex<HashMap<u64, Vec<SocketAddr>>>,
    acks: Mutex<Vec<(u64, Vec<SocketAddr>)>>,
    /// Served once instead of the real snapshot (a stale answer).
    stale_once: Mutex<Option<RelayEndpoints>>,
}

impl Probe {
    fn new(rec: Arc<RecEngine>, mock: &Arc<MockBackend>, kind: EngineKind) -> Arc<Self> {
        Arc::new(Self {
            inner: Kinded { inner: rec, kind },
            mock: mock.clone(),
            hist: Mutex::new(HashMap::new()),
            acks: Mutex::new(vec![]),
            stale_once: Mutex::new(None),
        })
    }
    fn acks(&self) -> Vec<(u64, Vec<SocketAddr>)> {
        self.acks.lock().unwrap().clone()
    }
    /// Every ack happened with the permit set equal to the engine's set at that generation.
    fn assert_acks_follow_permits(&self) {
        let hist = self.hist.lock().unwrap();
        let mut last = 0;
        for (g, permit) in self.acks() {
            assert!(g >= last, "acks must not go backwards: {g} after {last}");
            last = g;
            let want = hist
                .get(&g)
                .unwrap_or_else(|| panic!("ack for generation {g} that was never fetched"));
            let mut p = permit.clone();
            p.sort();
            assert_eq!(&p, want, "ack({g}) came before/without the matching permit");
        }
    }
}

#[async_trait]
impl TorEngine for Probe {
    fn kind(&self) -> EngineKind {
        self.inner.kind
    }
    async fn start(&self) -> Result<()> {
        self.inner.start().await
    }
    async fn stop(&self) -> Result<()> {
        self.inner.stop().await
    }
    fn state(&self) -> watch::Receiver<EngineState> {
        self.inner.state()
    }
    async fn connect(&self, t: &TargetAddr, o: &StreamOptions) -> Result<BoxStream> {
        self.inner.connect(t, o).await
    }
    async fn refresh_circuits(&self) -> Result<()> {
        self.inner.refresh_circuits().await
    }
    async fn rotate_isolation(&self, k: &IsolationKey) -> Result<u64> {
        self.inner.rotate_isolation(k).await
    }
    async fn forget_isolation(&self, k: &IsolationKey) {
        self.inner.forget_isolation(k).await
    }
    async fn resolve(&self, n: &str, o: &StreamOptions) -> Result<Vec<IpAddr>> {
        self.inner.resolve(n, o).await
    }
    async fn available_countries(&self) -> Result<Vec<cirquora_core::CountryCode>> {
        self.inner.available_countries().await
    }
    async fn probe_exit(&self, o: &StreamOptions) -> Result<ExitInfo> {
        self.inner.probe_exit(o).await
    }
    async fn relay_endpoints(&self) -> Result<RelayEndpoints> {
        if let Some(s) = self.stale_once.lock().unwrap().take() {
            return Ok(s);
        }
        let r = self.inner.relay_endpoints().await?;
        self.hist
            .lock()
            .unwrap()
            .insert(r.generation, r.endpoints.clone());
        Ok(r)
    }
    fn relay_endpoints_changed(&self) -> watch::Receiver<u64> {
        self.inner.relay_endpoints_changed()
    }
    fn ack_relay_endpoints(&self, generation: u64) {
        let mut p: Vec<SocketAddr> = self
            .mock
            .state()
            .relays
            .iter()
            .map(|r| r.socket())
            .collect();
        p.sort();
        self.acks.lock().unwrap().push((generation, p));
        self.inner.ack_relay_endpoints(generation)
    }
}

fn flap_set(i: u32) -> Vec<SocketAddr> {
    (0..4).map(|k| sa(((i % 7) * 4 + k + 10) as u8)).collect()
}

fn sa(n: u8) -> SocketAddr {
    SocketAddr::from(([203, 0, 113, n], 9001))
}

struct R {
    rig: Rig,
    probe: Arc<Probe>,
}

impl R {
    /// `kind` of the engine the controller sees; `accept`: caller accepted incomplete lists.
    fn new(protection: bool, kind: EngineKind, accept: bool) -> Self {
        let mock = MockBackend::shared();
        let slot: Arc<Mutex<Option<Arc<Probe>>>> = Arc::new(Mutex::new(None));
        let s2 = slot.clone();
        let rig = Rig::build(
            settings(protection),
            mock,
            move |rec, mock| {
                let p = Probe::new(rec, mock, kind);
                *s2.lock().unwrap() = Some(p.clone());
                p as Arc<dyn TorEngine>
            },
            move |b| b.accept_incomplete_relay_list(accept),
        );
        let probe = slot.lock().unwrap().take().unwrap();
        R { rig, probe }
    }
    fn engine(&self) -> Arc<cirquora_engine::MockEngine> {
        self.rig.tor.fault.inner.clone()
    }
    fn permit(&self) -> Vec<SocketAddr> {
        let mut v: Vec<SocketAddr> = self
            .rig
            .mock
            .state()
            .relays
            .iter()
            .map(|r| r.socket())
            .collect();
        v.sort();
        v
    }
    fn update_calls(&self) -> usize {
        self.rig
            .mock
            .events()
            .iter()
            .filter(|e| e.op == "update_relay_allowlist")
            .count()
    }
    /// Wait until the loop applied everything the engine currently announces.
    async fn settled(&self) {
        let e = self.engine();
        let want = e.relay_endpoints().await.unwrap().generation;
        for _ in 0..400 {
            if self.rig.ctl.relay_status().applied_generation >= want
                && e.acked_relay_generation() >= want
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!(
            "allow-list never settled: want {want}, {:?}, acked {}",
            self.rig.ctl.relay_status(),
            e.acked_relay_generation()
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_dial_is_acked_before_the_firewall_permits_it() {
    let r = R::new(true, EngineKind::Arti, false);
    let e = r.engine();
    e.set_relay_endpoints(vec![sa(1), sa(2)], true);
    r.rig.up().await;
    r.settled().await;
    assert_eq!(r.permit(), vec![sa(1), sa(2)]);

    // 25 announced dials, each must be released (true) with its address already permitted.
    for n in 10..35u8 {
        let e2 = e.clone();
        let dial = tokio::spawn(async move { e2.inject_relay_dial(sa(n)).await });
        let released = tokio::time::timeout(Duration::from_secs(5), dial)
            .await
            .expect("dial hung")
            .unwrap();
        assert!(released, "dial {n} timed out waiting for the ack");
        assert!(
            r.permit().contains(&sa(n)),
            "dial {n} acked but not permitted"
        );
    }
    r.settled().await;
    r.probe.assert_acks_follow_permits();
    assert!(r.probe.acks().len() >= 26, "{}", r.probe.acks().len());
    assert!(r.rig.mock.leaks().is_empty(), "{:?}", r.rig.mock.leaks());
    assert_eq!(r.rig.ctl.status().state, SystemState::Connected);
    r.rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn helper_failure_never_acks_degrades_and_recovers_with_backoff() {
    let r = R::new(true, EngineKind::Arti, false);
    let e = r.engine();
    e.set_relay_endpoints(vec![sa(1)], true);
    r.rig.up().await;
    r.settled().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let calls = r.update_calls();
    // The next five updates fail: before the effect, after the effect (applied but reported as error), ...
    for k in 1..=5 {
        let when = if k == 2 {
            FaultWhen::After
        } else {
            FaultWhen::Before
        };
        r.rig
            .mock
            .inject(Fault::new("update_relay_allowlist", calls + k, when));
    }
    let acked_before = e.acked_relay_generation();
    let e2 = e.clone();
    let dial = tokio::spawn(async move { e2.inject_relay_dial(sa(77)).await });

    // While the helper fails: no ack, the dial is held back, the session says so.
    r.rig
        .wait_state(3, |s| matches!(s, SystemState::Degraded { .. }))
        .await;
    let st = r.rig.ctl.status();
    assert!(
        st.last_error
            .as_deref()
            .unwrap_or("")
            .starts_with("relay_allowlist_failed"),
        "{:?}",
        st.last_error
    );
    assert_eq!(e.acked_relay_generation(), acked_before, "acked on failure");
    assert!(
        !dial.is_finished(),
        "the dial was released although the permit failed"
    );
    assert!(r.rig.mock.leaks().is_empty());
    assert!(r.rig.ctl.relay_status().failed.is_some());

    // Recovery: the 6th call works, the ack comes after it, the state heals.
    let released = tokio::time::timeout(Duration::from_secs(5), dial)
        .await
        .unwrap()
        .unwrap();
    assert!(released);
    assert!(r.permit().contains(&sa(77)));
    r.settled().await;
    r.probe.assert_acks_follow_permits();
    r.rig.wait_connected().await;
    assert!(r.rig.ctl.relay_status().failed.is_none());
    assert!(
        r.rig
            .count_ev(|e| matches!(e, SystemEvent::RelayAllowlistFailed { .. }))
            >= 5
    );
    assert!(r.rig.mock.leaks().is_empty());
    // Backoff, not a hot loop: five failures + success within a bounded number of calls.
    assert!(
        r.update_calls() <= calls + 12,
        "{} calls",
        r.update_calls() - calls
    );
    r.rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_vanished_rule_set_is_never_acked_and_is_repaired_then_covered() {
    let r = R::new(true, EngineKind::Arti, false);
    let e = r.engine();
    e.set_relay_endpoints(vec![sa(1)], true);
    r.rig.up().await;
    r.settled().await;
    r.rig.mock.tamper_flush();
    let e2 = e.clone();
    let dial = tokio::spawn(async move { e2.inject_relay_dial(sa(5)).await });
    // The re-arm path installs the newest plan (including sa(5)); the ack follows only after a successful update.
    let released = tokio::time::timeout(Duration::from_secs(8), dial)
        .await
        .unwrap()
        .unwrap();
    assert!(released);
    assert!(r.permit().contains(&sa(5)));
    r.settled().await;
    r.probe.assert_acks_follow_permits();
    assert!(r.rig.mock.leaks().is_empty(), "{:?}", r.rig.mock.leaks());
    r.rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flapping_sets_are_coalesced_ordered_and_end_exact() {
    let r = R::new(true, EngineKind::Arti, false);
    let e = r.engine();
    e.set_relay_endpoints(vec![sa(1)], true);
    r.rig.up().await;
    r.settled().await;
    let c0 = r.update_calls();
    for i in 0..120u32 {
        // Alternate between disjoint sets, sometimes toggling `complete`.
        let set = flap_set(i);
        e.set_relay_endpoints(set, i % 5 != 0);
        if i % 3 == 0 {
            tokio::task::yield_now().await;
        }
    }
    let last: Vec<SocketAddr> = flap_set(119);
    r.settled().await;
    let mut want = last.clone();
    want.sort();
    assert_eq!(
        r.permit(),
        want,
        "the permit set must be exactly the final engine set"
    );
    r.probe.assert_acks_follow_permits();
    assert!(r.update_calls() - c0 <= 120, "no more updates than changes");
    assert_eq!(
        e.acked_relay_generation(),
        e.relay_endpoints().await.unwrap().generation
    );
    assert!(r.rig.mock.leaks().is_empty());
    r.rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stale_snapshot_is_ignored() {
    let r = R::new(true, EngineKind::Arti, false);
    let e = r.engine();
    e.set_relay_endpoints(vec![sa(1)], true);
    r.rig.up().await;
    r.settled().await;
    e.set_relay_endpoints(vec![sa(2), sa(3)], true);
    r.settled().await;
    let fresh = e.relay_endpoints().await.unwrap();
    // The engine (or a reordered call) answers once with an OLDER generation and another set.
    *r.probe.stale_once.lock().unwrap() = Some(RelayEndpoints {
        endpoints: vec![sa(99)],
        generation: fresh.generation - 1,
        complete: true,
    });
    tokio::time::sleep(Duration::from_millis(400)).await; // several polls
    assert!(!r.permit().contains(&sa(99)), "a stale list was applied");
    assert_eq!(r.permit(), vec![sa(2), sa(3)]);
    r.probe.assert_acks_follow_permits();
    r.rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn protection_off_acks_without_the_helper_and_arming_later_installs_the_current_list() {
    let r = R::new(false, EngineKind::Arti, false);
    let e = r.engine();
    e.set_relay_endpoints(vec![sa(1)], true);
    r.rig.up().await;
    // No kill switch, nothing to permit: the dial is released, and no relay update reaches the helper.
    let e2 = e.clone();
    assert!(tokio::time::timeout(Duration::from_secs(5), async move {
        e2.inject_relay_dial(sa(8)).await
    })
    .await
    .unwrap());
    assert_eq!(r.update_calls(), 0);
    r.probe.acks.lock().unwrap().clear(); // no rules existed during those acks: nothing to compare with
    r.rig
        .ctl
        .set_protection(true, cirquora_system::ProtectionOpts::default())
        .await
        .unwrap();
    r.settled().await;
    let mut p = r.permit();
    p.sort();
    assert_eq!(
        p,
        vec![sa(1), sa(8)],
        "arming installs the list known so far"
    );
    r.probe.assert_acks_follow_permits();
    r.rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_with_a_pending_dial_acks_nothing_and_keeps_the_rules() {
    let r = R::new(true, EngineKind::Arti, false);
    let e = r.engine();
    e.set_relay_endpoints(vec![sa(1)], true);
    r.rig.up().await;
    r.settled().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let calls = r.update_calls();
    for k in 1..=40 {
        r.rig.mock.inject(Fault::new(
            "update_relay_allowlist",
            calls + k,
            FaultWhen::Before,
        ));
    }
    let acked = e.acked_relay_generation();
    let e2 = e.clone();
    let dial = tokio::spawn(async move { e2.inject_relay_dial(sa(50)).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let rep = r.rig.ctl.shutdown().await;
    assert!(rep.rules_left_in_place);
    assert_eq!(e.acked_relay_generation(), acked, "shutdown must not ack");
    assert!(!r.permit().contains(&sa(50)));
    assert!(r.rig.mock.leaks().is_empty());
    // The engine's own timeout releases the dial (3 s): the firewall, not the ack, decides.
    let released = tokio::time::timeout(Duration::from_secs(6), dial)
        .await
        .unwrap()
        .unwrap();
    assert!(!released, "the dial timed out unacknowledged");
    r.rig.mock.clear_faults();
    r.rig.ctl.restore().await.unwrap();
    assert!(clean(&r.rig.mock));
}

// ---- incomplete lists (C Tor) ------------------------------------------------------------------

async fn engine_ready(r: &R) {
    r.rig.tor.start().await.unwrap();
    let mut st = r.rig.tor.state();
    tokio::time::timeout(
        Duration::from_secs(5),
        st.wait_for(|s| matches!(s, EngineState::Ready)),
    )
    .await
    .unwrap()
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn incomplete_list_with_protection_on_is_refused_at_connect_when_the_engine_runs() {
    let r = R::new(true, EngineKind::CTor, false);
    r.engine().set_relay_endpoints(vec![sa(1)], false);
    engine_ready(&r).await;
    let err = r.rig.ctl.connect().await.unwrap_err();
    assert!(
        matches!(err, SystemError::RelayListIncomplete(_)),
        "{err:?}"
    );
    assert_eq!(err.code(), "relay_list_incomplete");
    // Nothing was installed.
    assert!(clean(&r.rig.mock), "{:?}", r.rig.mock.state());
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(
        r.rig.count_ev(|e| matches!(
            e,
            SystemEvent::RelayListIncomplete {
                accepted: false,
                ..
            }
        )) >= 1
    );
    // Explicit acceptance: connects, warns, works.
    r.rig.ctl.set_accept_incomplete_relay_list(true);
    r.rig.up().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(
        r.rig
            .count_ev(|e| matches!(e, SystemEvent::RelayListIncomplete { accepted: true, .. }))
            >= 1
    );
    assert!(r.rig.mock.leaks().is_empty());
    r.rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn incomplete_list_keeps_the_tunnel_closed_until_accepted_and_closes_it_when_withdrawn() {
    let r = R::new(true, EngineKind::CTor, false);
    r.engine().set_relay_endpoints(vec![sa(1)], false);
    // Engine not started yet: connect is allowed, the policy is applied once the engine is ready.
    r.rig.ctl.connect().await.unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    let st = r.rig.ctl.status();
    assert!(
        !matches!(
            st.state,
            SystemState::Connected | SystemState::Degraded { .. }
        ),
        "{st:?}"
    );
    assert!(
        st.last_error
            .as_deref()
            .unwrap_or("")
            .starts_with("relay_list_incomplete"),
        "typed warning missing: {:?}",
        st.last_error
    );
    assert_eq!(r.rig.ops("unblock"), 0, "the tunnel must not be permitted");
    assert!(!r.rig.mock.direct_permitted());

    r.rig.ctl.set_accept_incomplete_relay_list(true);
    r.rig.wait_connected().await;

    // Withdrawing the acceptance closes the tunnel again (fail closed).
    r.rig.ctl.set_accept_incomplete_relay_list(false);
    r.rig
        .wait_state(5, |s| matches!(s, SystemState::Blocked))
        .await;
    assert!(
        r.rig.count_ev(|e| matches!(
            e,
            SystemEvent::Blocked {
                network_blocked: true,
                ..
            }
        )) >= 1
    );
    assert!(r.rig.mock.leaks().is_empty());
    r.rig.ctl.disconnect(false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn incomplete_list_does_not_matter_without_protection_or_for_a_mock_engine() {
    let r = R::new(false, EngineKind::CTor, false);
    r.engine().set_relay_endpoints(vec![sa(1)], false);
    engine_ready(&r).await;
    r.rig.up().await; // protection off: no kill switch, nothing to be exact about
    r.rig.ctl.disconnect(false).await.unwrap();

    let m = R::new(true, EngineKind::Mock, false);
    m.engine().set_relay_endpoints(vec![sa(1)], false);
    engine_ready(&m).await;
    m.rig.up().await; // a mock engine dials nothing
    m.rig.ctl.disconnect(false).await.unwrap();
}

// ---- direct-path features (I2) -------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_direct_egress_feature_refuses_a_protected_session_and_only_warns_without_protection() {
    let r = R::new(true, EngineKind::Arti, false);
    r.rig
        .ctl
        .set_direct_egress_features(vec!["geoip_update_via=direct".into()]);
    let err = r.rig.ctl.connect().await.unwrap_err();
    assert_eq!(err.code(), "direct_egress_feature");
    assert!(
        clean(&r.rig.mock),
        "nothing may be installed: {:?}",
        r.rig.mock.state()
    );
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(
        r.rig
            .count_ev(|e| matches!(e, SystemEvent::DirectEgressFeature { refused: true, .. }))
            >= 1
    );
    // Through Tor (feature cleared): fine.
    r.rig.ctl.set_direct_egress_features(vec![]);
    r.engine_set_complete();
    r.rig.up().await;
    // Declared while a protected session runs: warning event + typed error, state untouched.
    r.rig
        .ctl
        .set_direct_egress_features(vec!["geoip_update_via=direct".into()]);
    assert!(r
        .rig
        .ctl
        .status()
        .last_error
        .unwrap_or_default()
        .starts_with("direct_egress_feature"),);
    r.rig.ctl.disconnect(false).await.unwrap();

    // Protection off: warn only.
    let w = R::new(false, EngineKind::Arti, false);
    w.rig
        .ctl
        .set_direct_egress_features(vec!["geoip_update_via=direct".into()]);
    w.engine_set_complete();
    w.rig.up().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(
        w.rig
            .count_ev(|e| matches!(e, SystemEvent::DirectEgressFeature { refused: false, .. }))
            >= 1
    );
    w.rig.ctl.disconnect(false).await.unwrap();
}

impl R {
    fn engine_set_complete(&self) {
        self.engine().set_relay_endpoints(vec![sa(1)], true);
    }
}

#[allow(dead_code)]
fn _types(_: RelayAddr) {}
