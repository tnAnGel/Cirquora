//! Cirquora benchmark harness.
//!
//! Runs the real `Manager` (storage, supervisors, metrics, proxy listeners) on top of the
//! in-process `MockEngine`, and drives it with real loopback SOCKS5 clients against a local echo
//! server. Every (N, repeat) runs in a fresh child process so RSS / FD numbers are not polluted
//! by earlier runs. Numbers measure Cirquora's own overhead ONLY; they say nothing about Tor.
//!
//! Usage: `cirquora-bench run [--counts 10,50,...] [--repeats 5]`  (see `--help`).

mod limits;
mod metrics;
mod micro;
mod report;
mod scale;
mod socks;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "cirquora-bench",
    about = "Cirquora mock-backend benchmark harness"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Orchestrate all scenarios (spawns one worker process per run) and write JSON + Markdown.
    Run {
        #[arg(long, value_delimiter = ',', default_value = "10,50,100,250,500,1000")]
        counts: Vec<usize>,
        #[arg(long, default_value_t = 5)]
        repeats: usize,
        /// Idle observation window per run (the methodology target is 10 min; see docs).
        #[arg(long, default_value_t = 10)]
        idle_secs: u64,
        /// Duration of each load phase (throughput, open-rate, churn).
        #[arg(long, default_value_t = 3)]
        load_secs: u64,
        #[arg(long, default_value = "benchmarks/results")]
        out: PathBuf,
        /// Skip the resource-limit scenario.
        #[arg(long)]
        no_limits: bool,
    },
    /// Internal: run one scenario in this process and print one JSON document.
    Worker {
        #[arg(long)]
        scenario: String,
        #[arg(long, default_value_t = 10)]
        n: usize,
        #[arg(long, default_value_t = 10)]
        idle_secs: u64,
        #[arg(long, default_value_t = 3)]
        load_secs: u64,
    },
}

fn main() {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Run {
            counts,
            repeats,
            idle_secs,
            load_secs,
            out,
            no_limits,
        } => report::orchestrate(counts, repeats, idle_secs, load_secs, out, !no_limits),
        Cmd::Worker {
            scenario,
            n,
            idle_secs,
            load_secs,
        } => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap();
            let v = rt.block_on(async {
                match scenario.as_str() {
                    "scale" => scale::run(n, idle_secs, load_secs).await,
                    "limits" => limits::run().await,
                    "micro" => micro::run(n, idle_secs).await,
                    "publisher" => micro::publisher(n),
                    other => panic!("unknown scenario {other}"),
                }
            });
            println!("{}", serde_json::to_string(&v).unwrap());
            // Tear the runtime down with a bound so a stuck task cannot hang the harness.
            rt.shutdown_timeout(std::time::Duration::from_secs(5));
        }
    }
}
