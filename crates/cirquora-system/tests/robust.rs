//! Repetition without leaks, racing commands, and the invariants I1/I5/I7/I8/I10 as properties.
mod common;

use cirquora_core::{ProtectionState, SystemState};
use cirquora_netd::mock::{Fault, FaultWhen};
use cirquora_netd::Posture;
use cirquora_system::ProtectionOpts;
use cirquora_tunstack::testkit::ClientHost;
use common::*;
use proptest::prelude::*;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fifty_connect_disconnect_cycles_leak_nothing() {
    let rig = Rig::new(true);
    // Warm-up cycle so lazily created runtime/library state is excluded from the baseline.
    rig.up().await;
    rig.ctl.disconnect(false).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (tasks0, fds0) = (alive_tasks(), fd_count());
    for i in 0..50 {
        rig.ctl
            .connect()
            .await
            .unwrap_or_else(|e| panic!("cycle {i}: {e}"));
        if i % 2 == 0 {
            rig.wait_connected().await;
            let peer = rig.tun.next_peer(Duration::from_secs(5)).await.unwrap();
            let host = ClientHost::start(peer, 16 * 1024);
            let s = host
                .connect("93.184.216.34:443".parse().unwrap())
                .await
                .unwrap();
            let (mut r, mut w) = tokio::io::split(s);
            w.write_all(b"ping").await.unwrap();
            let mut b = [0u8; 4];
            tokio::time::timeout(Duration::from_secs(10), r.read_exact(&mut b))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(&b, b"ping");
        }
        rig.ctl
            .disconnect(false)
            .await
            .unwrap_or_else(|e| panic!("cycle {i}: {e}"));
        assert_eq!(rig.ctl.status().state, SystemState::Disconnected);
        assert!(clean(&rig.mock), "cycle {i}: {:?}", rig.mock.state());
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (tasks1, fds1) = (alive_tasks(), fd_count());
    assert_eq!(rig.mock.leaks().len(), 0, "{:?}", rig.mock.leaks());
    assert!(tasks1 <= tasks0 + 1, "task leak: {tasks0} -> {tasks1}");
    assert!(fds1 <= fds0 + 2, "fd leak: {fds0} -> {fds1}");
    assert!(rig.ctl.pool().is_none());
    assert!(
        rig.ctl.names().is_empty(),
        "name map is cleared per session"
    );
    assert_legal_chain(&rig.ev());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_commands_converge_without_a_window() {
    for seed in 0..6u64 {
        let rig = std::sync::Arc::new(Rig::new(true));
        let mut tasks = vec![];
        for t in 0..16u64 {
            let rig = rig.clone();
            tasks.push(tokio::spawn(async move {
                let mut x =
                    seed.wrapping_mul(0x9e3779b97f4a7c15) ^ t.wrapping_mul(0xbf58476d1ce4e5b9) | 1;
                for _ in 0..6 {
                    x = x
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    let c = &rig.ctl;
                    match (x >> 33) % 9 {
                        0 | 1 => drop(c.connect().await),
                        2 => drop(c.disconnect(false).await),
                        3 => drop(c.restore().await),
                        4 => drop(c.set_protection(false, ProtectionOpts::confirmed()).await),
                        5 => drop(c.set_protection(true, ProtectionOpts::default()).await),
                        6 => drop(c.retry().await),
                        7 => drop(c.refresh_lanes(&[])),
                        _ => {
                            if (x >> 20) % 2 == 0 {
                                rig.block_lanes(4)
                            } else {
                                rig.unblock_lanes(4)
                            }
                        }
                    }
                    tokio::time::sleep(Duration::from_millis((x >> 45) % 30)).await;
                }
            }));
        }
        for t in tasks {
            tokio::time::timeout(Duration::from_secs(60), t)
                .await
                .expect("a command hung (deadlock)")
                .expect("a command panicked");
        }
        assert!(
            rig.mock.leaks().is_empty(),
            "seed {seed}: {:?}",
            rig.mock.leaks()
        );
        rig.unblock_lanes(8);
        // Whatever happened, the user can always get out.
        rig.ctl
            .disconnect(false)
            .await
            .unwrap_or_else(|e| panic!("seed {seed}: final disconnect: {e}"));
        assert_eq!(
            rig.ctl.status().state,
            SystemState::Disconnected,
            "seed {seed}"
        );
        assert!(clean(&rig.mock), "seed {seed}: {:?}", rig.mock.state());
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_legal_chain(&rig.ev());
    }
}

#[derive(Clone, Debug)]
enum Cmd {
    Connect,
    Disconnect(bool),
    Restore,
    ProtOff,
    ProtOn,
    BlockLanes(u8),
    UnblockAll,
    CrashEngine,
    Inject(usize, usize, usize),
    KillHelper(u8),
    ReviveHelper,
    Sleep(u64),
    // Not generated: flushing the rules (root wins, threat model T6) makes ANY later helper step a model-level
    // leak; that case has its own test (`drift.rs`) with the repair measured instead.
    NetChange,
    TamperRoutes,
    RelayChange(u8),
}

fn arb_cmd() -> impl Strategy<Value = Cmd> {
    prop_oneof![
        3 => Just(Cmd::Connect),
        2 => any::<bool>().prop_map(Cmd::Disconnect),
        1 => Just(Cmd::Restore),
        1 => Just(Cmd::ProtOff),
        2 => Just(Cmd::ProtOn),
        2 => (1u8..9).prop_map(Cmd::BlockLanes),
        2 => Just(Cmd::UnblockAll),
        1 => Just(Cmd::CrashEngine),
        2 => (0usize..8, 1usize..4, 0usize..5).prop_map(|(a, b, c)| Cmd::Inject(a, b, c)),
        1 => (0u8..30).prop_map(Cmd::KillHelper),
        1 => Just(Cmd::ReviveHelper),
        3 => (10u64..200).prop_map(Cmd::Sleep),
        1 => Just(Cmd::NetChange),
        1 => Just(Cmd::TamperRoutes),
        2 => (0u8..40).prop_map(Cmd::RelayChange),
    ]
}

const OPS: [&str; 8] = [
    "arm_protection",
    "prepare",
    "verify",
    "status",
    "unblock",
    "block",
    "teardown",
    "disarm",
];

fn check_status_invariants(rig: &Rig) {
    let st = rig.ctl.status();
    let active = matches!(
        st.state,
        SystemState::Connecting { .. }
            | SystemState::Connected
            | SystemState::Degraded { .. }
            | SystemState::Blocked
    );
    // I7: Connected/Degraded only with a measured Armed kill switch (when it is on).
    if matches!(
        st.state,
        SystemState::Connected | SystemState::Degraded { .. }
    ) && st.ip_protection_enabled
    {
        assert_eq!(st.protection, ProtectionState::Armed, "I7: {st:?}");
    }
    // I8: protection never turns Off by itself: Off while active means the user confirmed it off.
    if active && st.protection == ProtectionState::Off {
        // Read from the same snapshot: a second read could race with the user switching protection back on.
        assert!(
            !st.ip_protection_enabled,
            "I8: protection Off without a user decision: {st:?}"
        );
    }
    // I1 over the permit model.
    assert!(rig.mock.leaks().is_empty(), "I1: {:?}", rig.mock.leaks());
}

async fn run_sequence(cmds: Vec<Cmd>) {
    let rig = Rig::new(true);
    for c in &cmds {
        match c {
            Cmd::Connect => drop(rig.ctl.connect().await),
            Cmd::Disconnect(r) => drop(rig.ctl.disconnect(*r).await),
            Cmd::Restore => drop(rig.ctl.restore().await),
            Cmd::ProtOff => drop(
                rig.ctl
                    .set_protection(false, ProtectionOpts::confirmed())
                    .await,
            ),
            Cmd::ProtOn => drop(
                rig.ctl
                    .set_protection(true, ProtectionOpts::default())
                    .await,
            ),
            Cmd::BlockLanes(n) => rig.block_lanes(*n),
            Cmd::UnblockAll => rig.unblock_lanes(8),
            Cmd::CrashEngine => rig.tor.fault.inner.crash("injected"),
            Cmd::Inject(o, n, w) => {
                let when = match w {
                    0 => FaultWhen::Before,
                    1 => FaultWhen::After,
                    k => FaultWhen::AfterSubstep(k - 2),
                };
                rig.mock.inject(Fault::new(OPS[*o], *n, when));
            }
            Cmd::KillHelper(k) => rig.mock.kill_after(*k as usize),
            Cmd::ReviveHelper => rig.mock.revive(),
            Cmd::Sleep(ms) => tokio::time::sleep(Duration::from_millis(*ms)).await,
            Cmd::NetChange => rig.ctl.notify_network_change(),
            Cmd::TamperRoutes => rig.mock.tamper_routes_gone(),
            Cmd::RelayChange(n) => {
                let set = (0..3u8)
                    .map(|k| std::net::SocketAddr::from(([203, 0, 113, n.wrapping_add(k)], 9001)))
                    .collect();
                rig.tor.fault.inner.set_relay_endpoints(set, true);
            }
        }
        check_status_invariants(&rig);
    }
    // I5: ending the process with protection on leaves the kill switch in the kernel.
    let before = rig.mock.state();
    if before.intent_protected && before.fw != Posture::Disarmed {
        let rep = rig.ctl.shutdown().await;
        let after = rig.mock.state();
        assert!(
            after.fw != Posture::Disarmed,
            "I5: shutdown removed the kill switch: {before:?} -> {after:?} ({rep:?})"
        );
    }
    // I10: after healing the helper, restore always ends clean, twice.
    rig.mock.revive();
    rig.mock.clear_faults();
    rig.ctl.restore().await.expect("restore");
    rig.ctl.restore().await.expect("restore again");
    assert!(clean(&rig.mock), "I10: {:?}", rig.mock.state());
    assert!(rig.mock.leaks().is_empty(), "I1: {:?}", rig.mock.leaks());
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_legal_chain(&rig.ev());
}

proptest! {
    #![proptest_config(ProptestConfig { cases: std::env::var("SYSTEM_PROP_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(14), max_shrink_iters: 0, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn invariants_hold_for_random_command_and_fault_sequences(cmds in proptest::collection::vec(arb_cmd(), 3..11)) {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().unwrap();
        rt.block_on(async { tokio::time::timeout(Duration::from_secs(90), run_sequence(cmds)).await.expect("sequence timed out") });
    }
}

/// Protection toggles racing with Tor-down events, relay-list changes and drift, all at once, checked while they
/// run: no leak under the permit model, I7 at every look, and the user can always get out.
#[derive(Clone, Debug)]
enum Toggle {
    Off,
    On,
    OffForced,
    Pause(u64),
}

#[derive(Clone, Debug)]
enum TorEv {
    Block(u8),
    Unblock,
    Crash,
    Pause(u64),
}

fn arb_toggle() -> impl Strategy<Value = Toggle> {
    prop_oneof![
        2 => Just(Toggle::Off),
        3 => Just(Toggle::On),
        1 => Just(Toggle::OffForced),
        3 => (1u64..60).prop_map(Toggle::Pause),
    ]
}

fn arb_tor() -> impl Strategy<Value = TorEv> {
    prop_oneof![
        3 => (1u8..9).prop_map(TorEv::Block),
        3 => Just(TorEv::Unblock),
        1 => Just(TorEv::Crash),
        3 => (1u64..80).prop_map(TorEv::Pause),
    ]
}

async fn run_race(toggles: Vec<Toggle>, tor: Vec<TorEv>, misc_seed: u64) {
    let rig = std::sync::Arc::new(Rig::new(true));
    rig.up().await;
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let monitor = {
        let (rig, done) = (rig.clone(), done.clone());
        tokio::spawn(async move {
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                check_status_invariants(&rig);
                tokio::time::sleep(Duration::from_millis(3)).await;
            }
        })
    };
    let t1 = {
        let rig = rig.clone();
        tokio::spawn(async move {
            for t in toggles {
                match t {
                    Toggle::Off => drop(
                        rig.ctl
                            .set_protection(false, ProtectionOpts::confirmed())
                            .await,
                    ),
                    Toggle::OffForced => drop(
                        rig.ctl
                            .set_protection(false, ProtectionOpts::forced())
                            .await,
                    ),
                    Toggle::On => drop(
                        rig.ctl
                            .set_protection(true, ProtectionOpts::default())
                            .await,
                    ),
                    Toggle::Pause(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
                }
            }
        })
    };
    let t2 = {
        let rig = rig.clone();
        tokio::spawn(async move {
            for e in tor {
                match e {
                    TorEv::Block(n) => rig.block_lanes(n),
                    TorEv::Unblock => rig.unblock_lanes(8),
                    TorEv::Crash => rig.tor.fault.inner.crash("injected"),
                    TorEv::Pause(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
                }
            }
        })
    };
    let t3 = {
        let rig = rig.clone();
        tokio::spawn(async move {
            let mut x = misc_seed | 1;
            for _ in 0..8 {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                match (x >> 33) % 4 {
                    0 => rig.ctl.notify_network_change(),
                    1 => rig.mock.tamper_routes_gone(),
                    2 => rig.tor.fault.inner.set_relay_endpoints(
                        vec![std::net::SocketAddr::from((
                            [203, 0, 113, (x >> 40) as u8],
                            9001,
                        ))],
                        true,
                    ),
                    _ => drop(rig.ctl.retry().await),
                }
                tokio::time::sleep(Duration::from_millis((x >> 50) % 40)).await;
            }
        })
    };
    for t in [t1, t2, t3] {
        tokio::time::timeout(Duration::from_secs(60), t)
            .await
            .expect("a racing task hung")
            .expect("a racing task panicked");
    }
    done.store(true, std::sync::atomic::Ordering::SeqCst);
    monitor
        .await
        .expect("the invariant monitor caught a violation");
    // The engine comes back: the session converges (or, protection having been confirmed off, stays usable).
    rig.unblock_lanes(8);
    assert!(rig.mock.leaks().is_empty(), "I1: {:?}", rig.mock.leaks());
    rig.ctl.disconnect(false).await.expect("disconnect");
    assert!(clean(&rig.mock), "{:?}", rig.mock.state());
    assert_legal_chain(&rig.ev());
}

proptest! {
    #![proptest_config(ProptestConfig { cases: std::env::var("SYSTEM_PROP_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(10), max_shrink_iters: 0, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn protection_toggles_racing_tor_down_events_never_leak(
        toggles in proptest::collection::vec(arb_toggle(), 4..14),
        tor in proptest::collection::vec(arb_tor(), 4..14),
        seed: u64,
    ) {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().unwrap();
        rt.block_on(async { tokio::time::timeout(Duration::from_secs(90), run_race(toggles, tor, seed)).await.expect("race timed out") });
    }
}
