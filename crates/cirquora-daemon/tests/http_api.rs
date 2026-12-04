#![cfg(feature = "http-api")]
mod common;
use cirquora_daemon::http_api;
use common::*;
use serde_json::Value;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const TOKEN: &str = "test-token-0123456789abcdef0123456789";

async fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    host: Option<&str>,
    token: Option<&str>,
    body: Option<&str>,
) -> (u16, Value) {
    // A heavily loaded machine (parallel test binaries, emulation) can occasionally drop a loopback
    // connection before the response is written; retry the transport a few times, but never mask a
    // real HTTP answer.
    for attempt in 0..4u32 {
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        let host = host.map(str::to_owned).unwrap_or_else(|| addr.to_string());
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
        if let Some(t) = token {
            req += &format!("Authorization: Bearer {t}\r\n");
        }
        if let Some(b) = body {
            req += &format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}",
                b.len()
            );
        } else {
            req += "Content-Length: 0\r\n\r\n";
        }
        let _ = s.write_all(req.as_bytes()).await;
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).to_string();
        let Some(status) = text.split(' ').nth(1).and_then(|v| v.parse::<u16>().ok()) else {
            eprintln!("empty/garbled response on attempt {attempt} for {method} {path}: {text:?}");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            continue;
        };
        let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
        return (status, serde_json::from_str(body).unwrap_or(Value::Null));
    }
    panic!("no HTTP response from {method} {path} after 4 attempts");
}

async fn list_exit(a: SocketAddr, id: &str) -> Value {
    let (_, list) = http(a, "GET", "/v1/proxies", None, Some(TOKEN), None).await;
    list.as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .map(|p| p["exit"]["ip"].clone())
        .unwrap_or(Value::Null)
}

#[tokio::test]
async fn api_auth_host_and_core_endpoints() {
    let e = env().await;
    let h = http_api::serve(e.mgr.clone(), TOKEN.into(), 0)
        .await
        .unwrap();
    assert!(h.addr.ip().is_loopback());
    let a = h.addr;

    // auth
    assert_eq!(http(a, "GET", "/v1/status", None, None, None).await.0, 401);
    assert_eq!(
        http(a, "GET", "/v1/status", None, Some("wrong"), None)
            .await
            .0,
        401
    );
    // DNS rebinding: wrong Host
    assert_eq!(
        http(
            a,
            "GET",
            "/v1/status",
            Some("evil.example:80"),
            Some(TOKEN),
            None
        )
        .await
        .0,
        403
    );

    let (c, st) = http(a, "GET", "/v1/status", None, Some(TOKEN), None).await;
    assert_eq!(c, 200);
    assert_eq!(st["engine"]["kind"], "mock");
    assert_eq!(st["endpoints"]["stopped"], 0);

    let v = create(&e.mgr, "api-ep").await;
    let id = v.config.id.to_string();
    let (c, list) = http(a, "GET", "/v1/proxies", None, Some(TOKEN), None).await;
    assert_eq!(c, 200);
    assert_eq!(list[0]["name"], "api-ep");
    assert_eq!(list[0]["state"], "stopped");

    let (c, r) = http(
        a,
        "POST",
        &format!("/v1/proxies/{id}/start"),
        None,
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(c, 200, "{r}");
    assert!(["ready", "healthy"].contains(&r["state"].as_str().unwrap()));
    // new identity for this endpoint only
    let before = list_exit(a, &id).await;
    let (c, r) = http(
        a,
        "POST",
        &format!("/v1/proxies/{id}/rotate"),
        None,
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(c, 200, "{r}");
    assert_eq!(r["rotation"]["ok"], true, "{r}");
    assert_ne!(r["rotation"]["new_ip"], Value::Null);
    assert_ne!(r["rotation"]["new_ip"], before);
    assert_eq!(r["proxy"]["exit"]["ip"], r["rotation"]["new_ip"]);
    assert_eq!(r["proxy"]["unique_exit"], true);
    let (c, r) = http(
        a,
        "POST",
        "/v1/proxies/nope/rotate",
        None,
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!((c, r["code"].as_str()), (404, Some("not_found")));
    let (c, r) = http(
        a,
        "POST",
        &format!("/v1/proxies/{id}/stop"),
        None,
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(c, 200);
    assert_eq!(r["state"], "stopped");
    let (c, r) = http(a, "POST", "/v1/proxies/nope/start", None, Some(TOKEN), None).await;
    assert_eq!(c, 404);
    assert_eq!(r["code"], "not_found");

    let (c, g) = http(
        a,
        "POST",
        "/v1/groups",
        None,
        Some(TOKEN),
        Some(r#"{"name":"team"}"#),
    )
    .await;
    assert_eq!(c, 201);
    assert_eq!(g["name"], "team");
    let (c, _) = http(
        a,
        "POST",
        "/v1/groups",
        None,
        Some(TOKEN),
        Some(r#"{"name":"x","evil":1}"#),
    )
    .await;
    assert!(c == 422 || c == 400);
    let (c, r) = http(
        a,
        "POST",
        "/v1/groups",
        None,
        Some(TOKEN),
        Some(r#"{"name":""}"#),
    )
    .await;
    assert_eq!(c, 400);
    assert_eq!(r["code"], "invalid_config");
    let (c, gl) = http(a, "GET", "/v1/groups", None, Some(TOKEN), None).await;
    assert_eq!(c, 200);
    assert_eq!(gl.as_array().unwrap().len(), 1);

    // oversized body refused
    let big = format!(r#"{{"name":"{}"}}"#, "a".repeat(200_000));
    let (c, _) = http(a, "POST", "/v1/groups", None, Some(TOKEN), Some(&big)).await;
    assert_eq!(c, 413);
    // no CORS headers: not asserting absence by parsing; routing of unknown paths
    assert_eq!(
        http(a, "GET", "/v1/unknown", None, Some(TOKEN), None)
            .await
            .0,
        404
    );

    h.stop().await;
    e.mgr.shutdown().await;
}

#[tokio::test]
async fn sec_api_disabled_by_default() {
    let e = env().await;
    let d = tempfile::tempdir().unwrap();
    assert!(http_api::spawn_if_enabled(&e.mgr, d.path())
        .await
        .unwrap()
        .is_none());
    e.mgr.shutdown().await;
}

#[cfg(unix)]
#[test]
fn sec_token_file_is_0600_and_stable() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let t1 = http_api::load_or_create_token(d.path()).unwrap();
    assert!(t1.len() >= 32);
    let m = std::fs::metadata(d.path().join("api-token")).unwrap();
    assert_eq!(m.permissions().mode() & 0o777, 0o600);
    assert_eq!(http_api::load_or_create_token(d.path()).unwrap(), t1);
}

/// an existing token file is tightened to 0600 and a planted symlink is refused.
#[cfg(unix)]
#[test]
fn sec_existing_token_file_is_tightened_and_symlinks_refused() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let d = tempfile::tempdir().unwrap();
    let t1 = http_api::load_or_create_token(d.path()).unwrap();
    let p = d.path().join("api-token");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(http_api::load_or_create_token(d.path()).unwrap(), t1);
    assert_eq!(
        std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o600
    );
    std::fs::remove_file(&p).unwrap();
    let other = d.path().join("other");
    std::fs::write(&other, "x".repeat(40)).unwrap();
    symlink(&other, &p).unwrap();
    let e = http_api::load_or_create_token(d.path()).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
}

#[tokio::test]
async fn api_stats_is_read_only_and_validated() {
    let e = env().await;
    let h = http_api::serve(e.mgr.clone(), TOKEN.into(), 0)
        .await
        .unwrap();
    let a = h.addr;
    // auth applies to the new routes too
    assert_eq!(
        http(a, "GET", "/v1/stats/overview", None, None, None)
            .await
            .0,
        401
    );
    let v = create(&e.mgr, "stats-ep").await;
    e.mgr.start_proxy(&v.config.id).await.unwrap();
    for _ in 0..50 {
        if e.mgr.get_proxy(&v.config.id).unwrap().status.exit.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    let (c, o) = http(a, "GET", "/v1/stats/overview", None, Some(TOKEN), None).await;
    assert_eq!(c, 200, "{o}");
    assert_eq!(o["collecting"], true);
    assert!(o["totals"]["probes_ok"].as_u64().unwrap() >= 1, "{o}");
    assert_eq!(o["live_exit_ips"], 1);
    assert!(o.get("network").is_some());

    let (c, r) = http(
        a,
        "GET",
        "/v1/stats/report?range=day&limit=5",
        None,
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(c, 200, "{r}");
    assert_eq!(r["range"], "day");
    assert_eq!(r["series"]["bucket_secs"], 3600);
    assert_eq!(r["top_exits"].as_array().unwrap().len(), 1);
    // no query: the default range
    let (c, r) = http(a, "GET", "/v1/stats/report", None, Some(TOKEN), None).await;
    assert_eq!((c, r["range"].as_str()), (200, Some("week")));

    for bad in [
        "/v1/stats/report?range=decade",
        "/v1/stats/report?limit=0",
        "/v1/stats/report?exit_sort=x",
        "/v1/stats/report?foo=1",
    ] {
        let (c, r) = http(a, "GET", bad, None, Some(TOKEN), None).await;
        assert_eq!(
            (c, r["code"].as_str()),
            (400, Some("invalid_config")),
            "{bad}"
        );
    }
    // read-only: nothing can be reset or exported over HTTP
    for (m, p) in [
        ("POST", "/v1/stats/reset"),
        ("DELETE", "/v1/stats/overview"),
        ("POST", "/v1/stats/report"),
        ("GET", "/v1/stats/export"),
    ] {
        let (c, _) = http(a, m, p, None, Some(TOKEN), Some("{}")).await;
        assert!(c == 404 || c == 405, "{m} {p} -> {c}");
    }
    h.stop().await;
}

#[tokio::test]
async fn system_status_is_read_only_and_authenticated() {
    let e = env().await;
    let h = http_api::serve(e.mgr.clone(), TOKEN.into(), 0)
        .await
        .unwrap();
    let a = h.addr;
    assert_eq!(
        http(a, "GET", "/v1/system/status", None, None, None)
            .await
            .0,
        401
    );
    let (st, v) = http(a, "GET", "/v1/system/status", None, Some(TOKEN), None).await;
    assert_eq!(st, 200);
    assert_eq!(v["state"]["state"], "disconnected");
    assert_eq!(v["ip_protection_enabled"], true);
    assert_eq!(v["lanes_alive"], 0);
    // nothing can be changed over HTTP: no write route exists
    for m in ["POST", "PUT", "DELETE"] {
        let (st, _) = http(a, m, "/v1/system/status", None, Some(TOKEN), Some("{}")).await;
        assert_eq!(st, 405, "{m}");
    }
    for p in [
        "/v1/system/connect",
        "/v1/system/disconnect",
        "/v1/system/restore",
    ] {
        let (st, _) = http(a, "POST", p, None, Some(TOKEN), Some("{}")).await;
        assert_eq!(st, 404, "{p} must not exist");
    }
    h.stop().await;
}
