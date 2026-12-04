//! Packaging drift guard for the privileged-helper installer: `helper-files.json` (whose hashes
//! `build.rs` bakes into the executable) and the per-OS `tauri.<os>.conf.json` `bundle.resources`
//! must list exactly the same files, every file must exist in the repository, and the optional
//! binaries overlay must land in `system/bin/` (where `helper.rs` expects them).

use std::collections::BTreeMap;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn json(rel: &str) -> serde_json::Value {
    let p = root().join(rel);
    serde_json::from_str(
        &std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
    )
    .unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn resources_in_the_platform_configs_match_the_baked_manifest() {
    let files = json("helper-files.json");
    for os in ["linux", "macos", "windows"] {
        let want: BTreeMap<String, String> = files[os]
            .as_array()
            .unwrap_or_else(|| panic!("{os} list"))
            .iter()
            .map(|f| {
                let f = f.as_str().unwrap();
                (format!("../../../{f}"), format!("system/{f}"))
            })
            .collect();
        let conf = json(&format!("tauri.{os}.conf.json"));
        let got: BTreeMap<String, String> = conf["bundle"]["resources"]
            .as_object()
            .unwrap_or_else(|| panic!("tauri.{os}.conf.json has no bundle.resources"))
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
            .collect();
        assert_eq!(
            got, want,
            "{os}: bundle.resources differs from helper-files.json"
        );
        for src in want.keys() {
            assert!(root().join(src).is_file(), "{os}: {src} does not exist");
        }
    }
}

#[test]
fn the_base_config_bundles_no_installer_files() {
    // Only the platform files add them, so a platform never ships another platform's scripts.
    let base = json("tauri.conf.json");
    assert!(base["bundle"].get("resources").is_none());
}

#[test]
fn binaries_overlay_lands_in_system_bin() {
    for (file, exe) in [
        ("tauri.helper-bin.conf.json", ""),
        ("tauri.helper-bin.windows.conf.json", ".exe"),
    ] {
        let c = json(file);
        let r = c["bundle"]["resources"].as_object().unwrap();
        for name in [
            "cirquora-netd",
            "cirquora-restore",
            "cirquora-gateway",
            "cirquora-daemon",
            "cirquora-svc-check",
        ] {
            let dst = r[&format!("helper-bin/{name}{exe}")].as_str().unwrap();
            assert_eq!(dst, format!("system/bin/{name}{exe}"));
        }
        assert!(
            r.keys().all(|k| k.starts_with("helper-bin/")),
            "{file}: only the staging directory"
        );
    }
}

#[test]
fn every_bundled_file_is_a_plain_repository_path() {
    let files = json("helper-files.json");
    for os in ["linux", "macos", "windows"] {
        for f in files[os].as_array().unwrap() {
            let f = f.as_str().unwrap();
            assert!(
                !f.starts_with('/') && !f.contains("..") && !f.contains('\\'),
                "{f}"
            );
            assert!(
                f.starts_with("scripts/system/") || f.starts_with("deploy/netd/"),
                "{f}"
            );
        }
    }
}
