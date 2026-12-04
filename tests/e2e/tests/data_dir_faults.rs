#![cfg(unix)]
//! The real daemon process against an unusable data directory: it must refuse to start with a
//! readable message (no panic, no litter) and work again once the directory is fixed.

mod common;
use common::*;
use std::os::unix::fs::PermissionsExt;

fn root_ignores_permissions() -> bool {
    let d = tempfile::tempdir().unwrap();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    let ok = std::fs::write(d.path().join("x"), b"x").is_ok();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    ok
}

#[tokio::test(flavor = "multi_thread")]
async fn uncreatable_data_dir_makes_the_daemon_exit_cleanly_and_recover_when_fixed() {
    if root_ignores_permissions() {
        eprintln!("skipped: root ignores directory permissions");
        return;
    }
    let mut d = Daemon::new();
    // The daemon tightens the permissions of a data directory it can open, so the unusable case
    // is a data directory that cannot be created: its parent is read-only.
    let parent = d.dir.path().join("ro");
    std::fs::create_dir_all(&parent).unwrap();
    d.data = parent.join("data");
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o555)).unwrap();
    d.spawn();
    let st = d.wait_exit(20);
    let logs = d.logs();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!st.success(), "must refuse to start: {logs}");
    assert!(
        !logs.contains("panicked"),
        "a clean error, not a panic:\n{logs}"
    );
    assert!(!d.data.exists(), "nothing created");
    // Fixed directory: the same daemon starts normally.
    let c = d.start().await;
    assert!(c.ping().await.is_ok());
    d.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn readonly_database_file_is_not_mistaken_for_corruption() {
    if root_ignores_permissions() {
        eprintln!("skipped: root ignores file permissions");
        return;
    }
    let mut d = Daemon::new();
    let c = d.start().await;
    assert_eq!(d.import(vec![proxy("keep", free_port(), false)]).code, 0);
    drop(c);
    assert!(d.terminate().success());
    std::fs::set_permissions(d.db(), std::fs::Permissions::from_mode(0o444)).unwrap();
    std::fs::set_permissions(&d.data, std::fs::Permissions::from_mode(0o555)).unwrap();
    d.spawn();
    // Either it refuses to start or it runs read-only: both are acceptable, a silent reset is not.
    std::thread::sleep(std::time::Duration::from_secs(2));
    let alive = d.is_alive();
    if alive {
        d.terminate();
    } else {
        d.wait_exit(5);
    }
    // The failed attempt leaves -wal/-shm sidecars that inherited the read-only mode; the
    // the user's fix is "make the data directory writable again" for everything inside.
    std::fs::set_permissions(&d.data, std::fs::Permissions::from_mode(0o755)).unwrap();
    for f in std::fs::read_dir(&d.data).unwrap().filter_map(|e| e.ok()) {
        if f.path().is_file() {
            std::fs::set_permissions(f.path(), std::fs::Permissions::from_mode(0o644)).unwrap();
        }
    }
    let moved = std::fs::read_dir(&d.data)
        .unwrap()
        .filter_map(|e| e.ok())
        .any(|e| e.file_name().to_string_lossy().contains("corrupt"));
    assert!(!moved, "permissions are not corruption:\n{}", d.logs());
    let c = d.start().await;
    assert_eq!(list(&c).await.len(), 1, "configuration intact");
    d.terminate();
}
