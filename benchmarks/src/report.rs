//! Orchestrator: spawns workers, aggregates repeats (median / min / max), writes JSON + Markdown.

use crate::metrics::cpu_model;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn worker(args: &[String]) -> Option<Value> {
    let exe = std::env::current_exe().unwrap();
    let out = Command::new(exe)
        .arg("worker")
        .args(args)
        .stderr(Stdio::inherit())
        .output()
        .ok()?;
    if !out.status.success() {
        eprintln!("worker failed: {:?}", out.status);
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(s.lines().last()?).ok()
}

fn get(v: &Value, path: &str) -> f64 {
    let mut cur = v;
    for k in path.split('.') {
        cur = &cur[k];
    }
    cur.as_f64().unwrap_or(f64::NAN)
}

/// (median, min, max)
fn stat(runs: &[Value], path: &str) -> (f64, f64, f64) {
    let mut x: Vec<f64> = runs
        .iter()
        .map(|r| get(r, path))
        .filter(|f| f.is_finite())
        .collect();
    if x.is_empty() {
        return (f64::NAN, f64::NAN, f64::NAN);
    }
    x.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = if x.len() % 2 == 1 {
        x[x.len() / 2]
    } else {
        (x[x.len() / 2 - 1] + x[x.len() / 2]) / 2.0
    };
    (med, x[0], x[x.len() - 1])
}

fn cell(runs: &[Value], path: &str, scale: f64, dec: usize) -> String {
    let (m, lo, hi) = stat(runs, path);
    format!(
        "{:.d$} ({:.d$}-{:.d$})",
        m / scale,
        lo / scale,
        hi / scale,
        d = dec
    )
}

/// Loopback runs consume ephemeral ports; wait for the OS TIME_WAIT pool to drain so one run
/// cannot starve the next (this would measure the OS port pool, not Cirquora).
fn wait_time_wait() {
    for _ in 0..90 {
        let n = Command::new("netstat")
            .args(["-an", "-p", "tcp"])
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .matches("TIME_WAIT")
                    .count()
            })
            .unwrap_or(0);
        if n < 1500 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

fn sh(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

pub fn orchestrate(
    counts: Vec<usize>,
    repeats: usize,
    idle_secs: u64,
    load_secs: u64,
    out: PathBuf,
    with_limits: bool,
) {
    std::fs::create_dir_all(&out).unwrap();
    let date = sh("date", &["-u", "+%Y-%m-%d"]);
    let commit = sh("git", &["rev-parse", "--short", "HEAD"]);
    let dirty = !sh(
        "git",
        &["status", "--porcelain", "--", "crates", "benchmarks"],
    )
    .is_empty();
    let env = json!({
        "date_utc": date,
        "commit": commit,
        "tree_dirty": dirty,
        "os": format!("{} {}", sh("uname", &["-s"]), sh("sw_vers", &["-productVersion"])),
        "kernel": sh("uname", &["-r"]),
        "cpu": cpu_model(),
        "cores": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        "ram_gib": sh("sysctl", &["-n", "hw.memsize"]).parse::<f64>().map(|b| b / 1073741824.0).ok(),
        "rustc": sh("rustc", &["--version"]),
        "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "backend": "MockEngine (in-process, no Tor)",
        "fd_soft_limit": sh("sh", &["-c", "ulimit -n"]),
        "repeats": repeats, "idle_secs": idle_secs, "load_secs": load_secs,
    });
    eprintln!("environment: {env}");

    let mut scale_results = vec![];
    for &n in &counts {
        let mut runs = vec![];
        for r in 0..repeats {
            eprintln!("[scale] N={n} repeat {}/{repeats}", r + 1);
            wait_time_wait();
            let args = vec![
                "--scenario".into(),
                "scale".into(),
                "--n".into(),
                n.to_string(),
                "--idle-secs".into(),
                idle_secs.to_string(),
                "--load-secs".into(),
                load_secs.to_string(),
            ];
            if let Some(v) = worker(&args) {
                runs.push(v);
            }
        }
        scale_results.push(json!({"n": n, "runs": runs}));
    }
    let limits = if with_limits {
        eprintln!("[limits]");
        wait_time_wait();
        worker(&["--scenario".into(), "limits".into()])
    } else {
        None
    };

    let doc = json!({"environment": env, "scale": scale_results, "limits": limits});
    let stem = format!("bench-{date}-{commit}");
    std::fs::write(
        out.join(format!("{stem}.json")),
        serde_json::to_string_pretty(&doc).unwrap(),
    )
    .unwrap();
    let md = markdown(&env, &scale_results, limits.as_ref());
    std::fs::write(out.join(format!("{stem}.md")), &md).unwrap();
    println!("{md}");
    eprintln!("wrote {}/{stem}.{{json,md}}", out.display());
}

fn markdown(env: &Value, scale: &[Value], limits: Option<&Value>) -> String {
    let mut s = String::new();
    s += "# Cirquora mock-backend benchmark\n\n";
    s += &format!(
        "{} | commit {}{} | {} | {} ({} cores) | {} | build: {} | backend: {}\n\n",
        env["date_utc"].as_str().unwrap_or(""),
        env["commit"].as_str().unwrap_or(""),
        if env["tree_dirty"].as_bool() == Some(true) {
            " (+uncommitted changes)"
        } else {
            ""
        },
        env["os"].as_str().unwrap_or(""),
        env["cpu"].as_str().unwrap_or(""),
        env["cores"],
        env["rustc"].as_str().unwrap_or(""),
        env["profile"].as_str().unwrap_or(""),
        env["backend"].as_str().unwrap_or("")
    );
    s += &format!(
        "Cells are median (min-max) over {} runs; each run is a fresh process.\n\n",
        env["repeats"]
    );
    s += "## Scale\n\n| N | Create ms | Start-all ms | Peak RSS MiB (start) | Idle RSS MiB | Idle FDs | Idle threads | Idle tasks | Idle CPU % | Shutdown ms |\n|---|---|---|---|---|---|---|---|---|---|\n";
    for e in scale {
        let r = e["runs"].as_array().cloned().unwrap_or_default();
        s += &format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            e["n"],
            cell(&r, "create_ms", 1.0, 0),
            cell(&r, "start.all_ms", 1.0, 0),
            cell(&r, "start.peak_rss_kib", 1024.0, 1),
            cell(&r, "idle.rss_kib", 1024.0, 1),
            cell(&r, "idle.fds", 1.0, 0),
            cell(&r, "idle.threads", 1.0, 0),
            cell(&r, "idle.tasks", 1.0, 0),
            cell(&r, "idle.cpu_pct_of_one_core", 1.0, 2),
            cell(&r, "shutdown.ms", 1.0, 0),
        );
    }
    s += "\n## Traffic (64 echo streams of 16 KiB exchanges / 32-way connection open loop)\n\n| N | Echo MiB/s | Exchange RTT p50 / p95 / p99 ms | Steady CPU % | Opens/s | Connect p50 / p95 / p99 ms | Errors |\n|---|---|---|---|---|---|---|\n";
    for e in scale {
        let r = e["runs"].as_array().cloned().unwrap_or_default();
        s += &format!(
            "| {} | {} | {} / {} / {} | {} | {} | {} / {} / {} | {} |\n",
            e["n"],
            cell(&r, "steady.mib_per_s", 1.0, 0),
            cell(&r, "steady.rtt_p50_ms", 1.0, 2),
            cell(&r, "steady.rtt_p95_ms", 1.0, 2),
            cell(&r, "steady.rtt_p99_ms", 1.0, 2),
            cell(&r, "steady.cpu_pct_of_one_core", 1.0, 0),
            cell(&r, "open_rate.conns_per_s", 1.0, 0),
            cell(&r, "open_rate.connect_p50_ms", 1.0, 2),
            cell(&r, "open_rate.connect_p95_ms", 1.0, 2),
            cell(&r, "open_rate.connect_p99_ms", 1.0, 2),
            cell(&r, "open_rate.errors", 1.0, 0),
        );
    }
    s += "\n## UI event rate under churn, shutdown and leaks\n\n| N | Batches/s mean | Max batches in any 1 s | Min gap ms | Lagged | Live streams at shutdown | FD leak | Task leak | Ports released |\n|---|---|---|---|---|---|---|---|---|\n";
    for e in scale {
        let r = e["runs"].as_array().cloned().unwrap_or_default();
        let rel = r
            .iter()
            .all(|x| x["shutdown"]["ports_released"].as_bool() == Some(true));
        s += &format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            e["n"],
            cell(&r, "ui.batches_per_s_mean", 1.0, 2),
            cell(&r, "ui.max_batches_in_any_1s", 1.0, 0),
            cell(&r, "ui.min_gap_ms", 1.0, 0),
            cell(&r, "ui.lagged_events", 1.0, 0),
            cell(&r, "shutdown.live_streams", 1.0, 0),
            cell(&r, "shutdown.fd_leak_vs_baseline", 1.0, 0),
            cell(&r, "shutdown.task_leak_vs_baseline", 1.0, 0),
            rel,
        );
    }
    if let Some(l) = limits {
        s += &format!("\n## Resource limits (max_endpoints {}, per-endpoint {}, global {})\n\n```json\n{}\n```\n",
            l["limits"]["max_endpoints"], l["limits"]["per_endpoint"], l["limits"]["total"],
            serde_json::to_string_pretty(l).unwrap());
    }
    s
}
