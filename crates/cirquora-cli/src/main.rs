//! `cirquora`: command line client of the Cirquora daemon.

#![forbid(unsafe_code)]

mod args;
mod cmds;
mod error;
mod fmt;
mod system;

use clap::Parser;
use error::CliError;

fn main() {
    let cli = args::Cli::parse();
    let json = cli.json;
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("cirquora: cannot start runtime: {e}");
            std::process::exit(1);
        }
    };
    let res: Result<(), CliError> = rt.block_on(cmds::run(cli));
    if let Err(e) = res {
        if !matches!(e, CliError::Partial) {
            if json {
                eprintln!(
                    "{}",
                    serde_json::json!({ "code": e.code(), "message": e.message() })
                );
            } else {
                eprintln!("cirquora: {}", e.message());
            }
        }
        std::process::exit(e.exit_code());
    }
}
