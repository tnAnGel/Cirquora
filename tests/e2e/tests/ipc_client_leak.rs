#![cfg(unix)]
//! Regression test for a connection leak in `cirquora_ipc::IpcClient`: dropping the last handle
//! must close the socket. Without the guard the reader task keeps `Arc<Inner>` alive, so `Drop for Inner`
//! (which cancels the tasks) never runs and the connection stays open until the peer hangs up.
//! Consequence observed end-to-end: after 64 connect/ping/drop cycles the daemon's IPC connection
//! cap (64) is exhausted and every later client gets `Disconnected`.
//! Remove `
mod common;
use cirquora_ipc::{Endpoint, IpcClient};
use common::*;
use std::time::Duration;
use tokio::io::AsyncReadExt;

#[tokio::test(flavor = "multi_thread")]
async fn dropping_ipc_client_closes_the_connection() {
    let dir = short_tempdir();
    let sock = dir.path().join("l.sock");
    let l = tokio::net::UnixListener::bind(&sock).unwrap();
    let accept = tokio::spawn(async move { l.accept().await.unwrap().0 });
    let c = IpcClient::connect(&Endpoint::from_path(&sock))
        .await
        .unwrap();
    let mut server_side = accept.await.unwrap();
    drop(c);
    let mut b = [0u8; 8];
    let r = tokio::time::timeout(Duration::from_secs(2), server_side.read(&mut b)).await;
    assert!(
        matches!(r, Ok(Ok(0))),
        "peer should see EOF after the client handle is dropped: {r:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn many_short_lived_gui_connections_do_not_exhaust_the_daemon() {
    let mut d = Daemon::new();
    let _keep = d.start().await;
    for i in 0..200 {
        let c = d.client().await;
        c.ping()
            .await
            .unwrap_or_else(|e| panic!("connection {i} refused: {e:?}"));
    }
    d.terminate();
}
