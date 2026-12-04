//! Server hardening and the new additive operations: emergency ops are never throttled, the emergency
//! connection reserve, `reconcile`, identity pin, and the TUN hand-off (descriptor over SCM_RIGHTS on a real unix
//! socket; packet channel over the data pipe with an in-memory stream).
mod common;
use cirquora_netd::datapipe::{serve_data_channel, ChannelStats};
use cirquora_netd::peer::PeerIdentity;
use cirquora_netd::proto::*;
use cirquora_netd::store::MemStore;
use cirquora_netd::transport::BoxIo;
use cirquora_netd::{Engine, ErrorCode, MockBackend, NetdError};
use common::*;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

async fn raw_call(
    rd: &mut BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    wr: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>,
    id: u64,
    req: Request,
) -> ResponseFrame {
    let line = serde_json::to_string(&RequestFrame { id, request: req }).unwrap();
    wr.write_all(line.as_bytes()).await.unwrap();
    wr.write_all(b"\n").await.unwrap();
    let mut l = String::new();
    rd.read_line(&mut l).await.unwrap();
    serde_json::from_str(&l).unwrap()
}

fn code(f: &ResponseFrame) -> Option<ErrorCode> {
    match &f.outcome {
        Outcome::Error { error } => Some(error.code),
        _ => None,
    }
}

#[tokio::test]
async fn emergency_ops_are_never_rate_limited() {
    let (server, mock) = mock_server(|c| {
        c.mutating_burst = 1;
        c.mutating_per_sec = 0.0001;
        c.rate_burst = 2;
        c.rate_per_sec = 0.0001;
    });
    let (a, b) = tokio::io::duplex(1 << 20);
    let s = server.clone();
    tokio::spawn(async move { s.handle_connection(b, user()).await });
    let (rd, mut wr) = tokio::io::split(a);
    let mut rd = BufReader::new(rd);
    let h = raw_call(
        &mut rd,
        &mut wr,
        1,
        Request::Hello {
            version: PROTO_VERSION,
        },
    )
    .await;
    assert!(matches!(h.outcome, Outcome::Ok { .. }));
    // arm uses the single mutating token
    let arm = raw_call(
        &mut rd,
        &mut wr,
        2,
        Request::ArmProtection {
            plan: sample_plan().protection_plan(true),
        },
    )
    .await;
    assert!(matches!(arm.outcome, Outcome::Ok { .. }), "{arm:?}");
    // an ordinary mutating op is now throttled ...
    let t = raw_call(&mut rd, &mut wr, 3, Request::Unblock {}).await;
    assert_eq!(code(&t), Some(ErrorCode::RateLimited));
    // ... but block and restore never are, over many requests, on a drained connection bucket
    for i in 0..30u64 {
        let b = raw_call(&mut rd, &mut wr, 10 + i, Request::Block {}).await;
        assert_ne!(
            code(&b),
            Some(ErrorCode::RateLimited),
            "block #{i} was throttled"
        );
    }
    for i in 0..30u64 {
        let r = raw_call(
            &mut rd,
            &mut wr,
            100 + i,
            Request::Restore { confirm: None },
        )
        .await;
        assert!(
            matches!(r.outcome, Outcome::Ok { .. }),
            "restore #{i}: {r:?}"
        );
    }
    assert_eq!(mock.state().fw, Posture::Disarmed);
}

#[tokio::test]
async fn emergency_reserve_admits_restore_when_the_house_is_full() {
    let (server, mock) = mock_server(|c| {
        c.max_connections = 1;
        c.emergency_reserve = 1;
    });
    let (a1, b1) = tokio::io::duplex(1 << 16);
    let s = server.clone();
    tokio::spawn(async move { s.handle_connection(b1, user()).await });
    let (rd1, mut wr1) = tokio::io::split(a1);
    let mut rd1 = BufReader::new(rd1);
    raw_call(
        &mut rd1,
        &mut wr1,
        1,
        Request::Hello {
            version: PROTO_VERSION,
        },
    )
    .await;

    // second connection: over the normal limit, inside the reserve: emergency + read-only ops only
    let (a2, b2) = tokio::io::duplex(1 << 16);
    let s = server.clone();
    tokio::spawn(async move { s.handle_connection(b2, user()).await });
    let (rd2, mut wr2) = tokio::io::split(a2);
    let mut rd2 = BufReader::new(rd2);
    raw_call(
        &mut rd2,
        &mut wr2,
        1,
        Request::Hello {
            version: PROTO_VERSION,
        },
    )
    .await;
    let p = raw_call(
        &mut rd2,
        &mut wr2,
        2,
        Request::Prepare {
            plan: sample_plan(),
        },
    )
    .await;
    assert_eq!(
        code(&p),
        Some(ErrorCode::RateLimited),
        "ordinary mutation refused on the reserve slot"
    );
    let st = raw_call(&mut rd2, &mut wr2, 3, Request::Status {}).await;
    assert!(matches!(st.outcome, Outcome::Ok { .. }));
    let r = raw_call(&mut rd2, &mut wr2, 4, Request::Restore { confirm: None }).await;
    assert!(
        matches!(r.outcome, Outcome::Ok { .. }),
        "restore works on the reserve slot: {r:?}"
    );

    // third connection: beyond the reserve -> refused outright
    let (a3, b3) = tokio::io::duplex(1 << 16);
    let s = server.clone();
    tokio::spawn(async move { s.handle_connection(b3, user()).await });
    let (rd3, _wr3) = tokio::io::split(a3);
    let mut rd3 = BufReader::new(rd3);
    let mut l = String::new();
    rd3.read_line(&mut l).await.unwrap();
    let f: ResponseFrame = serde_json::from_str(&l).unwrap();
    assert_eq!(code(&f), Some(ErrorCode::RateLimited));
    let _ = mock;
}

#[tokio::test]
async fn reconcile_rearms_a_flushed_kill_switch_in_blocking_and_repairs_drift() {
    let mock = MockBackend::shared();
    let engine = Engine::new(mock.clone()).with_store(Arc::new(MemStore::default()));
    let plan = sample_plan();
    engine.connect(&plan).await.unwrap();
    engine.tor_usable().await.unwrap();
    assert_eq!(mock.state().fw, Posture::Armed);

    // all fine: nothing to repair, posture untouched (an active session is never put back into blocking)
    let r = engine.reconcile().await.unwrap();
    assert!(!r.rearmed && !r.reprepared && r.errors.is_empty(), "{r:?}");
    assert_eq!(mock.state().fw, Posture::Armed);

    // another tool flushed the firewall: re-armed on the safe side
    mock.tamper_flush();
    let r = engine.reconcile().await.unwrap();
    assert!(r.rearmed, "{r:?}");
    assert_eq!(mock.state().fw, Posture::Blocking);

    // gateway change / wake: routes and DNS gone, TUN still there
    mock.tamper_routes_gone();
    let r = engine.reconcile().await.unwrap();
    assert!(r.reprepared && !r.tun_recreated, "{r:?}");
    assert!(mock.state().routes && mock.state().dns);

    // TUN removed: re-created, the daemon must re-handoff
    mock.tamper_tun_gone();
    let r = engine.reconcile().await.unwrap();
    assert!(r.reprepared && r.tun_recreated, "{r:?}");
    assert!(mock.state().tun_up);

    // after a disconnect nothing is repaired
    engine.disconnect(Default::default()).await.unwrap();
    let r = engine.reconcile().await.unwrap();
    assert!(!r.rearmed && !r.reprepared, "{r:?}");
    assert_eq!(mock.state().fw, Posture::Disarmed);
}

#[tokio::test]
async fn set_protection_off_keeps_a_later_reconcile_reprepare_working() {
    let mock = MockBackend::shared();
    let engine = Engine::new(mock.clone()).with_store(Arc::new(MemStore::default()));
    let plan = sample_plan();
    assert!(plan.ip_protection);
    engine.connect(&plan).await.unwrap();
    engine.tor_usable().await.unwrap();
    engine
        .set_protection(false, &plan.protection_plan(false), true)
        .await
        .unwrap();
    assert_eq!(mock.state().fw, Posture::Disarmed);

    // drift while unprotected: the re-prepare must not demand an armed kill switch
    mock.tamper_routes_gone();
    let r = engine.reconcile().await.unwrap();
    assert!(r.reprepared && r.errors.is_empty(), "{r:?}");
    assert!(mock.state().routes && mock.state().dns);

    // and back on: the plan requires protection again
    engine
        .set_protection(true, &plan.protection_plan(false), true)
        .await
        .unwrap();
    mock.tamper_routes_gone();
    let r = engine.reconcile().await.unwrap();
    assert!(r.reprepared && r.errors.is_empty(), "{r:?}");
}

#[tokio::test]
async fn identity_pin_rejects_other_engines() {
    let mock = MockBackend::shared();
    let pin = cirquora_netd::config::IdentityPin {
        uids: vec![1000],
        gids: vec![],
        app_paths: vec![],
    };
    let e = Engine::new(mock).with_identity_pin(pin);
    assert!(e
        .arm_protection(&sample_plan().protection_plan(false))
        .await
        .is_ok());
    let mut other = sample_plan().protection_plan(false);
    other.identity.uid = Some(1001);
    assert!(matches!(
        e.arm_protection(&other).await,
        Err(NetdError::Invalid(_))
    ));
    let mut none = sample_plan().protection_plan(false);
    none.identity = ProcessIdentity::default();
    assert!(matches!(
        e.arm_protection(&none).await,
        Err(NetdError::Invalid(_))
    ));
    let mut p = sample_plan();
    p.identity.uid = Some(0);
    assert!(matches!(e.prepare(&p).await, Err(NetdError::Invalid(_))));
}

#[tokio::test]
async fn handoff_over_the_data_pipe_end_to_end() {
    let (server, mock) = mock_server(|_| {});
    mock.set_handoff_port(true);
    let client = client_for(server.clone());
    client
        .arm_protection(&sample_plan().protection_plan(false))
        .await
        .unwrap();
    // not prepared yet: refused
    let early = client
        .tun_handoff_via(|_| async { Err(std::io::Error::other("unused")) })
        .await;
    assert!(
        matches!(early, Err(NetdError::Order(_))),
        "{:?}",
        early.err()
    );
    client.prepare(&sample_plan()).await.unwrap();

    let sessions = server.data_sessions().clone();
    let h = client
        .tun_handoff_via(move |_pipe| async move {
            let (a, b) = tokio::io::duplex(1 << 16);
            let st = Arc::new(ChannelStats::default());
            tokio::spawn(async move { serve_data_channel(b, sessions, st).await });
            Ok(Box::new(a) as BoxIo)
        })
        .await
        .unwrap();
    assert_eq!(h.name(), "cirquora0");
    let mut tun = h.into_pipe().unwrap();
    let mut peer = mock.take_handoff_peer().app.expect("mock kept its end");
    peer.to_tun.send(vec![0x45, 0, 0, 20]).await.unwrap();
    let mut buf = [0u8; 2048];
    let n = tun.read_packet(&mut buf).await.unwrap();
    assert_eq!(&buf[..n], &[0x45, 0, 0, 20]);
    tun.write_packet(&[0x60, 1, 2]).await.unwrap();
    assert_eq!(peer.from_tun.recv().await.unwrap(), vec![0x60, 1, 2]);
    assert_eq!(tun.mtu(), 1500);
}

#[tokio::test]
async fn scm_rights_handoff_needs_a_descriptor_capable_connection() {
    let (server, _mock) = mock_server(|_| {});
    let client = client_for(server);
    client
        .arm_protection(&sample_plan().protection_plan(false))
        .await
        .unwrap();
    client.prepare(&sample_plan()).await.unwrap();
    // a duplex stream cannot carry descriptors: the helper refuses instead of dropping the fd silently
    let r = client.call(Request::TunHandoff {}).await;
    assert!(matches!(r, Err(NetdError::Unsupported(_))), "{r:?}");
    let _ = PeerIdentity::Unix {
        uid: 0,
        gid: 0,
        pid: None,
    };
}

#[cfg(unix)]
mod unix_scm {
    use super::*;
    use cirquora_netd::transport::unix::{bind, serve, UnixListenCfg};
    use cirquora_netd::transport::Endpoint;
    use cirquora_netd::{NetdClient, TunFraming};
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn the_descriptor_really_arrives_and_is_usable() {
        let dir = tempfile::tempdir().unwrap();
        let me = rustix::process::getuid().as_raw();
        let (server, mock) = {
            let mock = MockBackend::shared();
            let engine = Arc::new(Engine::new(mock.clone()));
            let mut c = cirquora_netd::ServerConfig::new(cirquora_netd::peer::PeerPolicy {
                allowed_uids: vec![me],
                allowed_sids: vec![],
                allow_root: false,
            });
            c.mutating_burst = 100;
            (cirquora_netd::NetdServer::new(engine, c), mock)
        };
        let sock = dir.path().join("netd.sock");
        let l = bind(&UnixListenCfg {
            path: sock.clone(),
            owner_uid: None,
            dir_owner: me,
        })
        .unwrap();
        let cancel = CancellationToken::new();
        tokio::spawn(serve(server, l, cancel.clone()));
        let ep = Endpoint {
            path: sock.to_str().unwrap().into(),
            expected_server_uids: vec![me],
            dir_owner: me,
        };
        let client = NetdClient::new(ep);
        client.hello().await.unwrap();
        // refused before prepare
        assert!(matches!(
            client.tun_handoff().await,
            Err(NetdError::Order(_))
        ));
        client
            .arm_protection(&sample_plan().protection_plan(false))
            .await
            .unwrap();
        client.prepare(&sample_plan()).await.unwrap();

        let h = client.tun_handoff().await.unwrap();
        assert_eq!(h.name(), "cirquora0");
        let (fd, framing) = h.into_fd().unwrap();
        assert_eq!(framing, TunFraming::Raw);
        // the received descriptor is one end of the mock's socketpair: write on ours, read on the mock's end
        let mut ours = UnixStream::from(fd);
        let mut theirs = mock.take_handoff_peer().unix.expect("mock kept its end");
        ours.write_all(b"packet-from-daemon").unwrap();
        let mut buf = [0u8; 18];
        theirs.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"packet-from-daemon");
        theirs.write_all(b"packet-to-daemon!!").unwrap();
        let mut b2 = [0u8; 18];
        ours.read_exact(&mut b2).unwrap();
        assert_eq!(&b2, b"packet-to-daemon!!");

        // the ordinary connection keeps working afterwards (the handoff used its own connection)
        assert_eq!(client.status().await.unwrap().posture, Posture::Blocking);
        // and a second handoff works too (re-handoff after reconcile)
        let _again = client.tun_handoff().await.unwrap();
        cancel.cancel();
    }
}
