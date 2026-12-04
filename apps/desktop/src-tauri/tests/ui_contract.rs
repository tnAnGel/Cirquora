//! UI <-> shell contract: every command the UI invokes (`ui/src/api/client.ts`) must be
//! registered in `invoke_handler` with the same argument names, every registered command must
//! be callable from the UI, and the dev backend must implement everything the UI calls.
//! Source-level check (no window needed): it parses the three files with simple scanners.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// `call<T>('name', { a, b: x })` on one line -> name -> set of object keys (union over all
/// object literals on the line). A spread (`...q`) is recorded as the key `...`.
fn ui_calls(src: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut out = BTreeMap::new();
    for line in src.lines() {
        // `call<..>('name', ..)` (client.ts, updater.ts) and `statsCall<..>('name', ..)` (stats.ts).
        let Some(i) = line.find("call<").or_else(|| line.find("Call<")) else {
            continue;
        };
        let rest = &line[i..];
        let Some(q) = rest.find("('") else { continue };
        let after = &rest[q + 2..];
        let Some(end) = after.find('\'') else {
            continue;
        };
        let name = after[..end].to_owned();
        let mut keys = BTreeSet::new();
        let mut s = &after[end..];
        while let Some(o) = s.find('{') {
            let Some(c) = s[o..].find('}') else { break };
            for part in s[o + 1..o + c].split(',') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                if part.starts_with("...") {
                    keys.insert("...".to_owned());
                } else {
                    keys.insert(part.split(':').next().unwrap().trim().to_owned());
                }
            }
            s = &s[o + c + 1..];
        }
        out.insert(name, keys);
    }
    out
}

/// Commands called by `ui/src/api/stats.ts`. `stats_apply_settings` is the DEV-only demo generator's hook
/// (guarded by `!isTauri() && import.meta.env.DEV`): it never reaches the shell, so it is not a command.
fn stats_ui_calls() -> BTreeMap<String, BTreeSet<String>> {
    let mut m = ui_calls(&read("../ui/src/api/stats.ts"));
    m.remove("stats_apply_settings");
    m
}

fn split_top_level(params: &str) -> Vec<String> {
    let (mut depth, mut cur, mut v) = (0i32, String::new(), vec![]);
    for ch in params.chars() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                v.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(ch);
    }
    if !cur.trim().is_empty() {
        v.push(cur);
    }
    v
}

/// Tauri commands in `commands.rs`: name -> (arg name -> is_required).
fn rust_commands(src: &str) -> BTreeMap<String, BTreeMap<String, bool>> {
    let mut out = BTreeMap::new();
    let mut rest = src;
    while let Some(i) = rest.find("#[tauri::command") {
        rest = &rest[i..];
        let f = rest.find("fn ").expect("fn after attribute");
        let after = &rest[f + 3..];
        let name_end = after.find('(').unwrap();
        let name = after[..name_end].trim().to_owned();
        let mut depth = 0i32;
        let mut end = name_end;
        for (k, ch) in after[name_end..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = name_end + k;
                        break;
                    }
                }
                _ => {}
            }
        }
        let mut args = BTreeMap::new();
        for p in split_top_level(&after[name_end + 1..end]) {
            let (n, ty) = p.split_once(':').expect("param with type");
            let (n, ty) = (n.trim(), ty.trim());
            if ty.starts_with("State<") || ty.starts_with("AppHandle") || ty.starts_with("Window") {
                continue;
            }
            args.insert(n.to_owned(), !ty.starts_with("Option<"));
        }
        out.insert(name, args);
        rest = &after[end..];
    }
    out
}

fn registered(lib: &str) -> BTreeSet<String> {
    let marker = "generate_handler![";
    let start = lib.find(marker).expect("generate_handler!") + marker.len();
    let body = &lib[start..];
    let body = &body[..body.find(']').unwrap()];
    body.split(',')
        .filter_map(|x| x.trim().strip_prefix("commands::"))
        .map(|x| x.trim().to_owned())
        .collect()
}

#[test]
fn ui_commands_match_the_invoke_handler() {
    let mut ui = ui_calls(&read("../ui/src/api/client.ts"));
    // Feature modules next to client.ts that call commands directly (updater).
    ui.extend(ui_calls(&read("../ui/src/api/updater.ts")));
    // The statistics client: every `stats_*` command it invokes must exist (no allow-list).
    let stats_ui = stats_ui_calls();
    assert!(
        stats_ui.len() >= 5,
        "parser found only {} stats calls",
        stats_ui.len()
    );
    ui.extend(stats_ui);
    let cmds = rust_commands(&read("src/commands.rs"));
    let reg = registered(&read("src/lib.rs"));
    assert!(ui.len() > 25, "parser found only {} UI calls", ui.len());

    let defined: BTreeSet<_> = cmds.keys().cloned().collect();
    assert_eq!(defined, reg, "commands.rs vs generate_handler! differ");

    for (name, keys) in &ui {
        let args = cmds
            .get(name)
            .unwrap_or_else(|| panic!("UI calls `{name}` but the shell has no such command"));
        for k in keys.iter().filter(|k| *k != "...") {
            assert!(
                args.contains_key(k),
                "`{name}`: UI sends `{k}`, the shell expects {:?}",
                args.keys().collect::<Vec<_>>()
            );
        }
        if !keys.contains("...") {
            for (a, required) in args {
                assert!(
                    !required || keys.contains(a),
                    "`{name}`: the shell requires `{a}` but the UI never sends it"
                );
            }
        }
    }
    let uncalled: Vec<_> = reg.iter().filter(|c| !ui.contains_key(*c)).collect();
    assert!(
        uncalled.is_empty(),
        "registered but unused by the UI: {uncalled:?}"
    );
}

#[test]
fn spread_args_cover_the_shell_command() {
    // `activity_query` is called with `{ ...q }` (ActivityQuery); its fields must be the shell's.
    let cmds = rust_commands(&read("src/commands.rs"));
    let types = read("../ui/src/api/types.ts");
    let start = types.find("export interface ActivityQuery").unwrap();
    let body = &types[start..];
    let body = &body[..body.find('}').unwrap()];
    let fields: BTreeSet<String> = body
        .lines()
        .skip(1)
        .filter_map(|l| l.split(':').next())
        .map(|f| f.trim().trim_end_matches('?').to_owned())
        .filter(|f| !f.is_empty())
        .collect();
    let args: BTreeSet<String> = cmds["activity_query"].keys().cloned().collect();
    assert_eq!(fields, args);
}

#[test]
fn dev_backend_implements_every_ui_command() {
    let ui = ui_calls(&read("../ui/src/api/client.ts"));
    let dev = read("../ui/src/api/dev/devBackend.ts");
    for name in ui.keys() {
        assert!(
            dev.contains(&format!("case '{name}'")),
            "dev backend lacks `{name}`"
        );
    }
}

/// The statistics client's argument objects (`StatsReportArgs`, `StatsExitIpsArgs`) are spread into the
/// calls; their fields (plus `tz_offset_minutes`, added by `statsApi.report`) must be exactly what the
/// shell commands take, and the DEV demo backend must implement every stats command too.
#[test]
fn stats_args_match_the_shell_commands() {
    let cmds = rust_commands(&read("src/commands.rs"));
    let ts = read("../ui/src/api/stats.ts");
    let fields = |iface: &str| -> BTreeSet<String> {
        let start = ts
            .find(&format!("export interface {iface}"))
            .unwrap_or_else(|| panic!("{iface} not found"));
        let body = &ts[start..];
        let body = &body[..body.find('}').unwrap()];
        body.lines()
            .skip(1)
            .filter_map(|l| l.split(':').next())
            .map(|f| f.trim().trim_end_matches('?').to_owned())
            .filter(|f| !f.is_empty())
            .collect()
    };
    let mut report = fields("StatsReportArgs");
    report.insert("tz_offset_minutes".into());
    let args: BTreeSet<String> = cmds["stats_report"].keys().cloned().collect();
    assert_eq!(report, args, "stats_report");
    let args: BTreeSet<String> = cmds["stats_exit_ips"].keys().cloned().collect();
    assert_eq!(fields("StatsExitIpsArgs"), args, "stats_exit_ips");

    let dev = read("../ui/src/api/dev/statsBackend.ts");
    for name in stats_ui_calls().keys() {
        assert!(
            dev.contains(&format!("case '{name}'")),
            "stats dev backend lacks `{name}`"
        );
    }
}
