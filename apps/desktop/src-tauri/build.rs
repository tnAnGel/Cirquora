//! Declares every app command so each one gets its own `allow-<command>` permission
//! (per-command ACL, audit L4). A command that is not listed in a capability
//! (`capabilities/main.json`) cannot be invoked by the webview. Keep this list, the
//! `generate_handler!` list in `src/lib.rs` and the capability in sync; `tests/acl_sync.rs`
//! fails the build of the test suite when they drift.

// The `system_*` commands are whole-system mode (docs/system-mode-desktop.md).
const COMMANDS: &[&str] = &[
    "engine_status",
    "engine_start",
    "engine_stop",
    "engine_refresh_circuits",
    "overview",
    "list_proxies",
    "create_proxy",
    "update_proxy",
    "delete_proxies",
    "start_proxies",
    "stop_proxies",
    "restart_proxies",
    "rotate_ip",
    "rotate_ip_all",
    "suggest_port",
    "set_proxy_secret",
    "list_groups",
    "upsert_group",
    "delete_group",
    "list_countries",
    "list_geo_profiles",
    "upsert_geo_profile",
    "delete_geo_profile",
    "geoip_status",
    "geoip_check_now",
    "get_settings",
    "set_settings",
    "activity_query",
    "export_diagnostics",
    "export_profile",
    "import_profile",
    "stats_report",
    "stats_overview",
    "stats_exit_ips",
    "stats_export",
    "stats_reset",
    "shell_info",
    "stop_background_service",
    "get_shell_prefs",
    "set_shell_prefs",
    "open_external",
    "check_for_update",
    "install_update",
    "get_update_prefs",
    "set_update_prefs",
    "system_status",
    "system_connect",
    "system_disconnect",
    "system_restore",
    "system_set_protection",
    "system_refresh_lanes",
    "system_settings_get",
    "system_settings_set",
    "system_helper_status",
    "system_install_helper",
    "system_uninstall_helper",
];

/// Bakes the SHA-256 of every bundled helper-installer file (and of the helper binaries staged in
/// `helper-bin/`, if any) into the executable: at run time the shell refuses to elevate anything whose
/// hash differs (docs/system-mode-desktop.md). The trust anchor is the (signed) executable itself.
fn bake_helper_manifest() {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let root = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo = root.join("../../..");
    println!("cargo:rerun-if-changed=helper-files.json");
    println!("cargo:rerun-if-changed=helper-bin");
    let hex = |p: &std::path::Path| -> String {
        let bytes = std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let mut s = String::new();
        for b in Sha256::digest(bytes) {
            write!(s, "{b:02x}").unwrap();
        }
        s
    };
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let key = match os.as_str() {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    };
    let doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("helper-files.json")).unwrap())
            .expect("helper-files.json");
    let mut out = String::from("pub const BAKED_FILES: &[(&str, &str)] = &[\n");
    for f in doc[key].as_array().expect("os list") {
        let rel = f.as_str().unwrap();
        let p = repo.join(rel);
        println!("cargo:rerun-if-changed={}", p.display());
        writeln!(out, "    ({rel:?}, {:?}),", hex(&p)).unwrap();
    }
    out.push_str("];\npub const BAKED_BINS: &[(&str, &str)] = &[\n");
    let exe = if key == "windows" { ".exe" } else { "" };
    for name in [
        "cirquora-netd",
        "cirquora-restore",
        "cirquora-gateway",
        "cirquora-daemon",
        "cirquora-svc-check",
    ] {
        let file = format!("{name}{exe}");
        let p = root.join("helper-bin").join(&file);
        if p.is_file() {
            writeln!(out, "    ({:?}, {:?}),", format!("bin/{file}"), hex(&p)).unwrap();
        }
    }
    out.push_str("];\n");
    let dest =
        std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("helper_manifest.rs");
    std::fs::write(dest, out).unwrap();
}

fn main() {
    bake_helper_manifest();
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
