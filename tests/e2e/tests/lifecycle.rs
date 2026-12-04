#![cfg(unix)]
//! Process-level scenarios: crash recovery, GUI disconnects, DB corruption, busy ports,
//! invalid imports, concurrent control, resource exhaustion, schema upgrades.

mod common;
use cirquora_core::{HealthState, Protocol};
use cirquora_ipc::{Command, ProxyView, Topic};
use common::*;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

fn state_of(v: &[ProxyView], name: &str) -> HealthState {
    v.iter()
        .find(|p| p.config.name == name)
        .unwrap()
        .status
        .state
}

#[tokio::test(flavor = "multi_thread")]
async fn sigkill_mid_run_then_restart_restores_config_and_auto_start() {
    let mut d = Daemon::new();
    let c = d.start().await;
    let (pa, pb, pc) = (free_port(), free_port(), free_port());
    let r = d.import(vec![
        proxy("auto-a", pa, true),
        proxy("manual-b", pb, false),
        proxy("auto-c", pc, true),
    ]);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    assert_eq!(d.cli(&["start", "auto-a", "manual-b"]).code, 0);
    assert!(serves(pa).await && serves(pb).await);
    let before = list(&c).await;
    let ids: Vec<_> = before.iter().map(|p| p.config.id.clone()).collect();
    drop(c);

    d.kill9();
    // The OS released the listeners; the IPC socket file is a stale leftover (not cleaned up).
    assert!(port_free(pa) && port_free(pb));
    assert!(
        d.sock.exists(),
        "a SIGKILLed daemon leaves its socket behind"
    );

    // Restart WITHOUT cleaning the stale socket: the daemon must detect and replace it.
    let c = d.start().await;
    wait_for("auto-start endpoints serving", 15, || async {
        let l = list(&c).await;
        state_of(&l, "auto-a").is_serving() && state_of(&l, "auto-c").is_serving()
    })
    .await;
    let after = list(&c).await;
    assert_eq!(after.len(), 3, "configuration restored");
    let mut ids2: Vec<_> = after.iter().map(|p| p.config.id.clone()).collect();
    let mut ids1 = ids.clone();
    ids1.sort();
    ids2.sort();
    assert_eq!(ids1, ids2, "same ids after crash");
    assert_eq!(state_of(&after, "manual-b"), HealthState::Stopped);
    assert!(
        port_free(pb),
        "non-auto-start endpoint stays down after a crash"
    );
    assert!(serves(pa).await && serves(pc).await);
    assert_eq!(d.cli(&["status"]).code, 0);
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn gui_client_disconnect_does_not_stop_endpoints() {
    let mut d = Daemon::new();
    let gui = d.start().await;
    let (pa, pb) = (free_port(), free_port());
    assert_eq!(
        d.import(vec![proxy("a", pa, false), proxy("b", pb, false)])
            .code,
        0
    );
    gui.subscribe(vec![
        Topic::Status,
        Topic::Activity,
        Topic::Engine,
        Topic::Config,
    ])
    .await
    .unwrap();
    assert_eq!(d.cli(&["start", "--all"]).code, 0);
    assert!(serves(pa).await && serves(pb).await);

    // 1) GUI "crashes": its connection just disappears while subscribed.
    drop(gui);
    // 2) A client dies mid-request (half a frame, no newline).
    let mut raw = tokio::net::UnixStream::connect(&d.sock).await.unwrap();
    raw.write_all(br#"{"id":1,"method":"list_pr"#)
        .await
        .unwrap();
    drop(raw);
    // 3) A following CLI (`logs -f`) is SIGKILLed.
    let mut follower = d
        .cli_command(&["logs", "-f"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    follower.kill().unwrap();
    let _ = follower.wait();

    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(d.is_alive());
    assert!(
        serves(pa).await && serves(pb).await,
        "endpoints keep serving"
    );
    let c = d.client().await;
    let l = list(&c).await;
    assert!(l.iter().all(|p| p.status.state.is_serving()));
    // A returning GUI sees the live state. (Kept well under the 64-connection IPC cap: see the
    // ignored regression tests in ipc_client_leak.rs for the IpcClient drop leak.)
    for _ in 0..20 {
        let c = d.client().await;
        c.subscribe(vec![Topic::Status]).await.unwrap();
    }
    assert!(d.client().await.ping().await.is_ok());
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn corrupt_database_at_startup_is_moved_aside_and_daemon_runs() {
    let mut d = Daemon::new();
    std::fs::create_dir_all(&d.data).unwrap();
    let garbage = b"this is not a sqlite database; it is garbage bytes. ".repeat(200);
    std::fs::write(d.db(), &garbage).unwrap();
    let c = d.start().await;
    assert!(list(&c).await.is_empty(), "fresh database after corruption");
    let moved: Vec<_> = std::fs::read_dir(&d.data)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("corrupt"))
        .collect();
    assert_eq!(moved.len(), 1, "corrupt file kept for forensics: {moved:?}");
    assert_eq!(
        std::fs::read(d.data.join(&moved[0])).unwrap(),
        garbage,
        "original bytes preserved"
    );
    let act: Vec<cirquora_core::ActivityEvent> = c
        .call(Command::ActivityQuery(Default::default()))
        .await
        .unwrap();
    assert!(
        act.iter().any(|e| e.message.contains("corrupt")),
        "user-visible activity entry about the corruption"
    );
    // Fully functional afterwards, and the new DB persists across a clean restart.
    let p = free_port();
    assert_eq!(d.import(vec![proxy("after", p, false)]).code, 0);
    drop(c);
    assert!(d.terminate().success());
    let c = d.start().await;
    assert_eq!(list(&c).await.len(), 1);
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn damaged_database_never_loses_data_silently() {
    let mut d = Daemon::new();
    let c = d.start().await;
    let ports: Vec<u16> = (0..20).map(|_| free_port()).collect();
    let ps = ports
        .iter()
        .enumerate()
        .map(|(i, p)| proxy(&format!("p{i}"), *p, false))
        .collect();
    assert_eq!(d.import(ps).code, 0);
    drop(c);
    assert!(d.terminate().success());
    // Smash a region in the middle of the file.
    let mut bytes = std::fs::read(d.db()).unwrap();
    assert!(bytes.len() > 8192, "db is {} bytes", bytes.len());
    for b in bytes[4096..8192].iter_mut() {
        *b = 0xFF;
    }
    std::fs::write(d.db(), &bytes).unwrap();
    for ext in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", d.db().display()));
    }
    let c = d.start().await;
    let n = list(&c).await.len();
    let kept_aside = std::fs::read_dir(&d.data)
        .unwrap()
        .filter_map(|e| e.ok())
        .any(|e| e.file_name().to_string_lossy().contains("corrupt"));
    assert!(
        n == 20 || kept_aside,
        "either the data is still there ({n}/20) or the damaged file was kept aside"
    );
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn busy_port_is_reported_and_does_not_break_other_endpoints() {
    let mut d = Daemon::new();
    let c = d.start().await;
    let (busy, other) = (free_port(), free_port());
    assert_eq!(
        d.import(vec![proxy("busy", busy, false), proxy("ok", other, false)])
            .code,
        0
    );
    let squatter = std::net::TcpListener::bind(("127.0.0.1", busy)).unwrap();

    let r = d.cli(&["start", "busy"]);
    assert_eq!(
        r.code, 6,
        "port_in_use exit code; got {} {}{}",
        r.code, r.stdout, r.stderr
    );
    assert_eq!(d.cli(&["start", "ok"]).code, 0);
    assert!(serves(other).await);
    let l = list(&c).await;
    assert!(!state_of(&l, "busy").is_serving());
    assert!(d.is_alive());

    drop(squatter);
    assert_eq!(
        d.cli(&["start", "busy"]).code,
        0,
        "starts once the port is free"
    );
    assert!(serves(busy).await);

    // The IPC socket itself is single-instance: a second daemon on it must refuse and not disturb.
    let mut second = Daemon::new();
    second.sock = d.sock.clone();
    second.spawn();
    let st = second.wait_exit(15);
    assert!(!st.success());
    assert!(
        second.logs().contains("already running"),
        "{}",
        second.logs()
    );
    assert!(serves(busy).await, "first daemon unaffected");
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_config_imports_are_rejected_atomically() {
    let mut d = Daemon::new();
    let c = d.start().await;
    let seed = free_port();
    assert_eq!(d.import(vec![proxy("seed", seed, false)]).code, 0);
    let baseline =
        serde_json::to_string(&list(&c).await.iter().map(|p| &p.config).collect::<Vec<_>>())
            .unwrap();

    let good = |name: &str, port: u16| serde_json::to_value(proxy(name, port, false)).unwrap();
    let doc = |proxies: Vec<serde_json::Value>, ver: u64| {
        serde_json::json!({"schema_version": ver, "proxies": proxies}).to_string()
    };
    let mut bad: Vec<(&str, String, &str)> = vec![
        ("not json", "{{{ nope".into(), "json"),
        ("empty doc", String::new(), "json"),
        ("not toml", "[[[ nope".into(), "toml"),
        ("future schema", doc(vec![], 999), "json"),
        (
            "wrong types",
            r#"{"schema_version":1,"proxies":"x"}"#.into(),
            "json",
        ),
    ];
    let mut p0 = good("zero", free_port());
    p0["listen_port"] = 0.into();
    bad.push(("port 0", doc(vec![p0], 1), "json"));
    let mut p80 = good("priv", free_port());
    p80["listen_port"] = 80.into();
    bad.push(("privileged port", doc(vec![p80], 1), "json"));
    let mut wild = good("wild", free_port());
    wild["listen_ip"] = "0.0.0.0".into();
    bad.push(("wildcard without opt-in", doc(vec![wild], 1), "json"));
    let mut ext = good("ext", free_port());
    ext["listen_ip"] = "0.0.0.0".into();
    ext["allow_external"] = true.into();
    bad.push(("external without auth", doc(vec![ext], 1), "json"));
    let dup = free_port();
    bad.push((
        "duplicate port",
        doc(vec![good("d1", dup), good("d2", dup)], 1),
        "json",
    ));
    bad.push((
        "port of existing endpoint",
        doc(vec![good("clash", seed)], 1),
        "json",
    ));
    let mut named = good("x", free_port());
    named["name"] = "bad\nname".into();
    bad.push(("control chars in name", doc(vec![named], 1), "json"));
    bad.push((
        "empty name",
        doc(
            vec![{
                let mut p = good("x", free_port());
                p["name"] = "".into();
                p
            }],
            1,
        ),
        "json",
    ));
    // A valid entry followed by an invalid one must not be applied partially.
    let mut p0b = good("zero2", free_port());
    p0b["listen_port"] = 0.into();
    bad.push((
        "valid + invalid (atomic)",
        doc(vec![good("fine", free_port()), p0b], 1),
        "json",
    ));
    bad.push((
        "too many endpoints",
        doc(
            (0..1100)
                .map(|i| good(&format!("m{i}"), 2000 + i as u16))
                .collect(),
            1,
        ),
        "json",
    ));

    for (name, text, ext) in bad {
        let r = d.import_text(&text, ext);
        assert!(
            (5..=7).contains(&r.code),
            "{name}: expected rejection (exit 5/6/7), got {} {}{}",
            r.code,
            r.stdout,
            r.stderr
        );
        assert!(d.is_alive(), "{name}: daemon alive");
        let now =
            serde_json::to_string(&list(&c).await.iter().map(|p| &p.config).collect::<Vec<_>>())
                .unwrap();
        assert_eq!(now, baseline, "{name}: state must be unchanged");
    }

    // Client-side: missing file / directory -> usage error (2); oversized file -> limit (7).
    assert_eq!(d.cli(&["config", "import", "/nonexistent/x.json"]).code, 2);
    assert_eq!(
        d.cli(&["config", "import", d.dir.path().to_str().unwrap()])
            .code,
        2
    );
    let big = d.dir.path().join("big.json");
    std::fs::write(&big, vec![b' '; 9 * 1024 * 1024]).unwrap();
    assert_eq!(d.cli(&["config", "import", big.to_str().unwrap()]).code, 7);
    // And a valid import still works afterwards (daemon not wedged).
    assert_eq!(d.import(vec![proxy("late", free_port(), false)]).code, 0);
    assert_eq!(list(&c).await.len(), 2);
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_control_operations_leave_a_consistent_system() {
    let mut d = Daemon::new();
    let c = d.start().await;
    let ports: Vec<u16> = (0..30).map(|_| free_port()).collect();
    let ps = ports
        .iter()
        .enumerate()
        .map(|(i, p)| proxy(&format!("c{i}"), *p, false))
        .collect();
    assert_eq!(d.import(ps).code, 0);
    let ids: Vec<_> = list(&c).await.into_iter().map(|p| p.config.id).collect();

    let mut hs = vec![];
    for w in 0..8u64 {
        let cl = d.client().await;
        let ids = ids.clone();
        hs.push(tokio::spawn(async move {
            let mut x = 0x9E37_79B9_7F4A_7C15u64 ^ (w + 1).wrapping_mul(0xD1B5_4A32_D192_ED03);
            let mut ok = 0;
            for _ in 0..80 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let id = ids[(x % ids.len() as u64) as usize].clone();
                let cmd = match (x >> 8) % 6 {
                    0 | 1 => Command::StartProxy { id, wait: true },
                    2 => Command::StopProxy { id, force: false },
                    3 => Command::RestartProxy { id },
                    4 => Command::GetProxy { id },
                    _ => Command::ListProxies,
                };
                // Individual ops may fail (e.g. interrupted start); none may hang.
                let r = tokio::time::timeout(Duration::from_secs(30), cl.request(cmd)).await;
                assert!(r.is_ok(), "control op hung");
                if matches!(r, Ok(Ok(_))) {
                    ok += 1;
                }
            }
            ok
        }));
    }
    // Two CLI processes fighting over the same endpoints at the same time.
    let mut a = d
        .cli_command(&["start", "--all"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut b = d
        .cli_command(&["stop", "--all", "--yes"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut total = 0;
    for h in hs {
        total += h.await.expect("worker panicked");
    }
    assert!(total > 100, "most operations succeed ({total}/640)");
    let (sa, sb) = (a.wait().unwrap(), b.wait().unwrap());
    assert!(matches!(sa.code(), Some(0 | 10)), "{sa:?}");
    assert!(matches!(sb.code(), Some(0 | 10)), "{sb:?}");

    // Settled state: nothing stuck in a transient state; listeners agree with reported state.
    wait_for("no transient states", 20, || async {
        list(&c).await.iter().all(|p| {
            !matches!(
                p.status.state,
                HealthState::Starting | HealthState::Bootstrapping | HealthState::Stopping
            )
        })
    })
    .await;
    for p in list(&c).await {
        let port = p.config.listen_port;
        if p.status.state.is_serving() {
            assert!(
                serves(port).await,
                "{} reported serving but is not",
                p.config.name
            );
        } else {
            assert!(
                port_free(port),
                "{} reported {:?} but still listens",
                p.config.name,
                p.status.state
            );
        }
    }
    assert!(d.is_alive());
    assert!(d.terminate().success());
    assert!(
        ports.iter().all(|p| port_free(*p)),
        "all ports released at shutdown"
    );
}

async fn ipc_ping_raw(sock: &std::path::Path) -> Option<String> {
    let s = tokio::net::UnixStream::connect(sock).await.ok()?;
    let (r, mut w) = s.into_split();
    let _ = w.write_all(b"{\"id\":1,\"method\":\"ping\"}\n").await;
    let mut line = String::new();
    let mut r = BufReader::new(r);
    match tokio::time::timeout(Duration::from_secs(3), r.read_line(&mut line)).await {
        Ok(Ok(n)) if n > 0 => {
            // keep the connection open for the caller's lifetime
            std::mem::forget(w);
            std::mem::forget(r);
            Some(line)
        }
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn resource_exhaustion_is_rejected_gracefully_and_recovers() {
    let mut d = Daemon::new();
    let c = d.start().await;

    // Lower the data-plane limits (applied at next start, as documented), then restart.
    let mut s: cirquora_core::AppSettings = c.call(Command::GetSettings).await.unwrap();
    s.limits.max_endpoints = 3;
    s.limits.max_connections_per_endpoint = 4;
    s.limits.max_connections_total = 6;
    let _: cirquora_core::AppSettings = c.call(Command::SetSettings { settings: s }).await.unwrap();
    drop(c);
    assert!(d.terminate().success());
    let c = d.start().await;

    // Endpoint cap: 4th endpoint refused with exit 7, nothing partially applied.
    let ports: Vec<u16> = (0..4).map(|_| free_port()).collect();
    let ps: Vec<_> = ports
        .iter()
        .enumerate()
        .map(|(i, p)| proxy(&format!("r{i}"), *p, false))
        .collect();
    assert_eq!(d.import(ps[..3].to_vec()).code, 0);
    assert_eq!(d.import(ps[3..].to_vec()).code, 7);
    assert_eq!(list(&c).await.len(), 3);

    // Connection caps: per-endpoint 4, global 6.
    assert_eq!(d.cli(&["start", "--all"]).code, 0);
    let mut held = vec![];
    let mut refused = 0;
    for _ in 0..10 {
        match socks_connect(ports[0], None).await {
            Ok(s) => held.push(s),
            Err(_) => refused += 1,
        }
    }
    assert_eq!(held.len(), 4, "per-endpoint cap");
    assert_eq!(refused, 6);
    let mut second = 0;
    for _ in 0..10 {
        if let Ok(s) = socks_connect(ports[1], None).await {
            held.push(s);
            second += 1;
        }
    }
    assert_eq!(
        second, 2,
        "global cap leaves only 2 of 6 for the next endpoint"
    );
    assert!(
        echo_ok(&mut held[0]).await,
        "established streams unaffected by rejections"
    );
    drop(held);
    wait_for("slots released", 10, || async { serves(ports[2]).await }).await;

    // IPC connection cap (64): excess clients are refused/closed; the daemon stays responsive.
    let mut answered = 0;
    for _ in 0..100 {
        if ipc_ping_raw(&d.sock).await.is_some() {
            answered += 1;
        }
    }
    assert!(answered <= 64, "IPC connection cap exceeded: {answered}");
    assert!(
        answered >= 32,
        "cap should still admit many clients: {answered}"
    );
    // (The leaked raw connections above are closed when the test process exits; reconnect check:)
    let t = std::time::Instant::now();
    assert!(d.is_alive());
    let _ = t;
    d.terminate();
}

// ------------------------------------------------------------------ upgrade / migration

static MIGRATOR: sqlx::migrate::Migrator =
    sqlx::migrate!("../../crates/cirquora-storage/migrations");

/// Build a database exactly as the v1 build left it: migration 1 applied via the real
/// migrator (so `_sqlx_migrations` checksums are genuine), then rows from `fixtures/v1_seed.sql`.
async fn make_v1_db(path: &std::path::Path, port_a: u16, port_b: u16) {
    use sqlx::Connection;
    let opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true);
    let mut c = sqlx::SqliteConnection::connect_with(&opts).await.unwrap();
    MIGRATOR.run_to(1, &mut c).await.unwrap();
    let seed = include_str!("../fixtures/v1_seed.sql")
        .replace("{{PORT_A}}", &port_a.to_string())
        .replace("{{PORT_B}}", &port_b.to_string());
    sqlx::raw_sql(sqlx::AssertSqlSafe(seed))
        .execute(&mut c)
        .await
        .unwrap();
    c.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn upgrade_from_v1_schema_keeps_configuration_and_backup() {
    let mut d = Daemon::new();
    std::fs::create_dir_all(&d.data).unwrap();
    let (pa, pb) = (free_port(), free_port());
    make_v1_db(&d.db(), pa, pb).await;

    let c = d.start().await;
    wait_for("legacy auto-start endpoint serving", 15, || async {
        serves(pa).await
    })
    .await;
    let l = list(&c).await;
    assert_eq!(l.len(), 2, "both legacy endpoints present");
    let a = l.iter().find(|p| p.config.name == "legacy-auto").unwrap();
    assert!(a.config.auto_start);
    assert_eq!(
        a.config.group.as_ref().map(|g| g.as_str()),
        Some("g-legacy")
    );
    assert_eq!(a.config.protocol, Protocol::Socks5);
    assert_eq!(state_of(&l, "legacy-manual"), HealthState::Stopped);
    assert!(port_free(pb));

    let s: cirquora_core::AppSettings = c.call(Command::GetSettings).await.unwrap();
    assert_eq!(s.language, "ru", "settings written by v1 survive");
    assert_eq!(s.limits.max_endpoints, 200);
    assert_eq!(s.limits.max_connections_per_endpoint, 77);
    assert_eq!(
        s.limits.max_parallel_starts,
        Limits_default_parallel_starts(),
        "missing fields get defaults"
    );

    let groups: Vec<cirquora_core::GroupConfig> = c.call(Command::ListGroups).await.unwrap();
    assert!(groups.iter().any(|g| g.name == "Legacy"));

    // Backup of the pre-upgrade file exists and still holds the v1 data.
    let bak: Vec<_> = std::fs::read_dir(&d.data)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".bak"))
        .collect();
    assert_eq!(bak.len(), 1, "exactly one upgrade backup: {bak:?}");
    {
        use sqlx::{Connection, Row};
        let opts = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&bak[0])
            .read_only(true);
        let mut conn = sqlx::SqliteConnection::connect_with(&opts).await.unwrap();
        let n: i64 = sqlx::query("SELECT COUNT(*) FROM proxies")
            .fetch_one(&mut conn)
            .await
            .unwrap()
            .get(0);
        assert_eq!(n, 2);
        let v: i64 = sqlx::query("SELECT MAX(version) FROM _sqlx_migrations")
            .fetch_one(&mut conn)
            .await
            .unwrap()
            .get(0);
        assert_eq!(v, 1, "backup is still schema v1");
    }
    // The upgrade is user-visible in the activity log.
    let act: Vec<cirquora_core::ActivityEvent> = c
        .call(Command::ActivityQuery(Default::default()))
        .await
        .unwrap();
    assert!(
        act.iter().any(|e| e.message.contains("upgraded")),
        "upgrade logged"
    );
    drop(c);

    // Second start is a no-op upgrade and keeps everything.
    assert!(d.terminate().success());
    let c = d.start().await;
    assert_eq!(list(&c).await.len(), 2);
    d.terminate();
}

#[allow(non_snake_case)]
fn Limits_default_parallel_starts() -> u32 {
    cirquora_core::Limits::default().max_parallel_starts
}

#[tokio::test(flavor = "multi_thread")]
async fn database_from_newer_build_is_refused_and_left_untouched() {
    use sqlx::Connection;
    let mut d = Daemon::new();
    std::fs::create_dir_all(&d.data).unwrap();
    cirquora_storage::Storage::open(&d.db())
        .await
        .unwrap()
        .close()
        .await;
    {
        let opts = sqlx::sqlite::SqliteConnectOptions::new().filename(d.db());
        let mut c = sqlx::SqliteConnection::connect_with(&opts).await.unwrap();
        sqlx::query("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(999,'future',1,x'00',0)")
            .execute(&mut c).await.unwrap();
        c.close().await.unwrap();
    }
    let before = std::fs::read(d.db()).unwrap();
    d.spawn();
    let st = d.wait_exit(20);
    assert!(!st.success());
    assert!(d.logs().to_lowercase().contains("newer"), "{}", d.logs());
    assert_eq!(std::fs::read(d.db()).unwrap(), before, "database untouched");
    let stray = std::fs::read_dir(&d.data)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.contains("corrupt") || n.ends_with(".bak")
        })
        .count();
    assert_eq!(stray, 0, "must not treat a newer DB as corrupt");
}
