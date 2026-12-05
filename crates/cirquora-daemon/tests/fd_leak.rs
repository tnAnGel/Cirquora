//! File-descriptor stability over start/stop cycles.
//!
//! This test lives in its own integration-test binary on purpose: the descriptor count is per process, and in
//! `manager.rs` the other tests run in parallel threads of the same process and open sockets of their own, which
//! made the count noisy (a hosted CI runner saw "before 38, after 60" with nothing leaking).
//! Descriptors are a unix notion, so the whole file is unix-only.
#![cfg(unix)]

mod common;
use common::*;
use std::time::Duration;

#[tokio::test]
async fn fd_count_is_stable_over_start_stop_cycles() {
    let e = env().await;
    let mut ids = vec![];
    for i in 0..10 {
        ids.push(create(&e.mgr, &format!("l{i}")).await.config.id);
    }
    // warm-up cycle (sqlite pool, tokio internals)
    e.mgr.start_many(&ids).await;
    e.mgr.stop_many(&ids).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let Some(base) = fd_count() else { return };
    for _ in 0..8 {
        let r = e.mgr.start_many(&ids).await;
        assert!(r.iter().all(|(_, r)| r.is_ok()));
        // connections too
        let v = e.mgr.get_proxy(&ids[0]).unwrap();
        let mut s = socks_connect(
            format!("127.0.0.1:{}", v.config.listen_port)
                .parse()
                .unwrap(),
            "x.invalid",
            1,
            None,
        )
        .await
        .unwrap();
        assert!(echo_roundtrip(&mut s).await);
        drop(s);
        e.mgr.stop_many(&ids).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let after = fd_count().unwrap();
    assert!(after <= base + 4, "fd leak: before {base}, after {after}");
    e.mgr.shutdown().await;
}
