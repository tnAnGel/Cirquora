//! Per-command ACL drift guard: the command list in `build.rs` (which creates the
//! `allow-<command>` permissions), the `generate_handler!` list in `src/lib.rs` and the
//! capability file must name exactly the same commands.

use std::collections::BTreeSet;

fn between<'a>(s: &'a str, start: &str, end: &str) -> &'a str {
    let a = s.find(start).expect("start marker") + start.len();
    let b = a + s[a..].find(end).expect("end marker");
    &s[a..b]
}

#[test]
fn build_rs_lib_rs_and_capability_agree() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let build = std::fs::read_to_string(root.join("build.rs")).unwrap();
    let lib = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
    let cap = std::fs::read_to_string(root.join("capabilities/main.json")).unwrap();

    let from_build: BTreeSet<String> = between(&build, "const COMMANDS: &[&str] = &[", "];")
        .split(',')
        .map(|x| x.trim().trim_matches('"').to_string())
        .filter(|x| !x.is_empty())
        .collect();
    let from_lib: BTreeSet<String> = between(&lib, "generate_handler![", "]")
        .split(',')
        .map(|x| x.trim().trim_start_matches("commands::").to_string())
        .filter(|x| !x.is_empty())
        .collect();
    let v: serde_json::Value = serde_json::from_str(&cap).unwrap();
    let from_cap: BTreeSet<String> = v["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p.as_str())
        .filter_map(|p| p.strip_prefix("allow-"))
        .map(|p| p.replace('-', "_"))
        .collect();

    assert_eq!(from_build, from_lib, "build.rs vs generate_handler!");
    assert_eq!(from_build, from_cap, "build.rs vs capabilities/main.json");
    // Only core event/window permissions besides the app commands: nothing powerful.
    for p in v["permissions"].as_array().unwrap() {
        let p = p.as_str().unwrap();
        assert!(
            p.starts_with("allow-")
                || p.starts_with("core:event:")
                || p.starts_with("core:window:"),
            "unexpected permission {p}"
        );
    }
}
