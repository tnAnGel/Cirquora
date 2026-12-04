//! `cirquora-restore`: daemonless emergency restore of the network.
//!
//! Usage: cirquora-restore [--dry-run] [--yes] [--platform linux|macos|windows (dry-run only)] [--state-dir DIR]
//! Removes every Cirquora firewall rule, route, TUN device and DNS override. Idempotent. Needs root/Administrator.
//!
//! WHO MAY RUN IT: root (or an unprivileged user through the polkit action / sudo rule the installer sets up:
//! "get my network back" is the one thing that must stay possible without the helper). It is hardened for that:
//! `--state-dir` is accepted only when it IS the installed state directory (never when started through
//! pkexec/sudo), the directory must be a root-owned plain directory not writable by others (else restore runs
//! stateless and reads no markers), and only interfaces recorded by Cirquora are deleted.

use cirquora_netd::backend::Platform;
use cirquora_netd::restore::{render_report, run_restore, RestoreOptions};
use std::io::{BufRead, Write};

fn usage() -> ! {
    eprintln!("usage: cirquora-restore [--dry-run] [--yes] [--platform linux|macos|windows] [--state-dir DIR]");
    std::process::exit(2)
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut dry_run = false;
    let mut yes = false;
    let mut platform = None;
    let mut state_dir = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dry-run" => dry_run = true,
            "--yes" | "-y" => yes = true,
            "--platform" => {
                platform = args
                    .next()
                    .and_then(|p| Platform::parse(&p))
                    .or_else(|| usage())
            }
            "--state-dir" => state_dir = args.next().or_else(|| usage()),
            "-h" | "--help" => usage(),
            _ => usage(),
        }
    }
    if platform.is_some() && !dry_run {
        eprintln!("--platform is only allowed together with --dry-run");
        std::process::exit(2);
    }
    if !dry_run && !yes {
        eprintln!("This removes ALL Cirquora network protection (kill switch rules, routes, TUN, DNS overrides).");
        eprintln!("Your real IP address will be exposed to every application afterwards.");
        eprint!("Type 'yes' to continue: ");
        let _ = std::io::stderr().flush();
        let mut l = String::new();
        let _ = std::io::stdin().lock().read_line(&mut l);
        if l.trim() != "yes" {
            eprintln!("aborted");
            std::process::exit(1);
        }
    }
    let opts = RestoreOptions {
        dry_run,
        state_dir,
        platform,
    };
    match run_restore(&opts).await {
        Ok(r) => {
            print!("{}", render_report(&r));
            if !r.errors.is_empty() {
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!("restore failed: {e}");
            if matches!(e, cirquora_netd::NetdError::Permission(_)) {
                eprintln!("hint: run as root / Administrator");
            }
            std::process::exit(1);
        }
    }
}
