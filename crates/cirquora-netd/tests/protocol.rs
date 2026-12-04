mod common;
use cirquora_netd::proto::*;
use common::*;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[test]
fn every_request_roundtrips() {
    let plan = sample_plan();
    let reqs = vec![
        Request::Hello {
            version: PROTO_VERSION,
        },
        Request::Prepare { plan: plan.clone() },
        Request::ArmProtection {
            plan: plan.protection_plan(true),
        },
        Request::UpdateRelayAllowlist {
            relays: plan.relay_allowlist.clone(),
        },
        Request::Block {},
        Request::Unblock {},
        Request::Teardown {},
        Request::Disarm {
            allow_tunnel_up: true,
            confirm: Some("t".into()),
        },
        Request::Restore { confirm: None },
        Request::Verify {},
        Request::Status {},
        Request::Heartbeat {},
        Request::TunHandoff {},
        Request::Reconcile {},
    ];
    for (i, r) in reqs.into_iter().enumerate() {
        let f = RequestFrame {
            id: i as u64,
            request: r,
        };
        let line = serde_json::to_vec(&f).unwrap();
        assert!(!line.contains(&b'\n'));
        assert_eq!(decode_request(&line).unwrap(), f);
    }
}

#[test]
fn wire_shape_is_stable() {
    let f = RequestFrame {
        id: 7,
        request: Request::Disarm {
            allow_tunnel_up: false,
            confirm: None,
        },
    };
    assert_eq!(
        serde_json::to_string(&f).unwrap(),
        r#"{"id":7,"request":{"op":"disarm","allow_tunnel_up":false}}"#
    );
    let f = RequestFrame {
        id: 1,
        request: Request::Block {},
    };
    assert_eq!(
        serde_json::to_string(&f).unwrap(),
        r#"{"id":1,"request":{"op":"block"}}"#
    );
    // allow_tunnel_up defaults to false when absent
    let d = decode_request(br#"{"id":2,"request":{"op":"disarm"}}"#).unwrap();
    assert_eq!(
        d.request,
        Request::Disarm {
            allow_tunnel_up: false,
            confirm: None
        }
    );
}

#[test]
fn malformed_frames_are_errors_not_panics() {
    let bad: Vec<&[u8]> = vec![
        b"", b"{", b"null", b"[]", b"{\"id\":1}", b"{\"id\":-1,\"request\":{\"op\":\"block\"}}",
        b"{\"id\":1,\"request\":{\"op\":\"nope\"}}",
        b"{\"id\":1,\"request\":{\"op\":\"block\",\"extra\":1}}",
        b"{\"id\":1,\"request\":{\"op\":\"hello\"}}",
        b"{\"id\":1,\"request\":{\"op\":\"hello\",\"version\":\"1\"}}",
        b"\xff\xfe\x00garbage",
        br#"{"id":1,"request":{"op":"prepare","plan":{"tun_name":"x"}}}"#,
        br#"{"id":1,"request":{"op":"update_relay_allowlist","relays":[{"ip":"999.1.1.1","port":9}]}}"#,
        br#"{"id":1,"request":{"op":"update_relay_allowlist","relays":[{"ip":"1.1.1.1","port":70000}]}}"#,
    ];
    for b in bad {
        assert!(
            decode_request(b).is_err(),
            "{:?}",
            String::from_utf8_lossy(b)
        );
    }
    assert!(decode_request(&vec![b' '; MAX_FRAME_BYTES + 1]).is_err());
}

#[test]
fn fuzzish_random_bytes_never_panic() {
    use rand::{Rng, SeedableRng};
    let mut rng = rand::rngs::StdRng::seed_from_u64(7);
    let seed = serde_json::to_vec(&RequestFrame {
        id: 1,
        request: Request::Prepare {
            plan: sample_plan(),
        },
    })
    .unwrap();
    for _ in 0..3000 {
        let mut b = seed.clone();
        for _ in 0..rng.gen_range(1..6) {
            let i = rng.gen_range(0..b.len());
            match rng.gen_range(0..3) {
                0 => b[i] = rng.gen(),
                1 => {
                    b.remove(i);
                }
                _ => b.insert(i, rng.gen()),
            }
        }
        if let Ok(f) = decode_request(&b) {
            let _ = f.request.validate(); // must not panic either
        }
    }
}

async fn raw(
    server: std::sync::Arc<cirquora_netd::NetdServer>,
) -> (
    BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    tokio::io::WriteHalf<tokio::io::DuplexStream>,
) {
    let (a, b) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move { server.handle_connection(b, user()).await });
    let (r, w) = tokio::io::split(a);
    (BufReader::new(r), w)
}

async fn send(w: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>, s: &str) {
    w.write_all(s.as_bytes()).await.unwrap();
    w.write_all(b"\n").await.unwrap();
}

async fn recv(
    r: &mut BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
) -> Option<ResponseFrame> {
    let mut l = String::new();
    if r.read_line(&mut l).await.unwrap() == 0 {
        return None;
    }
    Some(decode_response(l.trim_end().as_bytes()).unwrap())
}

fn code(r: &ResponseFrame) -> Option<cirquora_netd::ErrorCode> {
    match &r.outcome {
        Outcome::Error { error } => Some(error.code),
        _ => None,
    }
}

#[tokio::test]
async fn hello_is_required_and_version_is_checked() {
    let (srv, _m) = mock_server(|_| {});
    let (mut r, mut w) = raw(srv.clone()).await;
    send(&mut w, r#"{"id":1,"request":{"op":"status"}}"#).await;
    assert_eq!(
        code(&recv(&mut r).await.unwrap()),
        Some(cirquora_netd::ErrorCode::Protocol)
    );
    send(&mut w, r#"{"id":2,"request":{"op":"hello","version":99}}"#).await;
    assert_eq!(
        code(&recv(&mut r).await.unwrap()),
        Some(cirquora_netd::ErrorCode::Version)
    );
    send(&mut w, r#"{"id":3,"request":{"op":"hello","version":1}}"#).await;
    let ok = recv(&mut r).await.unwrap();
    assert!(
        matches!(ok.outcome, Outcome::Ok { result: ResponseBody::Hello { backend, .. } } if backend == "mock")
    );
    send(&mut w, r#"{"id":4,"request":{"op":"status"}}"#).await;
    assert!(matches!(
        recv(&mut r).await.unwrap().outcome,
        Outcome::Ok {
            result: ResponseBody::Status(_)
        }
    ));
}

#[tokio::test]
async fn oversize_frame_closes_connection() {
    let (srv, _m) = mock_server(|c| c.max_frame_bytes = 1024);
    let (mut r, mut w) = raw(srv).await;
    w.write_all(&vec![b'a'; 5000]).await.unwrap();
    w.write_all(b"\n").await.unwrap();
    assert_eq!(
        code(&recv(&mut r).await.unwrap()),
        Some(cirquora_netd::ErrorCode::Protocol)
    );
    assert!(recv(&mut r).await.is_none(), "connection closed");
}

#[tokio::test]
async fn garbage_frames_are_limited() {
    let (srv, _m) = mock_server(|c| c.max_bad_frames = 3);
    let (mut r, mut w) = raw(srv).await;
    for _ in 0..3 {
        send(&mut w, "not json").await;
        assert_eq!(
            code(&recv(&mut r).await.unwrap()),
            Some(cirquora_netd::ErrorCode::Protocol)
        );
    }
    assert!(recv(&mut r).await.is_none());
}

#[tokio::test]
async fn invalid_fields_never_reach_the_backend() {
    let (srv, mock) = mock_server(|_| {});
    let (mut r, mut w) = raw(srv).await;
    send(&mut w, r#"{"id":1,"request":{"op":"hello","version":1}}"#).await;
    recv(&mut r).await.unwrap();
    let mut p = sample_plan();
    p.tun_name = "x; rm -rf /".into();
    let f = RequestFrame {
        id: 2,
        request: Request::Prepare { plan: p },
    };
    send(&mut w, &serde_json::to_string(&f).unwrap()).await;
    assert_eq!(
        code(&recv(&mut r).await.unwrap()),
        Some(cirquora_netd::ErrorCode::Invalid)
    );
    let mut p = sample_plan().protection_plan(false);
    p.lan_ranges = vec!["0.0.0.0/0".parse().unwrap()];
    let f = RequestFrame {
        id: 3,
        request: Request::ArmProtection { plan: p },
    };
    send(&mut w, &serde_json::to_string(&f).unwrap()).await;
    assert_eq!(
        code(&recv(&mut r).await.unwrap()),
        Some(cirquora_netd::ErrorCode::Invalid)
    );
    assert!(mock.events().is_empty(), "backend untouched");
}

#[tokio::test]
async fn unauthorized_peer_is_refused_and_audited() {
    let audit = std::sync::Arc::new(cirquora_netd::audit::MemAudit::default());
    let a2 = audit.clone();
    let (srv, mock) = mock_server(move |c| c.audit = a2);
    let (a, b) = tokio::io::duplex(1 << 16);
    let s = srv.clone();
    tokio::spawn(async move {
        s.handle_connection(
            b,
            cirquora_netd::peer::PeerIdentity::Unix {
                uid: 1234,
                gid: 1,
                pid: None,
            },
        )
        .await
    });
    let (r, mut w) = tokio::io::split(a);
    let mut r = BufReader::new(r);
    let _ = w
        .write_all(b"{\"id\":1,\"request\":{\"op\":\"restore\"}}\n")
        .await;
    assert_eq!(
        code(&recv(&mut r).await.unwrap()),
        Some(cirquora_netd::ErrorCode::Unauthorized)
    );
    assert!(mock.events().is_empty());
    assert!(audit
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|e| e.outcome == "denied"));
}

#[tokio::test(start_paused = true)]
async fn rate_limits_apply() {
    let (srv, _m) = mock_server(|c| {
        c.rate_burst = 5;
        c.rate_per_sec = 0.001;
    });
    let (mut r, mut w) = raw(srv).await;
    send(&mut w, r#"{"id":1,"request":{"op":"hello","version":1}}"#).await;
    recv(&mut r).await.unwrap();
    let mut limited = 0;
    for i in 2..12 {
        send(
            &mut w,
            &format!(r#"{{"id":{i},"request":{{"op":"heartbeat"}}}}"#),
        )
        .await;
        if code(&recv(&mut r).await.unwrap()) == Some(cirquora_netd::ErrorCode::RateLimited) {
            limited += 1;
        }
    }
    assert!(limited >= 5, "limited {limited}");
}

#[tokio::test(start_paused = true)]
async fn mutating_requests_have_a_global_limit_but_restore_never_throttled() {
    let (srv, _m) = mock_server(|c| {
        c.mutating_burst = 2;
        c.mutating_per_sec = 0.001;
    });
    let (mut r, mut w) = raw(srv).await;
    send(&mut w, r#"{"id":1,"request":{"op":"hello","version":1}}"#).await;
    recv(&mut r).await.unwrap();
    let mut codes = vec![];
    for i in 2..6 {
        send(
            &mut w,
            &format!(r#"{{"id":{i},"request":{{"op":"teardown"}}}}"#),
        )
        .await;
        codes.push(code(&recv(&mut r).await.unwrap()));
    }
    assert_eq!(
        codes,
        vec![
            None,
            None,
            Some(cirquora_netd::ErrorCode::RateLimited),
            Some(cirquora_netd::ErrorCode::RateLimited)
        ]
    );
    send(&mut w, r#"{"id":9,"request":{"op":"restore"}}"#).await;
    assert!(matches!(
        recv(&mut r).await.unwrap().outcome,
        Outcome::Ok {
            result: ResponseBody::Restored(_)
        }
    ));
}

#[tokio::test]
async fn max_connections_enforced() {
    let (srv, _m) = mock_server(|c| {
        c.max_connections = 1;
        c.emergency_reserve = 0; // strict: the emergency reserve has its own test (tests/hardening.rs)
    });
    let (mut r1, mut w1) = raw(srv.clone()).await;
    send(&mut w1, r#"{"id":1,"request":{"op":"hello","version":1}}"#).await;
    recv(&mut r1).await.unwrap();
    let (mut r2, _w2) = raw(srv.clone()).await;
    assert_eq!(
        code(&recv(&mut r2).await.unwrap()),
        Some(cirquora_netd::ErrorCode::RateLimited)
    );
}

#[tokio::test]
async fn audit_log_is_secret_free() {
    let audit = std::sync::Arc::new(cirquora_netd::audit::MemAudit::default());
    let a2 = audit.clone();
    let (srv, _m) = mock_server(move |c| c.audit = a2);
    let cl = client_for(srv);
    cl.arm_protection(&sample_plan().protection_plan(false))
        .await
        .unwrap();
    let all = serde_json::to_string(&*audit.0.lock().unwrap()).unwrap();
    assert!(all.contains("arm_protection"));
    assert!(
        !all.contains("203.0.113.7"),
        "relay address leaked into audit log: {all}"
    );
    assert!(!all.contains("10.250"), "{all}");
}
