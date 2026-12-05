mod common;

use cirquora_core::{DispatchPolicy, Ipv6Policy, ProtectionState, SystemState};
use cirquora_netd::{MockBackend, Posture};
use cirquora_system::{ProtectionOpts, SystemEvent};
use common::*;
use std::time::Duration;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn protection_toggle_while_connected_has_no_window_and_needs_confirmation() {
    let rig = Rig::new(true);
    rig.up().await;
    let chain_len = rig.ev().len();

    // Off needs the confirmation flag.
    let e = rig
        .ctl
        .set_protection(false, ProtectionOpts::default())
        .await
        .unwrap_err();
    assert_eq!(e.code(), "confirmation_required");
    assert_eq!(rig.mock.state().fw, Posture::Armed, "nothing changed");

    rig.ctl
        .set_protection(false, ProtectionOpts::confirmed())
        .await
        .unwrap();
    let st = rig.ctl.status();
    assert_eq!(st.state, SystemState::Connected, "no interruption");
    assert_eq!(st.protection, ProtectionState::Off);
    assert!(!st.ip_protection_enabled);
    assert_eq!(rig.mock.state().fw, Posture::Disarmed);
    assert!(
        !rig.mock.direct_permitted(),
        "tunnel still up: traffic is inside the TUN, not direct"
    );
    assert!(
        !rig.ctl.settings().ip_protection,
        "stored for the next connect"
    );

    // Enable again: arms with the tunnel permit (Armed at once), no Connected -> Blocked flicker.
    rig.ctl
        .set_protection(true, ProtectionOpts::default())
        .await
        .unwrap();
    let st = rig.ctl.status();
    assert_eq!(st.protection, ProtectionState::Armed);
    assert_eq!(st.state, SystemState::Connected);
    assert_eq!(rig.mock.state().fw, Posture::Armed);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let state_events: Vec<_> = rig
        .ev()
        .into_iter()
        .skip(chain_len)
        .filter(|e| matches!(e, SystemEvent::StateChanged { .. }))
        .collect();
    assert!(
        state_events.is_empty(),
        "state must not move during toggles: {state_events:?}"
    );
    assert!(rig.mock.leaks().is_empty());
    assert_eq!(
        rig.count_ev(|e| matches!(e, SystemEvent::ProtectionChanged { .. })),
        2
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn protection_is_not_switched_off_while_blocked_unless_forced() {
    let rig = Rig::new(true);
    rig.up().await;
    rig.block_lanes(8);
    rig.wait_state(10, |s| *s == SystemState::Blocked).await;
    let e = rig
        .ctl
        .set_protection(false, ProtectionOpts::confirmed())
        .await
        .unwrap_err();
    assert_eq!(e.code(), "wrong_state", "{e}");
    assert_eq!(rig.mock.state().fw, Posture::Blocking, "still blocked");
    rig.ctl
        .set_protection(false, ProtectionOpts::forced())
        .await
        .unwrap();
    assert_eq!(rig.ctl.status().protection, ProtectionState::Off);
    assert_eq!(rig.mock.state().fw, Posture::Disarmed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn protection_off_never_blocks_but_says_so_then_pauses_and_resumes_the_tunnel() {
    let rig = Rig::new(false);
    rig.up().await;
    assert_eq!(rig.ctl.status().protection, ProtectionState::Off);
    assert_eq!(rig.mock.state().fw, Posture::Disarmed);
    rig.block_lanes(8);
    let st = rig.wait_state(10, |s| *s == SystemState::Blocked).await;
    assert_eq!(
        st.protection,
        ProtectionState::Off,
        "banner state, not a kill switch"
    );
    assert_eq!(rig.ops("block"), 0, "the helper is never asked to block");
    assert!(
        rig.count_ev(|e| matches!(
            e,
            SystemEvent::Blocked {
                network_blocked: false,
                ..
            }
        )) >= 1
    );
    // After the grace the tunnel is removed so that direct traffic works again.
    let paused = rig
        .ctl
        .wait_for(Duration::from_secs(5), |_| !rig.mock.state().tun_up)
        .await;
    assert!(paused.is_some(), "tunnel torn down");
    assert!(
        rig.mock.direct_permitted(),
        "protection off + Tor down: direct network is available"
    );
    assert_eq!(rig.count_ev(|e| matches!(e, SystemEvent::TunnelPaused)), 1);
    // Tor returns: the tunnel is rebuilt and the state recovers.
    rig.unblock_lanes(8);
    rig.wait_connected().await;
    assert!(rig.mock.state().tun_up && rig.mock.state().routes);
    assert!(!rig.mock.direct_permitted());
    assert_eq!(rig.count_ev(|e| matches!(e, SystemEvent::TunnelResumed)), 1);
    assert_eq!(rig.tun.acquired(), 2, "a second TUN device was acquired");
    assert_legal_chain(&rig.ev());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn enabling_protection_while_the_tunnel_is_paused_arms_first() {
    let rig = Rig::new(false);
    rig.up().await;
    rig.block_lanes(8);
    rig.ctl
        .wait_for(Duration::from_secs(5), |_| !rig.mock.state().tun_up)
        .await
        .expect("paused");
    rig.ctl
        .set_protection(true, ProtectionOpts::default())
        .await
        .unwrap();
    let ops: Vec<String> = rig
        .mock
        .ok_ops()
        .into_iter()
        .filter(|o| o != "status" && o != "verify")
        .collect();
    let n = ops.len();
    assert_eq!(&ops[n - 2..], ["arm_protection", "prepare"], "{ops:?}");
    assert!(!rig.mock.direct_permitted());
    assert!(rig.mock.leaks().is_empty());
    let st = rig.ctl.status();
    assert!(
        matches!(st.protection, ProtectionState::Blocking { .. }),
        "{:?}",
        st.protection
    );
    rig.unblock_lanes(8);
    rig.wait_connected().await;
    assert_eq!(rig.ctl.status().protection, ProtectionState::Armed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disconnect_and_restore_variants() {
    let rig = Rig::new(true);
    rig.up().await;
    rig.ctl.disconnect(false).await.unwrap();
    assert_eq!(rig.ctl.status().state, SystemState::Disconnected);
    assert_eq!(rig.ctl.status().protection, ProtectionState::Off);
    assert!(clean(&rig.mock));
    assert!(rig.ctl.pool().is_none());

    // disconnect(restore_network = true) also runs the stateless restore.
    rig.up().await;
    rig.ctl.disconnect(true).await.unwrap();
    assert!(clean(&rig.mock));
    assert!(rig.mock.ok_ops().iter().any(|o| o == "restore"));

    // restore() straight from Connected: stops the session and removes everything.
    rig.up().await;
    let rep = rig.ctl.restore().await.unwrap();
    assert!(!rep.already_clean && !rep.removed.is_empty());
    assert_eq!(rig.ctl.status().state, SystemState::Disconnected);
    assert!(clean(&rig.mock));
    let again = rig.ctl.restore().await.unwrap();
    assert!(again.already_clean, "idempotent");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        rig.count_ev(|e| matches!(e, SystemEvent::Restored { .. })),
        2
    );
    assert!(rig.mock.leaks().is_empty());
    assert_legal_chain(&rig.ev());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_with_protection_leaves_the_rules_and_reports_it() {
    let mock = MockBackend::shared();
    let rig = Rig::with(settings(true), mock.clone());
    rig.up().await;
    let rep = rig.ctl.shutdown().await;
    assert!(rep.rules_left_in_place, "{rep:?}");
    assert_eq!(
        rep.posture,
        Some(Posture::Blocking),
        "tunnel permit withdrawn, rules stay"
    );
    assert_eq!(mock.state().fw, Posture::Blocking);
    assert!(!mock.direct_permitted(), "not unprotected by accident");
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(
        rig.count_ev(|e| matches!(
            e,
            SystemEvent::Shutdown {
                rules_left_in_place: true
            }
        )),
        1
    );
    let st = rig.ctl.status();
    assert_eq!(st.state, SystemState::Disconnected);
    assert!(
        matches!(st.protection, ProtectionState::Blocking { .. }),
        "{:?}",
        st.protection
    );
    assert_eq!(rig.ctl.connect().await.unwrap_err().code(), "shutdown");
    drop(rig);
    assert_eq!(
        mock.state().fw,
        Posture::Blocking,
        "dropping the controller never touches the rules (I5)"
    );

    // A new process adopts the rules (daemon restart): reports Blocking, opens nothing.
    let rig2 = Rig::with(settings(true), mock.clone());
    let unblocks_before = rig2.ops("unblock");
    let a = rig2.ctl.adopt().await.unwrap();
    assert_eq!(a.posture, Posture::Blocking);
    let st = rig2.ctl.status();
    assert_eq!(st.state, SystemState::Disconnected);
    assert!(matches!(st.protection, ProtectionState::Blocking { .. }));
    assert_eq!(rig2.ops("unblock"), unblocks_before, "adopt opens nothing");
    // Connecting again takes over; the user disconnect gives the network back.
    rig2.up().await;
    rig2.ctl.disconnect(false).await.unwrap();
    assert!(clean(&mock));
    assert!(mock.leaks().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_without_protection_removes_the_tunnel() {
    let mock = MockBackend::shared();
    let rig = Rig::with(settings(false), mock.clone());
    rig.up().await;
    let rep = rig.ctl.shutdown().await;
    assert!(!rep.rules_left_in_place);
    assert!(clean(&mock), "{:?}", mock.state());
    let again = rig.ctl.shutdown().await;
    assert!(!again.rules_left_in_place, "idempotent");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn settings_are_validated_and_applied_live_or_on_reconnect() {
    let rig = Rig::new(true);
    // Invalid values are rejected everywhere and nothing is stored.
    let mut bad = settings(true);
    bad.lanes = 7;
    assert_eq!(
        rig.ctl.apply_settings(bad).await.unwrap_err().code(),
        "invalid_config"
    );
    let mut bad = settings(true);
    bad.lanes = 23;
    assert!(rig.ctl.apply_settings(bad).await.is_err());
    let mut bad = settings(true);
    bad.lane_rotation_secs = Some(30);
    assert!(rig.ctl.apply_settings(bad).await.is_err());
    assert_eq!(rig.ctl.settings().lanes, 8);

    // Not connected: stored.
    let mut s = settings(true);
    s.lanes = 10;
    rig.ctl.apply_settings(s).await.unwrap();
    assert_eq!(rig.ctl.status().lanes_total, 10);
    rig.up().await;
    assert_eq!(rig.ctl.status().lanes_alive, 10);

    // Live: lane count (make-before-break pool swap), dispatch, rotation; pending: ipv6, udp, lan, countries.
    let mut s = rig.ctl.settings();
    s.lanes = 12;
    s.dispatch = DispatchPolicy::RoundRobin;
    s.lane_rotation_secs = Some(3600);
    s.ipv6 = Ipv6Policy::Route;
    s.lan_exempt = false;
    let applied = rig.ctl.apply_settings(s).await.unwrap();
    assert_eq!(applied.live, ["lanes", "dispatch", "lane_rotation_secs"]);
    assert_eq!(applied.pending_reconnect, ["ipv6", "lan_exempt"]);
    assert_eq!(rig.ctl.pending_reconnect(), ["ipv6", "lan_exempt"]);
    // Interrupted would be Blocked/Connecting; while the new pool is still filling up it is `Degraded{n,12}`.
    assert!(
        matches!(
            rig.ctl.status().state,
            SystemState::Connected | SystemState::Degraded { .. }
        ),
        "never interrupted by the swap: {:?}",
        rig.ctl.status().state
    );
    rig.ctl
        .wait_for(Duration::from_secs(10), |s| {
            s.lanes_alive == 12 && s.lanes_total == 12 && s.state == SystemState::Connected
        })
        .await
        .expect("12 lanes and Connected");
    assert_eq!(rig.ctl.status().state, SystemState::Connected);
    assert!(
        rig.ev()
            .iter()
            .all(|e| !matches!(e, SystemEvent::Blocked { .. })),
        "the swap must not block the network"
    );
    // The kill switch is not changed through settings.
    let mut s = rig.ctl.settings();
    s.ip_protection = false;
    assert_eq!(
        rig.ctl.apply_settings(s).await.unwrap_err().code(),
        "wrong_state"
    );
    // Next connect uses the pending values.
    rig.ctl.disconnect(false).await.unwrap();
    rig.up().await;
    assert!(rig.ctl.pending_reconnect().is_empty());
    assert!(rig.mock.leaks().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn status_stream_is_coalesced_to_at_most_4_hz_in_production_timing() {
    use cirquora_system::{SystemConfig, SystemController, Timing};
    let mock = MockBackend::shared();
    let netd = std::sync::Arc::new(cirquora_netd::Engine::new(mock));
    let tor = RecEngine::new();
    let tun = cirquora_system::MemTunProvider::new(1500);
    let mut cfg = SystemConfig::for_tests();
    cfg.timing = Timing {
        publish_interval: Duration::from_millis(250),
        ..Timing::fast()
    };
    let ctl = SystemController::builder(netd, tor, tun)
        .config(cfg)
        .settings(settings(true))
        .build()
        .unwrap();
    let mut rx = ctl.subscribe();
    let t0 = tokio::time::Instant::now();
    // Lane probes keep changing the status (`last_ok`), so this is a steady stream: count for 2 s.
    let counter = tokio::spawn(async move {
        let mut n = 0u32;
        let end = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::timeout_at(end, rx.changed()).await.is_ok() {
            n += 1;
        }
        n
    });
    ctl.connect().await.unwrap();
    let _ = ctl
        .wait_for(Duration::from_secs(10), |s| {
            s.state == SystemState::Connected
        })
        .await;
    let n = counter.await.unwrap();
    let secs = t0.elapsed().as_secs_f64();
    assert!(n >= 2, "some updates arrived");
    assert!(
        n as f64 <= secs * 4.0 + 1.0,
        "{n} updates in {secs:.2}s exceeds 4 Hz"
    );
}

struct CountHook(
    std::sync::atomic::AtomicUsize,
    std::sync::atomic::AtomicUsize,
);
impl cirquora_system::StatsHook for CountHook {
    fn on_status(&self, _: &cirquora_core::SystemStatus) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    fn on_event(&self, _: &SystemEvent) {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stats_hook_receives_statuses_and_events() {
    let rig = Rig::new(true);
    let h = std::sync::Arc::new(CountHook(Default::default(), Default::default()));
    rig.ctl.add_hook(h.clone());
    rig.up().await;
    rig.ctl.disconnect(false).await.unwrap();
    // Hooks are fed from a background task: poll instead of sleeping a fixed time.
    for _ in 0..200 {
        if h.0.load(std::sync::atomic::Ordering::SeqCst) >= 3
            && h.1.load(std::sync::atomic::Ordering::SeqCst) >= 6
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(h.0.load(std::sync::atomic::Ordering::SeqCst) >= 3);
    assert!(h.1.load(std::sync::atomic::Ordering::SeqCst) >= 6);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn retry_and_refresh_commands() {
    let rig = Rig::new(true);
    assert_eq!(
        rig.ctl.refresh_lanes(&[]).unwrap_err().code(),
        "wrong_state"
    );
    rig.up().await;
    assert_eq!(rig.ctl.refresh_lanes(&[1, 2]).unwrap(), 2);
    assert_eq!(rig.ctl.refresh_lanes(&[99]).unwrap_err().code(), "engine");
    rig.block_lanes(8);
    rig.wait_state(10, |s| *s == SystemState::Blocked).await;
    rig.ctl.retry().await.unwrap();
    let st = rig.ctl.status();
    assert!(
        matches!(st.state, SystemState::Connecting { .. }),
        "retry shows Connecting for the retry window: {:?}",
        st.state
    );
    // Still dead: back to Blocked after the window, never Connected.
    rig.wait_state(5, |s| *s == SystemState::Blocked).await;
    assert_eq!(rig.mock.state().fw, Posture::Blocking);
    // retry() from Failed reconnects.
    rig.ctl.restore().await.unwrap();
    assert_eq!(rig.ctl.status().state, SystemState::Disconnected);
}
