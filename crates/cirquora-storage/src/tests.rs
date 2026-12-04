use crate::db::MIGRATOR;
use crate::paths::data_dir_from;
use crate::profile::{migrate_with, Step};
use crate::*;
use cirquora_core::{
    ActivityEvent, AppSettings, CountryCode, GeoPolicy, GeoProfile, GroupConfig, GroupId,
    ListenAuth, LogLevel, Profile, ProfileId, Protocol, ProxyConfig, ProxyId, SCHEMA_VERSION,
};
use serde_json::json;
use sqlx::{ConnectOptions, Connection};
use std::path::Path;
use tempfile::TempDir;

async fn open_tmp() -> (TempDir, Storage) {
    let dir = TempDir::new().unwrap();
    let st = Storage::open(dir.path().join("c.db")).await.unwrap();
    (dir, st)
}

fn proxy(name: &str, port: u16) -> ProxyConfig {
    ProxyConfig::new(name, port, Protocol::Socks5)
}

fn group(name: &str) -> GroupConfig {
    GroupConfig {
        id: GroupId::new(),
        name: name.into(),
        defaults: Default::default(),
    }
}

fn ev(level: LogLevel, component: &str, msg: &str) -> ActivityEvent {
    ActivityEvent {
        ts_ms: 1,
        level,
        component: component.into(),
        proxy: None,
        message: msg.into(),
    }
}

// ------------------------------------------------------------------ CRUD

#[tokio::test]
async fn proxy_crud_roundtrip() {
    let (_d, st) = open_tmp().await;
    let mut p = proxy("one", 9050);
    st.create_proxy(&p).await.unwrap();
    assert_eq!(st.get_proxy(&p.id).await.unwrap().unwrap(), p);
    p.name = "renamed".into();
    p.listen_port = 9051;
    st.update_proxy(&p).await.unwrap();
    assert_eq!(st.list_proxies().await.unwrap(), vec![p.clone()]);
    st.delete_proxy(&p.id).await.unwrap();
    assert!(st.get_proxy(&p.id).await.unwrap().is_none());
    assert!(matches!(
        st.delete_proxy(&p.id).await,
        Err(cirquora_core::CirquoraError::NotFound(_))
    ));
    assert!(matches!(
        st.update_proxy(&p).await,
        Err(cirquora_core::CirquoraError::NotFound(_))
    ));
}

#[tokio::test]
async fn rejects_invalid_proxies_conflicts_and_unknown_groups() {
    let (_d, st) = open_tmp().await;
    assert!(st.create_proxy(&proxy("low", 80)).await.is_err());
    assert!(st.create_proxy(&proxy("", 9050)).await.is_err());
    let a = proxy("a", 9050);
    st.create_proxy(&a).await.unwrap();
    assert!(matches!(
        st.create_proxy(&proxy("b", 9050)).await,
        Err(cirquora_core::CirquoraError::PortInUse(_))
    ));
    assert!(st.create_proxy(&a).await.is_err(), "duplicate id");
    let mut c = proxy("c", 9060);
    c.group = Some(GroupId::new());
    assert!(st.create_proxy(&c).await.is_err(), "unknown group");
    // updating onto another proxy's port is rejected, onto own port is fine
    let b = proxy("b", 9051);
    st.create_proxy(&b).await.unwrap();
    let mut b2 = b.clone();
    b2.listen_port = 9050;
    assert!(st.update_proxy(&b2).await.is_err());
    st.update_proxy(&b).await.unwrap();
}

#[tokio::test]
async fn bulk_create_and_delete_are_atomic() {
    let (_d, st) = open_tmp().await;
    let ok = vec![proxy("a", 9100), proxy("b", 9101)];
    st.create_proxies(&ok).await.unwrap();
    let batch = vec![proxy("c", 9102), proxy("d", 9100)]; // second clashes
    assert!(st.create_proxies(&batch).await.is_err());
    assert_eq!(
        st.list_proxies().await.unwrap().len(),
        2,
        "nothing from failed batch stored"
    );
    let ids = vec![ok[0].id.clone(), ProxyId::new()];
    assert!(st.delete_proxies(&ids).await.is_err());
    assert_eq!(
        st.list_proxies().await.unwrap().len(),
        2,
        "failed bulk delete rolled back"
    );
    assert_eq!(
        st.delete_proxies(&[ok[0].id.clone(), ok[1].id.clone()])
            .await
            .unwrap(),
        2
    );
}

#[tokio::test]
async fn group_membership_and_delete_ungroups() {
    let (_d, st) = open_tmp().await;
    let g = group("Dev");
    st.create_group(&g).await.unwrap();
    assert!(st.create_group(&g).await.is_err());
    let mut p = proxy("a", 9200);
    p.group = Some(g.id.clone());
    let q = proxy("b", 9201);
    st.create_proxies(&[p.clone(), q.clone()]).await.unwrap();
    assert_eq!(st.list_proxies_in_group(&g.id).await.unwrap().len(), 1);
    st.set_proxies_group(std::slice::from_ref(&q.id), Some(&g.id))
        .await
        .unwrap();
    assert_eq!(st.list_proxies_in_group(&g.id).await.unwrap().len(), 2);
    assert_eq!(st.delete_group(&g.id).await.unwrap(), 2);
    let all = st.list_proxies().await.unwrap();
    assert_eq!(all.len(), 2, "proxies survive group deletion");
    assert!(all.iter().all(|p| p.group.is_none()));
    assert!(st.get_group(&g.id).await.unwrap().is_none());
    assert!(st
        .set_proxies_group(&[p.id.clone()], Some(&g.id))
        .await
        .is_err());
    let mut ng = group("x");
    ng.name = "\n".into();
    assert!(st.create_group(&ng).await.is_err());
}

#[tokio::test]
async fn geo_profile_crud_and_validation() {
    let (_d, st) = open_tmp().await;
    let de = CountryCode::new("de").unwrap();
    let mut g = GeoProfile {
        id: ProfileId::new(),
        name: "EU".into(),
        policy: GeoPolicy {
            allow: vec![de.clone()],
            exclude: vec![],
            strict: true,
        },
    };
    st.create_geo_profile(&g).await.unwrap();
    g.name = "EU2".into();
    st.update_geo_profile(&g).await.unwrap();
    assert_eq!(st.get_geo_profile(&g.id).await.unwrap().unwrap(), g);
    let mut bad = g.clone();
    bad.id = ProfileId::new();
    bad.policy.exclude = vec![de];
    assert!(st.create_geo_profile(&bad).await.is_err());
    st.delete_geo_profile(&g.id).await.unwrap();
    assert!(st.delete_geo_profile(&g.id).await.is_err());
}

#[tokio::test]
async fn settings_roundtrip_and_validation() {
    let (_d, st) = open_tmp().await;
    assert_eq!(st.settings().await.unwrap(), AppSettings::default());
    let mut s = AppSettings {
        language: "ru".into(),
        ..Default::default()
    };
    s.limits.log_retention_rows = 500;
    st.set_settings(&s).await.unwrap();
    assert_eq!(st.settings().await.unwrap(), s);
    s.telemetry = true;
    assert!(st.set_settings(&s).await.is_err());
    s.telemetry = false;
    s.language = "xx".into();
    assert!(st.set_settings(&s).await.is_err());
    st.set_setting("ui.sidebar", &json!({"w": 3}))
        .await
        .unwrap();
    assert_eq!(
        st.get_setting("ui.sidebar").await.unwrap(),
        Some(json!({"w": 3}))
    );
    assert!(st.set_setting("app_settings", &json!(1)).await.is_err());
    assert!(st.set_setting("Bad Key", &json!(1)).await.is_err());
}

#[tokio::test]
async fn persists_across_reopen() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("c.db");
    let p = proxy("keep", 9300);
    {
        let st = Storage::open(&path).await.unwrap();
        st.create_proxy(&p).await.unwrap();
        st.close().await;
    }
    let st = Storage::open(&path).await.unwrap();
    assert!(st.recovery_report().is_clean());
    assert_eq!(st.list_proxies().await.unwrap(), vec![p]);
    assert_eq!(st.schema_version().await.unwrap(), 5);
}

// ------------------------------------------------------------------ activity / traffic

#[tokio::test]
async fn activity_log_is_bounded() {
    let (_d, st) = open_tmp().await;
    let mut s = AppSettings::default();
    s.limits.log_retention_rows = 100;
    st.set_settings(&s).await.unwrap();
    let batch: Vec<_> = (0..1000)
        .map(|i| ev(LogLevel::Info, "engine", &format!("m{i}")))
        .collect();
    for chunk in batch.chunks(10) {
        st.append_activity_batch(chunk).await.unwrap();
        assert!(st.activity_count().await.unwrap() <= 100 + 128 + 10);
    }
    st.trim_activity().await.unwrap();
    assert_eq!(st.activity_count().await.unwrap(), 100);
    let newest = st
        .query_activity(&ActivityQuery {
            limit: 1,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        newest[0].event.message, "m999",
        "oldest rows are trimmed first"
    );
}

#[tokio::test]
async fn activity_query_filters() {
    let (_d, st) = open_tmp().await;
    let pid = ProxyId::new();
    let mut e = ev(LogLevel::Error, "proxy", "connect failed 100%_x");
    e.proxy = Some(pid.clone());
    st.append_activity_batch(&[
        ev(LogLevel::Debug, "engine", "boot"),
        ev(LogLevel::Info, "engine", "ready"),
        ev(LogLevel::Warn, "health", "slow probe"),
        e,
    ])
    .await
    .unwrap();
    let q = |f: &dyn Fn(&mut ActivityQuery)| {
        let mut q = ActivityQuery::default();
        f(&mut q);
        q
    };
    let n = |q: ActivityQuery| {
        let st = st.clone();
        async move { st.query_activity(&q).await.unwrap().len() }
    };
    assert_eq!(n(q(&|_| {})).await, 4);
    assert_eq!(n(q(&|q| q.min_level = Some(LogLevel::Warn))).await, 2);
    assert_eq!(n(q(&|q| q.level = Some(LogLevel::Info))).await, 1);
    assert_eq!(n(q(&|q| q.component = Some("engine".into()))).await, 2);
    assert_eq!(n(q(&|q| q.text = Some("SLOW".into()))).await, 1);
    assert_eq!(
        n(q(&|q| q.text = Some("100%_".into()))).await,
        1,
        "LIKE wildcards are escaped"
    );
    assert_eq!(n(q(&|q| q.text = Some("%".into()))).await, 1);
    assert_eq!(n(q(&|q| q.proxy = Some(pid.clone()))).await, 1);
    assert_eq!(n(q(&|q| q.limit = 2)).await, 2);
}

#[tokio::test]
async fn sec_activity_log_redacts_secrets() {
    let (_d, st) = open_tmp().await;
    st.append_activity(&ev(
        LogLevel::Info,
        "proxy",
        "auth password=hunter2 ok; Authorization: Bearer abc.def.ghi via socks5://bob:pw123@host:1080/x token: t0k3n",
    ))
    .await
    .unwrap();
    let m = &st.query_activity(&ActivityQuery::default()).await.unwrap()[0]
        .event
        .message;
    for leak in ["hunter2", "abc.def.ghi", "bob", "pw123", "t0k3n"] {
        assert!(!m.contains(leak), "leaked {leak}: {m}");
    }
    assert!(m.contains("[REDACTED]") && m.contains("host:1080"));
}

#[test]
fn sec_redact_edge_cases() {
    assert_eq!(redact("nothing to hide"), "nothing to hide");
    assert_eq!(
        redact("secret_ref=my-key done"),
        "secret_ref=[REDACTED] done"
    );
    assert_eq!(redact("PASSWORD: \"x y\""), "PASSWORD: \"[REDACTED] y\"");
    assert_eq!(redact("passwords are fine"), "passwords are fine");
    assert!(redact(&"é".repeat(5000)).len() < 2100);
    assert!(!redact("a\nb\0c").contains('\n'));
}

#[tokio::test]
async fn traffic_is_aggregated_per_hour() {
    let (_d, st) = open_tmp().await;
    let id = ProxyId::new();
    for i in 0..500 {
        st.record_traffic(
            &id,
            7200 + i,
            TrafficDelta {
                bytes_in: 10,
                bytes_out: 5,
                connections: 1,
                errors: 0,
            },
        )
        .await
        .unwrap();
    }
    st.record_traffic(
        &id,
        7200 + 3600,
        TrafficDelta {
            bytes_in: 1,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let s = st.traffic_series(Some(&id), 0, 100).await.unwrap();
    assert_eq!(s.len(), 2, "one row per hour, not per event");
    assert_eq!(
        (s[0].bytes_in, s[0].bytes_out, s[0].connections),
        (5000, 2500, 500)
    );
    assert_eq!(
        st.traffic_series(Some(&ProxyId::new()), 0, 100)
            .await
            .unwrap()
            .len(),
        0
    );
}

// ------------------------------------------------------------------ migrations / recovery

async fn raw_conn(path: &Path) -> sqlx::SqliteConnection {
    sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .connect()
        .await
        .unwrap()
}

#[tokio::test]
async fn migrates_old_schema_fixture_and_keeps_backup() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("old.db");
    let p = proxy("legacy", 9400);
    {
        // Fixture: a database created by the v1 build (only migration 1 applied).
        let mut c = raw_conn(&path).await;
        MIGRATOR.run_to(1, &mut c).await.unwrap();
        sqlx::query(
            "INSERT INTO proxies(id,name,listen_ip,listen_port,config_json,created_ms,updated_ms) VALUES(?,?,?,?,?,0,0)",
        )
        .bind(p.id.as_str())
        .bind(&p.name)
        .bind(p.listen_ip.to_string())
        .bind(p.listen_port as i64)
        .bind(serde_json::to_string(&p).unwrap())
        .execute(&mut c)
        .await
        .unwrap();
        c.close().await.unwrap();
    }
    let st = Storage::open(&path).await.unwrap();
    let r = st.recovery_report();
    assert_eq!((r.upgraded_from, r.upgraded_to), (Some(1), Some(5)));
    let bak = r.backup_path.clone().unwrap();
    assert!(bak.exists() && bak.to_string_lossy().ends_with(".bak"));
    assert_eq!(st.list_proxies().await.unwrap(), vec![p.clone()]);
    assert_eq!(st.schema_version().await.unwrap(), 5);
    st.close().await;
    // backup is itself a valid v1 database holding the data
    let mut c = raw_conn(&bak).await;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM proxies")
        .fetch_one(&mut c)
        .await
        .unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn refuses_database_from_newer_build() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("c.db");
    Storage::open(&path).await.unwrap().close().await;
    let mut c = raw_conn(&path).await;
    sqlx::query(
        "INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(999,'future',1,x'00',0)",
    )
    .execute(&mut c)
    .await
    .unwrap();
    c.close().await.unwrap();
    let err = Storage::open(&path).await.err().unwrap().to_string();
    assert!(err.contains("newer"), "{err}");
    assert!(path.exists(), "DB untouched");
}

#[tokio::test]
async fn corrupt_database_is_moved_aside_not_lost() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("c.db");
    let garbage = b"this is definitely not a sqlite database, just garbage bytes ".repeat(100);
    std::fs::write(&path, &garbage).unwrap();
    let st = Storage::open(&path).await.unwrap();
    let r = st.recovery_report();
    let moved = r.corrupt_db_moved_to.clone().expect("reported");
    assert!(moved.to_string_lossy().contains(".corrupt-"));
    assert_eq!(
        std::fs::read(&moved).unwrap(),
        garbage,
        "original bytes preserved"
    );
    assert!(r.corruption_reason.is_some() && !r.is_clean());
    // fresh DB is fully usable
    st.create_proxy(&proxy("fresh", 9500)).await.unwrap();
    assert_eq!(st.list_proxies().await.unwrap().len(), 1);
}

#[tokio::test]
async fn damaged_real_database_is_recovered() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("c.db");
    {
        let st = Storage::open(&path).await.unwrap();
        for i in 0..200 {
            st.append_activity(&ev(
                LogLevel::Info,
                "x",
                &format!("row {i} {}", "y".repeat(200)),
            ))
            .await
            .unwrap();
        }
        st.close().await;
    }
    let mut bytes = std::fs::read(&path).unwrap();
    assert!(bytes.len() > 8192);
    for b in &mut bytes[4096..8192] {
        *b = 0xAB;
    }
    std::fs::write(&path, bytes).unwrap();
    let st = Storage::open(&path).await.unwrap();
    assert!(st.recovery_report().corrupt_db_moved_to.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writers_do_not_lose_or_deadlock() {
    let (_d, st) = open_tmp().await;
    let mut tasks = vec![];
    for t in 0..8u16 {
        let st = st.clone();
        tasks.push(tokio::spawn(async move {
            for i in 0..20u16 {
                st.create_proxy(&proxy(&format!("p{t}-{i}"), 20_000 + t * 100 + i))
                    .await
                    .unwrap();
                st.append_activity(&ev(LogLevel::Info, "t", "x"))
                    .await
                    .unwrap();
                st.record_traffic(&ProxyId::new(), 0, TrafficDelta::default())
                    .await
                    .unwrap();
            }
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    assert_eq!(st.list_proxies().await.unwrap().len(), 160);
    assert!(st.activity_count().await.unwrap() >= 160);
}

// ------------------------------------------------------------------ profiles

async fn populated() -> (TempDir, Storage) {
    let (d, st) = open_tmp().await;
    let g = group("Privacy");
    st.create_group(&g).await.unwrap();
    let mut a = proxy("a", 9600);
    a.group = Some(g.id.clone());
    a.listen_ip = "0.0.0.0".parse().unwrap();
    a.allow_external = true;
    a.auth = Some(ListenAuth {
        username: "u".into(),
        secret_ref: "keychain/cirq-a".into(),
    });
    a.overrides.geo = Some(GeoPolicy {
        allow: vec![CountryCode::new("DE").unwrap()],
        exclude: vec![],
        strict: true,
    });
    let mut b = proxy("b", 9601);
    b.protocol = Protocol::HttpConnect;
    st.create_proxies(&[a, b]).await.unwrap();
    st.create_geo_profile(&GeoProfile {
        id: ProfileId::new(),
        name: "EU".into(),
        policy: GeoPolicy {
            allow: vec![CountryCode::new("FR").unwrap()],
            exclude: vec![CountryCode::new("RU").unwrap()],
            strict: false,
        },
    })
    .await
    .unwrap();
    st.set_settings(&AppSettings {
        language: "ru".into(),
        ..Default::default()
    })
    .await
    .unwrap();
    (d, st)
}

#[tokio::test]
async fn export_import_roundtrip_json_and_toml() {
    for fmt in [ProfileFormat::Json, ProfileFormat::Toml] {
        let (_d, src) = populated().await;
        let text = src.export_string(fmt).await.unwrap();
        let want = src.export_profile().await.unwrap();
        assert_eq!(want.schema_version, SCHEMA_VERSION);
        let (_d2, dst) = open_tmp().await;
        let rep = dst
            .import_str(&text, fmt, &ImportOptions::default())
            .await
            .unwrap();
        assert!(rep.applied && rep.conflicts.is_empty(), "{fmt:?}: {rep:?}");
        assert_eq!((rep.added, rep.updated), (2 + 1 + 1, 0));
        assert_eq!(
            dst.export_profile().await.unwrap(),
            want,
            "{fmt:?} roundtrip"
        );
    }
}

#[tokio::test]
async fn sec_export_never_contains_secrets() {
    let (_d, st) = populated().await;
    st.append_activity(&ev(LogLevel::Info, "x", "password=hunter2"))
        .await
        .unwrap();
    // A hostile/legacy file smuggling extra secret-bearing fields must not round-trip them.
    let hostile = json!({
        "schema_version": 1,
        "password": "hunter2",
        "proxies": [{
            "id": "p-x", "name": "x", "listen_ip": "127.0.0.1", "listen_port": 9700,
            "protocol": "socks5", "password": "hunter2", "auth_secret": "hunter2"
        }]
    });
    st.import_str(
        &hostile.to_string(),
        ProfileFormat::Json,
        &ImportOptions::default(),
    )
    .await
    .unwrap();
    for fmt in [ProfileFormat::Json, ProfileFormat::Toml] {
        let out = st.export_string(fmt).await.unwrap();
        assert!(!out.contains("hunter2"), "{fmt:?} leaked a secret");
        assert!(
            out.contains("keychain/cirq-a"),
            "secret_ref name is exported"
        );
        assert!(!out.contains("activity") && !out.contains("traffic"));
    }
}

#[tokio::test]
async fn import_is_atomic_on_invalid_entry() {
    let (_d, st) = open_tmp().await;
    st.create_proxy(&proxy("existing", 9800)).await.unwrap();
    let mut p = Profile::empty();
    p.proxies = vec![proxy("ok", 9801), proxy("bad", 80)];
    p.groups = vec![group("g")];
    let err = st
        .import_profile(&p, &ImportOptions::default())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("bad"), "{err}");
    assert_eq!(st.list_proxies().await.unwrap().len(), 1);
    assert!(st.list_groups().await.unwrap().is_empty());
    // same for Replace: existing data survives a failed import
    let o = ImportOptions {
        mode: ImportMode::Replace,
        ..Default::default()
    };
    assert!(st.import_profile(&p, &o).await.is_err());
    assert_eq!(st.list_proxies().await.unwrap().len(), 1);
}

#[tokio::test]
async fn import_reports_conflicts_and_writes_nothing() {
    let (_d, st) = open_tmp().await;
    let existing = proxy("existing", 9900);
    st.create_proxy(&existing).await.unwrap();
    let mut dup = proxy("dup-id", 9901);
    dup.id = existing.id.clone();
    let mut p = Profile::empty();
    p.proxies = vec![
        proxy("ok", 9902),
        proxy("clash", 9900),
        dup,
        {
            let mut x = proxy("orphan", 9903);
            x.group = Some(GroupId::new());
            x
        },
        proxy("self-clash", 9902),
    ];
    let rep = st
        .import_profile(&p, &ImportOptions::default())
        .await
        .unwrap();
    assert!(!rep.applied);
    let kinds: Vec<_> = rep.conflicts.iter().map(|c| c.kind).collect();
    assert!(kinds.contains(&ConflictKind::PortClash));
    assert!(kinds.contains(&ConflictKind::DuplicateId));
    assert!(kinds.contains(&ConflictKind::UnknownGroup));
    assert_eq!(rep.conflicts.len(), 4, "{:?}", rep.conflicts);
    assert_eq!(st.list_proxies().await.unwrap(), vec![existing]);
}

#[tokio::test]
async fn import_merge_overwrite_replace_and_dry_run() {
    let (_d, st) = open_tmp().await;
    let a = proxy("a", 10_000);
    st.create_proxy(&a).await.unwrap();

    let mut a2 = a.clone();
    a2.name = "a-new".into();
    let mut p = Profile::empty();
    p.proxies = vec![a2.clone(), proxy("b", 10_001)];

    let mut o = ImportOptions {
        dry_run: true,
        ..Default::default()
    };
    o.overwrite_existing = true;
    let rep = st.import_profile(&p, &o).await.unwrap();
    assert!(!rep.applied && rep.conflicts.is_empty());
    assert_eq!((rep.added, rep.updated), (1, 1));
    assert_eq!(st.list_proxies().await.unwrap()[0].name, "a");

    o.dry_run = false;
    let rep = st.import_profile(&p, &o).await.unwrap();
    assert!(rep.applied);
    let names: Vec<_> = st
        .list_proxies()
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(names.len(), 2);
    assert!(names.contains(&"a-new".to_string()));

    // Replace wipes everything not in the profile
    let mut only = Profile::empty();
    only.proxies = vec![proxy("solo", 10_002)];
    let rep = st
        .import_profile(
            &only,
            &ImportOptions {
                mode: ImportMode::Replace,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(rep.applied);
    assert_eq!(rep.removed, 2);
    let left = st.list_proxies().await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].name, "solo");
}

#[tokio::test]
async fn import_swapping_ports_between_overwritten_proxies_works() {
    let (_d, st) = open_tmp().await;
    let (a, b) = (proxy("a", 10_100), proxy("b", 10_101));
    st.create_proxies(&[a.clone(), b.clone()]).await.unwrap();
    let (mut a2, mut b2) = (a.clone(), b.clone());
    a2.listen_port = 10_101;
    b2.listen_port = 10_100;
    let mut p = Profile::empty();
    p.proxies = vec![a2, b2];
    let o = ImportOptions {
        overwrite_existing: true,
        ..Default::default()
    };
    assert!(st.import_profile(&p, &o).await.unwrap().applied);
}

#[test]
fn rejects_newer_schema_with_clear_error() {
    let text = json!({"schema_version": SCHEMA_VERSION + 5, "proxies": []}).to_string();
    let err = parse_profile(&text, ProfileFormat::Json)
        .unwrap_err()
        .to_string();
    assert!(err.contains("newer") && err.contains("upgrade"), "{err}");
    assert!(parse_profile("schema_version = 99", ProfileFormat::Toml).is_err());
    assert!(parse_profile("{not json", ProfileFormat::Json).is_err());
    assert!(parse_profile(r#"{"schema_version":"1"}"#, ProfileFormat::Json).is_err());
    assert!(migrate_profile(json!({}), SCHEMA_VERSION + 1).is_err());
}

#[test]
fn migrates_synthetic_v0_fixture_to_v1() {
    let v0 = json!({
        "groups": [{"id": "g1", "title": "Work"}],
        "endpoints": [
            {"id": "p1", "name": "legacy", "port": 9050, "protocol": "socks", "group": "g1"},
            {"id": "p2", "name": "web", "host": "127.0.0.1", "port": 9051, "protocol": "http"}
        ]
    });
    // no schema_version at all => treated as v0
    let profile = parse_profile(&v0.to_string(), ProfileFormat::Json).unwrap();
    assert_eq!(profile.schema_version, 1);
    assert_eq!(profile.groups[0].name, "Work");
    assert_eq!(profile.proxies.len(), 2);
    assert_eq!(profile.proxies[0].listen_port, 9050);
    assert_eq!(profile.proxies[0].protocol, Protocol::Socks5);
    assert_eq!(profile.proxies[0].listen_ip.to_string(), "127.0.0.1");
    assert_eq!(profile.proxies[1].protocol, Protocol::HttpConnect);
    let migrated = migrate_profile(v0, 0).unwrap();
    assert_eq!(migrated["schema_version"], 1);
}

#[test]
fn migration_chain_runs_every_step_in_order() {
    fn s0(mut v: serde_json::Value) -> cirquora_core::Result<serde_json::Value> {
        v["trace"] = json!("a");
        Ok(v)
    }
    fn s1(mut v: serde_json::Value) -> cirquora_core::Result<serde_json::Value> {
        v["trace"] = json!(format!("{}b", v["trace"].as_str().unwrap()));
        Ok(v)
    }
    let steps: &[Step] = &[s0, s1];
    let out = migrate_with(json!({}), 0, steps).unwrap();
    assert_eq!(
        (
            out["trace"].as_str().unwrap(),
            out["schema_version"].as_u64().unwrap()
        ),
        ("ab", 2)
    );
    let out = migrate_with(json!({"trace": "x"}), 1, steps).unwrap();
    assert_eq!(out["trace"], "xb");
    assert!(migrate_with(json!({}), 3, steps).is_err());
}

#[tokio::test]
async fn import_v0_toml_file_end_to_end() {
    let (d, st) = open_tmp().await;
    let base = d.path().join("exports");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(
        base.join("old.toml"),
        "[[endpoints]]\nid = \"p1\"\nname = \"legacy\"\nport = 9050\nprotocol = \"socks\"\n",
    )
    .unwrap();
    let rep = st
        .import_from_file(&base, "old.toml", &ImportOptions::default())
        .await
        .unwrap();
    assert!(rep.applied);
    assert_eq!(st.list_proxies().await.unwrap()[0].listen_port, 9050);
}

// ------------------------------------------------------------------ paths

#[tokio::test]
async fn export_import_files_roundtrip_and_reject_traversal() {
    let (d, st) = populated().await;
    let base = d.path().join("out");
    std::fs::create_dir_all(&base).unwrap();
    let written = st.export_to_file(&base, "sub/profile.json").await.unwrap();
    assert!(written.starts_with(base.canonicalize().unwrap()));
    st.export_to_file(&base, "p.toml").await.unwrap();
    for bad in [
        "../escape.json",
        "a/../../escape.json",
        "/etc/passwd.json",
        "..\\x.json",
        "C:/x.json",
        "",
        "x\0.json",
        "noext",
        "p.exe",
    ] {
        assert!(
            st.export_to_file(&base, bad).await.is_err(),
            "accepted {bad:?}"
        );
        assert!(
            st.import_from_file(&base, bad, &ImportOptions::default())
                .await
                .is_err(),
            "accepted {bad:?}"
        );
    }
    assert!(!d.path().join("escape.json").exists());
    let (_d2, dst) = open_tmp().await;
    let rep = dst
        .import_from_file(&base, "sub/profile.json", &ImportOptions::default())
        .await
        .unwrap();
    assert!(rep.applied);
    assert_eq!(
        dst.export_profile().await.unwrap(),
        st.export_profile().await.unwrap()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_escape_is_rejected() {
    let (d, st) = populated().await;
    let base = d.path().join("out");
    let outside = d.path().join("outside");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, base.join("link")).unwrap();
    assert!(st.export_to_file(&base, "link/x.json").await.is_err());
    assert!(!outside.join("x.json").exists());
    std::fs::write(outside.join("t.json"), "{}").unwrap();
    std::os::unix::fs::symlink(outside.join("t.json"), base.join("t.json")).unwrap();
    assert!(st
        .import_from_file(&base, "t.json", &ImportOptions::default())
        .await
        .is_err());
}

#[test]
fn data_dir_override_and_platform_default() {
    use std::ffi::OsStr;
    use std::path::PathBuf;
    assert_eq!(
        data_dir_from(Some(OsStr::new("/tmp/custom")), Some("/base".into())).unwrap(),
        PathBuf::from("/tmp/custom")
    );
    let d = data_dir_from(Some(OsStr::new("")), Some("/base".into())).unwrap();
    assert!(d.starts_with("/base") && d.to_string_lossy().to_lowercase().ends_with("cirquora"));
    assert!(data_dir_from(None, None).is_err());
    assert!(default_db_path()
        .map(|p| p.ends_with("cirquora.db"))
        .unwrap_or(true));
}

#[tokio::test]
async fn migration_3_adds_unique_exit_to_existing_endpoints() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("v2.db");
    {
        // Fixture: a v2 database whose endpoint JSON predates `unique_exit` / `rotation`.
        let mut c = raw_conn(&path).await;
        MIGRATOR.run_to(2, &mut c).await.unwrap();
        let old = r#"{"id":"legacy-1","name":"old","group":null,"listen_ip":"127.0.0.1","listen_port":9500,"protocol":"socks5","overrides":{},"allow_external":false,"auth":null,"auto_start":true}"#;
        sqlx::query(
            "INSERT INTO proxies(id,name,listen_ip,listen_port,config_json,created_ms,updated_ms) VALUES('legacy-1','old','127.0.0.1',9500,?,0,0)",
        )
        .bind(old)
        .execute(&mut c)
        .await
        .unwrap();
        c.close().await.unwrap();
    }
    let st = Storage::open(&path).await.unwrap();
    assert_eq!(st.schema_version().await.unwrap(), 5);
    let list = st.list_proxies().await.unwrap();
    assert_eq!(list.len(), 1);
    assert!(
        list[0].unique_exit,
        "existing endpoints get unique_exit = true"
    );
    assert_eq!(list[0].rotation, None);
    assert!(list[0].auto_start, "other fields untouched");
    let raw: String = sqlx::query_scalar("SELECT config_json FROM proxies WHERE id='legacy-1'")
        .fetch_one(&st.pool)
        .await
        .unwrap();
    assert!(raw.contains("\"unique_exit\":true"), "{raw}");
    // a rotation policy round-trips
    let mut p = list[0].clone();
    p.unique_exit = false;
    p.rotation = Some(cirquora_core::RotationPolicy {
        interval_secs: Some(45),
        sticky: false,
    });
    st.update_proxy(&p).await.unwrap();
    assert_eq!(st.list_proxies().await.unwrap(), vec![p]);
}

#[tokio::test]
async fn migration_5_makes_auto_recover_explicit_and_defaults_on() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("v4.db");
    {
        // v4 database: one endpoint with a recovery override and one without, plus a group default.
        let mut c = raw_conn(&path).await;
        MIGRATOR.run_to(4, &mut c).await.unwrap();
        let with = r#"{"id":"p-with","name":"w","listen_ip":"127.0.0.1","listen_port":9601,"protocol":"socks5","overrides":{"recovery":{"enabled":true,"max_attempts":2,"base_backoff_ms":500,"max_backoff_ms":4000}},"unique_exit":true}"#;
        let without = r#"{"id":"p-without","name":"n","listen_ip":"127.0.0.1","listen_port":9602,"protocol":"socks5","overrides":{},"unique_exit":true}"#;
        for (id, port, doc) in [("p-with", 9601, with), ("p-without", 9602, without)] {
            sqlx::query("INSERT INTO proxies(id,name,listen_ip,listen_port,config_json,created_ms,updated_ms) VALUES(?,?,'127.0.0.1',?,?,0,0)")
                .bind(id).bind(id).bind(port).bind(doc)
                .execute(&mut c).await.unwrap();
        }
        let g = r#"{"id":"g1","name":"g","defaults":{"recovery":{"enabled":false,"max_attempts":1,"base_backoff_ms":1,"max_backoff_ms":2}}}"#;
        sqlx::query(
            "INSERT INTO groups(id,name,config_json,created_ms,updated_ms) VALUES('g1','g',?,0,0)",
        )
        .bind(g)
        .execute(&mut c)
        .await
        .unwrap();
        c.close().await.unwrap();
    }
    let st = Storage::open(&path).await.unwrap();
    assert_eq!(st.schema_version().await.unwrap(), 5);
    let list = st.list_proxies().await.unwrap();
    let with = list.iter().find(|p| p.id.as_str() == "p-with").unwrap();
    let r = with.overrides.recovery.as_ref().unwrap();
    assert!(
        r.auto_recover,
        "existing recovery override gets auto-recover on"
    );
    assert_eq!(
        (r.max_attempts, r.base_backoff_ms),
        (2, 500),
        "other fields untouched"
    );
    let without = list.iter().find(|p| p.id.as_str() == "p-without").unwrap();
    assert_eq!(without.overrides.recovery, None, "still inherits");
    let raw: String = sqlx::query_scalar("SELECT config_json FROM proxies WHERE id='p-with'")
        .fetch_one(&st.pool)
        .await
        .unwrap();
    assert!(raw.contains("\"auto_recover\":true"), "{raw}");
    let groups = st.list_groups().await.unwrap();
    let gr = groups[0].defaults.recovery.as_ref().unwrap();
    assert!(gr.auto_recover && !gr.enabled);
    // the flag round-trips when switched off
    let mut p = with.clone();
    p.overrides.recovery.as_mut().unwrap().auto_recover = false;
    st.update_proxy(&p).await.unwrap();
    assert_eq!(
        st.list_proxies()
            .await
            .unwrap()
            .iter()
            .find(|x| x.id == p.id)
            .unwrap(),
        &p
    );
}

#[tokio::test]
async fn sec_import_never_applies_security_relevant_settings() {
    use cirquora_core::{AppSettings, EngineKind, RunMode, Theme};
    let (_d, st) = open_tmp().await;
    let mut p = Profile::empty();
    let mut s = AppSettings {
        engine: EngineKind::Mock,
        api_enabled: true,
        api_port: 4242,
        run_mode: RunMode::Background,
        dns_via_tor: false,
        theme: Theme::Dark,
        language: "ru".into(),
        ..AppSettings::default()
    };
    s.limits.max_endpoints = 5;
    p.settings = Some(s);
    p.proxies = vec![{
        let mut x = proxy("ext", 11_000);
        x.auto_start = true;
        x
    }];

    // Dry run reports but writes nothing.
    let dry = st
        .import_profile(
            &p,
            &ImportOptions {
                dry_run: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!dry.applied);
    for f in [
        "engine",
        "api_enabled",
        "api_port",
        "run_mode",
        "limits",
        "dns_via_tor",
    ] {
        assert!(
            dry.ignored_settings.contains(&f.to_string()),
            "{f}: {:?}",
            dry.ignored_settings
        );
    }
    assert!(!dry.warnings.is_empty());

    let rep = st
        .import_profile(&p, &ImportOptions::default())
        .await
        .unwrap();
    assert!(rep.applied);
    let now = st.settings().await.unwrap();
    let def = AppSettings::default();
    assert_eq!(now.engine, def.engine);
    assert_eq!(now.api_enabled, def.api_enabled);
    assert_eq!(now.api_port, def.api_port);
    assert_eq!(now.run_mode, def.run_mode);
    assert_eq!(now.limits, def.limits);
    assert_eq!(now.dns_via_tor, def.dns_via_tor);
    // Cosmetic settings are applied.
    assert_eq!(now.theme, Theme::Dark);
    assert_eq!(now.language, "ru");
}

// ------------------------------------------------------------------ id validation

#[tokio::test]
async fn rejects_invalid_ids_on_create_and_import() {
    let (_d, st) = open_tmp().await;
    let mut p = proxy("p", 9601);
    p.id = ProxyId::from("a#g1");
    assert!(st.create_proxy(&p).await.is_err());
    p.id = ProxyId::from("geoip-update");
    assert!(st.create_proxy(&p).await.is_err());
    let mut g = group("g");
    g.id = GroupId::from("a b");
    assert!(st.create_group(&g).await.is_err());
    let geo = GeoProfile {
        id: ProfileId::from("x/y"),
        name: "geo".into(),
        policy: GeoPolicy::default(),
    };
    assert!(st.create_geo_profile(&geo).await.is_err());
    // a profile document with a bad id fails at parse (serde) time
    let doc = r#"{"schema_version":1,"proxies":[{"id":"a#g1","name":"x","listen_ip":"127.0.0.1","listen_port":9700,"protocol":"socks5"}]}"#;
    assert!(parse_profile(doc, ProfileFormat::Json).is_err());
    assert!(st.list_proxies().await.unwrap().is_empty());
}

#[tokio::test]
async fn preexisting_odd_ids_are_renamed_deterministically_without_data_loss() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("odd.db");
    {
        let mut c = raw_conn(&path).await;
        MIGRATOR.run(&mut c).await.unwrap();
        let gj = r#"{"id":"grp #1","name":"G","defaults":{}}"#;
        sqlx::query("INSERT INTO groups(id,name,config_json,created_ms,updated_ms) VALUES('grp #1','G',?,0,0)")
            .bind(gj).execute(&mut c).await.unwrap();
        for (id, port) in [("a", 9801), ("a#g1", 9802)] {
            let pj = format!(
                r#"{{"id":"{id}","name":"{id}","group":"grp #1","listen_ip":"127.0.0.1","listen_port":{port},"protocol":"socks5"}}"#
            );
            sqlx::query("INSERT INTO proxies(id,name,group_id,listen_ip,listen_port,config_json,created_ms,updated_ms) VALUES(?,?, 'grp #1','127.0.0.1',?,?,0,0)")
                .bind(id).bind(id).bind(port).bind(pj).execute(&mut c).await.unwrap();
        }
        sqlx::query("INSERT INTO traffic_stats(proxy_id,bucket_hour,bytes_up,bytes_down,connections) VALUES('a#g1',1,5,6,1)")
            .execute(&mut c).await.ok();
        c.close().await.unwrap();
    }
    let st = Storage::open(&path).await.unwrap();
    let rep = st.recovery_report();
    assert!(!rep.is_clean());
    assert_eq!(rep.sanitized_ids.len(), 2, "{:?}", rep.sanitized_ids);
    assert!(rep.ids_backup_path.as_ref().unwrap().exists());
    let ps = st.list_proxies().await.unwrap();
    assert_eq!(ps.len(), 2);
    assert!(ps.iter().all(|p| p.id.is_valid()));
    assert!(
        ps.iter().any(|p| p.id.as_str() == "a"),
        "valid ids untouched"
    );
    let gs = st.list_groups().await.unwrap();
    assert!(gs[0].id.is_valid());
    assert!(ps.iter().all(|p| p.group.as_ref() == Some(&gs[0].id)));
    let g = ps.iter().find(|p| p.id.as_str() != "a").unwrap();
    assert_eq!(g.id.as_str(), crate::ids_fix::sanitized("a#g1"));
    st.close().await;
    // second open: nothing left to fix, same ids
    let st2 = Storage::open(&path).await.unwrap();
    assert!(st2.recovery_report().sanitized_ids.is_empty());
    assert_eq!(st2.list_proxies().await.unwrap(), ps);
}
