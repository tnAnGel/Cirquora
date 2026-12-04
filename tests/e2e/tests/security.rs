#![cfg(unix)]
//! Security regression tests (`sec_*`): loopback-only defaults, no secrets in logs/exports/DB,
//! path traversal in export/import, malicious or oversized IPC frames.

mod common;
use cirquora_core::{ListenAuth, Profile};
use cirquora_ipc::Command;
use cirquora_storage::{ImportOptions, ProfileFormat, Storage};
use common::*;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

const SECRET: &str = "Sup3rS3cretValue-9f2c71";
const WRONG: &str = "WrongPassw0rd-4711";
const LEAK: &str = "hunter2-leak-test-5521";

fn rss_kib(pid: u32) -> u64 {
    let o = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout)
        .trim()
        .parse()
        .unwrap_or(0)
}

// ------------------------------------------------------------------ loopback only

#[tokio::test(flavor = "multi_thread")]
async fn sec_daemon_and_endpoints_listen_on_loopback_only() {
    let mut d = Daemon::new();
    let _c = d.start().await;
    let ports: Vec<u16> = (0..3).map(|_| free_port()).collect();
    let ps = ports
        .iter()
        .enumerate()
        .map(|(i, p)| proxy(&format!("l{i}"), *p, false))
        .collect();
    assert_eq!(d.import(ps).code, 0);
    assert_eq!(d.cli(&["start", "--all"]).code, 0);

    // Behavioural check: connecting through a non-loopback local address must fail.
    if let Ok(u) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if u.connect("192.0.2.1:9").is_ok() {
            let ip = u.local_addr().unwrap().ip();
            if !ip.is_loopback() && !ip.is_unspecified() {
                for p in &ports {
                    let r = tokio::time::timeout(
                        Duration::from_secs(2),
                        tokio::net::TcpStream::connect((ip, *p)),
                    )
                    .await;
                    assert!(!matches!(r, Ok(Ok(_))), "endpoint reachable on {ip}:{p}");
                }
            }
        }
    }
    // Structural check: every TCP listener of the daemon process is on a loopback address.
    let out = std::process::Command::new("lsof")
        .args([
            "-nP",
            "-a",
            "-p",
            &d.pid().to_string(),
            "-iTCP",
            "-sTCP:LISTEN",
            "-Fn",
        ])
        .output();
    if let Ok(o) = out {
        let text = String::from_utf8_lossy(&o.stdout);
        let names: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix('n')).collect();
        assert!(
            names.len() >= 3,
            "expected the endpoint listeners, got {names:?}"
        );
        for n in names {
            assert!(
                n.starts_with("127.0.0.1:") || n.starts_with("[::1]:"),
                "non-loopback listener: {n}"
            );
        }
    }
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn sec_external_bind_needs_explicit_opt_in_and_authentication() {
    let mut d = Daemon::new();
    let c = d.start().await;
    let mut wild = proxy("wild", free_port(), false);
    wild.listen_ip = "0.0.0.0".parse().unwrap();
    let r = c
        .request(Command::CreateProxy {
            config: wild.clone(),
        })
        .await;
    assert!(format!("{r:?}").contains("invalid_config"), "{r:?}");
    wild.allow_external = true;
    let r = c
        .request(Command::CreateProxy {
            config: wild.clone(),
        })
        .await;
    assert!(
        format!("{r:?}").contains("invalid_config"),
        "opt-in without auth: {r:?}"
    );
    wild.auth = Some(ListenAuth {
        username: "u".into(),
        secret_ref: "E2E_UNSET".into(),
    });
    let created = c
        .request(Command::CreateProxy {
            config: wild.clone(),
        })
        .await;
    assert!(created.is_ok(), "opt-in + auth is accepted: {created:?}");
    // ...but without the secret present it must not start listening (fail closed).
    let r = d.cli(&["start", "wild"]);
    assert_ne!(r.code, 0);
    assert!(port_free(wild.listen_port));
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn sec_authenticated_endpoint_rejects_anonymous_and_wrong_credentials() {
    let mut d = Daemon::new();
    d.envs
        .push(("CIRQUORA_SECRET_E2E_TOKEN".into(), SECRET.into()));
    let _c = d.start().await;
    let port = free_port();
    let mut p = proxy("authd", port, false);
    p.auth = Some(ListenAuth {
        username: "alice".into(),
        secret_ref: "E2E_TOKEN".into(),
    });
    assert_eq!(d.import(vec![p]).code, 0);
    assert_eq!(d.cli(&["start", "authd"]).code, 0);
    assert!(
        socks_connect(port, None).await.is_err(),
        "anonymous refused"
    );
    assert!(socks_connect(port, Some(("alice", WRONG))).await.is_err());
    assert!(socks_connect(port, Some(("mallory", SECRET)))
        .await
        .is_err());
    let mut s = socks_connect(port, Some(("alice", SECRET))).await.unwrap();
    assert!(echo_ok(&mut s).await);
    d.terminate();
}

// ------------------------------------------------------------------ secrets

#[tokio::test(flavor = "multi_thread")]
async fn sec_no_secrets_in_logs_exports_diagnostics_or_database() {
    let mut d = Daemon::new();
    d.log = "debug".into();
    d.envs
        .push(("CIRQUORA_SECRET_E2E_TOKEN".into(), SECRET.into()));
    let c = d.start().await;
    let port = free_port();
    let mut p = proxy("secretive", port, false);
    p.auth = Some(ListenAuth {
        username: "alice".into(),
        secret_ref: "E2E_TOKEN".into(),
    });
    // Import a document that also tries to smuggle a secret-looking field in.
    let mut prof = serde_json::to_value(&{
        let mut pr = Profile::empty();
        pr.proxies = vec![p];
        pr
    })
    .unwrap();
    prof["proxies"][0]["auth"]["password"] = LEAK.into();
    prof["proxies"][0]["password"] = LEAK.into();
    prof["api_token"] = LEAK.into();
    let r = d.import_text(&prof.to_string(), "json");
    assert!(r.code == 0 || r.code == 5, "{}{}", r.stdout, r.stderr);
    if r.code != 0 {
        // Strict parsing refused the smuggled fields: import the clean profile instead.
        let mut pr = Profile::empty();
        pr.proxies = vec![{
            let mut p = proxy("secretive", port, false);
            p.auth = Some(ListenAuth {
                username: "alice".into(),
                secret_ref: "E2E_TOKEN".into(),
            });
            p
        }];
        assert_eq!(
            d.import_text(&serde_json::to_string(&pr).unwrap(), "json")
                .code,
            0
        );
    }
    assert_eq!(d.cli(&["start", "secretive"]).code, 0);
    let mut s = socks_connect(port, Some(("alice", SECRET))).await.unwrap();
    assert!(echo_ok(&mut s).await);
    let _ = socks_connect(port, Some(("alice", WRONG))).await;
    let _ = socks_connect(port, Some(("alice", LEAK))).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let mut corpus: Vec<(String, String)> = vec![];
    for (name, args) in [
        ("export json", vec!["config", "export", "--format", "json"]),
        ("export toml", vec!["config", "export", "--format", "toml"]),
        ("cli logs", vec!["logs", "-n", "5000"]),
        ("config get", vec!["config", "get"]),
        ("list", vec!["list"]),
        ("inspect", vec!["inspect", "secretive"]),
    ] {
        let o = d.cli(&args);
        corpus.push((name.into(), format!("{}{}", o.stdout, o.stderr)));
    }
    let diag: serde_json::Value = c.call(Command::ExportDiagnostics).await.unwrap();
    corpus.push(("diagnostics".into(), diag.to_string()));
    let act = c
        .request(Command::ActivityQuery(Default::default()))
        .await
        .unwrap();
    corpus.push(("activity".into(), act.to_string()));
    drop(s);
    drop(c);
    corpus.push(("daemon stdout/stderr".into(), d.logs()));
    assert!(d.terminate().success());
    for f in std::fs::read_dir(&d.data).unwrap().filter_map(|e| e.ok()) {
        if f.path().is_file() {
            let bytes = std::fs::read(f.path()).unwrap();
            corpus.push((
                format!("file {:?}", f.file_name()),
                String::from_utf8_lossy(&bytes).into_owned(),
            ));
        }
    }
    corpus.push(("daemon logs after shutdown".into(), d.logs()));
    for (name, text) in &corpus {
        for needle in [SECRET, WRONG, LEAK] {
            assert!(
                !text.contains(needle),
                "secret {needle:?} leaked into: {name}"
            );
        }
    }
    let export = &corpus[0].1;
    assert!(
        export.contains("E2E_TOKEN"),
        "the reference name (not the secret) is exported"
    );
}

// ------------------------------------------------------------------ paths

#[tokio::test(flavor = "multi_thread")]
async fn sec_export_import_paths_cannot_escape_the_base_directory() {
    let root = short_tempdir();
    let base = root.path().join("base");
    let outside = root.path().join("outside");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    // A valid profile outside the base that an attacker would like imported.
    let mut p = Profile::empty();
    p.proxies = vec![proxy("planted", free_port(), false)];
    let planted = serde_json::to_string(&p).unwrap();
    std::fs::write(outside.join("planted.json"), &planted).unwrap();
    std::os::unix::fs::symlink(&outside, base.join("link")).unwrap();
    std::os::unix::fs::symlink(outside.join("planted.json"), base.join("file-link.json")).unwrap();

    let st = Storage::open(root.path().join("t.db")).await.unwrap();
    let evil = [
        "../outside/x.json",
        "a/../../outside/x.json",
        "./../outside/x.json",
        "/tmp/cirquora-e2e-abs.json",
        "..\\outside\\x.json",
        "C:\\x.json",
        "x\0.json",
        "link/x.json",
        "link/../x.json",
        "",
        "..",
    ];
    for rel in evil {
        assert!(
            st.export_to_file(&base, rel).await.is_err(),
            "export accepted {rel:?}"
        );
    }
    for rel in [
        "../outside/planted.json",
        "link/planted.json",
        "/etc/hosts",
        "file-link.json",
    ] {
        let r = st
            .import_from_file(&base, rel, &ImportOptions::default())
            .await;
        assert!(r.is_err(), "import accepted {rel:?}");
    }
    assert!(
        st.list_proxies().await.unwrap().is_empty(),
        "nothing imported from outside"
    );
    let created: Vec<_> = std::fs::read_dir(&outside)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name())
        .collect();
    assert_eq!(
        created.len(),
        1,
        "nothing written outside the base: {created:?}"
    );
    assert!(!std::path::Path::new("/tmp/cirquora-e2e-abs.json").exists());

    // Positive control: a normal relative path works and is owner-only.
    let dest = st.export_to_file(&base, "sub/ok.json").await.unwrap();
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(dest.starts_with(base.canonicalize().unwrap()));
    // Format is derived from the extension only; odd extensions are refused.
    assert!(st.export_to_file(&base, "x.exe").await.is_err());
    let _ = ProfileFormat::Json;
    st.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sec_cli_export_is_owner_only_and_failures_are_clean() {
    let mut d = Daemon::new();
    let _c = d.start().await;
    assert_eq!(d.import(vec![proxy("x", free_port(), false)]).code, 0);
    let out = d.dir.path().join("exp.json");
    assert_eq!(
        d.cli(&["config", "export", "-o", out.to_str().unwrap()])
            .code,
        0
    );
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&out).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let r = d.cli(&["config", "export", "-o", "/nonexistent-dir/x/exp.json"]);
    assert_ne!(r.code, 0);
    assert!(!r.stderr.contains("panicked"), "{}", r.stderr);
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn sec_ipc_socket_and_data_dir_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let mut d = Daemon::new();
    let _c = d.start().await;
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&d.sock), 0o600, "socket must be owner-only");
    assert_eq!(
        mode(d.sock.parent().unwrap()) & 0o077,
        0,
        "socket dir not accessible to others"
    );
    assert_eq!(mode(&d.data), 0o700, "data dir owner-only");
    d.terminate();
}

// ------------------------------------------------------------------ IPC abuse

async fn read_all_lines(r: &mut (impl AsyncBufReadExt + Unpin), secs: u64) -> (Vec<String>, bool) {
    let mut lines = vec![];
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let mut l = String::new();
        match tokio::time::timeout_at(end, r.read_line(&mut l)).await {
            Ok(Ok(0)) => return (lines, true),
            Ok(Ok(_)) => lines.push(l),
            Ok(Err(_)) => return (lines, true),
            Err(_) => return (lines, false),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sec_oversized_ipc_frames_are_rejected_without_memory_blowup() {
    let mut d = Daemon::new();
    let c = d.start().await;
    let before = rss_kib(d.pid());
    for with_newline in [false, true] {
        for _ in 0..3 {
            let s = tokio::net::UnixStream::connect(&d.sock).await.unwrap();
            let (r, mut w) = s.into_split();
            let mut r = BufReader::new(r);
            let chunk = vec![b'A'; 1024 * 1024];
            let mut sent = 0usize;
            // 40 MiB offered against a 10 MiB frame limit: the server must cut us off.
            for _ in 0..40 {
                if w.write_all(&chunk).await.is_err() {
                    break;
                }
                sent += chunk.len();
            }
            if with_newline {
                let _ = w.write_all(b"\n").await;
            }
            let (_, closed) = read_all_lines(&mut r, 5).await;
            assert!(closed, "connection must be closed after an oversized frame");
            assert!(
                sent < 40 * 1024 * 1024 || with_newline,
                "server kept reading unbounded data ({sent} B)"
            );
        }
    }
    assert!(d.is_alive());
    assert!(c.ping().await.is_ok(), "existing clients unaffected");
    assert!(d.client().await.ping().await.is_ok());
    let after = rss_kib(d.pid());
    assert!(
        after < before + 80 * 1024,
        "RSS grew {} MiB under oversized frames",
        (after.saturating_sub(before)) / 1024
    );
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn sec_malformed_ipc_input_gets_errors_not_crashes() {
    let mut d = Daemon::new();
    let c = d.start().await;
    let s = tokio::net::UnixStream::connect(&d.sock).await.unwrap();
    let (r, mut w) = s.into_split();
    let mut r = BufReader::new(r);
    let nested = format!("{}{}", "[".repeat(200_000), "]".repeat(200_000));
    let cases: Vec<Vec<u8>> = vec![
        b"{\"id\":1,\"protocol_version\":999,\"method\":\"ping\"}\n".to_vec(),
        b"{\"id\":2,\"method\":\"no_such_method\"}\n".to_vec(),
        b"{\"id\":3,\"method\":\"start_proxy\",\"params\":{\"id\":123}}\n".to_vec(),
        b"{\"id\":4,\"method\":\"import_profile\",\"params\":{\"text\":\"\\u0000\\ud800\"}}\n"
            .to_vec(),
        b"\xff\xfe\xfd not utf8\n".to_vec(),
        b"null\n".to_vec(),
        b"[]\n".to_vec(),
        format!("{nested}\n").into_bytes(),
        b"{\"id\":18446744073709551616,\"method\":\"ping\"}\n".to_vec(),
    ];
    let n = cases.len();
    for c in cases {
        w.write_all(&c).await.unwrap();
    }
    for i in 0..500 {
        let _ = w.write_all(format!("garbage line {i}\n").as_bytes()).await;
    }
    let (lines, _) = read_all_lines(&mut r, 4).await;
    assert!(
        lines.len() >= n.min(5),
        "server answered malformed input: {} lines",
        lines.len()
    );
    assert!(
        lines.iter().any(|l| l.contains("unsupported_version")),
        "newer protocol version is rejected explicitly: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .all(|l| l.contains("\"error\"") || l.contains("\"result\"")),
        "{lines:?}"
    );
    assert!(d.is_alive());
    assert!(c.ping().await.is_ok());
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn sec_ipc_slowloris_partial_frame_is_dropped() {
    let mut d = Daemon::new();
    let c = d.start().await;
    let mut s = tokio::net::UnixStream::connect(&d.sock).await.unwrap();
    s.write_all(b"{\"id\":1,").await.unwrap();
    let t = std::time::Instant::now();
    let mut buf = [0u8; 256];
    // Server's partial-frame timeout is 10 s: it must hang up on us by itself.
    let r = tokio::time::timeout(Duration::from_secs(20), s.read(&mut buf)).await;
    assert!(r.is_ok(), "stalled partial frame was never cut off");
    assert!(t.elapsed() < Duration::from_secs(18));
    assert!(c.ping().await.is_ok());
    d.terminate();
}
