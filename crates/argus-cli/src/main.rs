//! The `argus` command line.

mod commands;
mod error;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use commands::{Command, Global};

/// Simulator of a ground-based space surveillance network.
#[derive(Debug, Parser)]
#[command(
    name = "argus",
    bin_name = "argus",
    version,
    arg_required_else_help = true
)]
struct Cli {
    /// The data directory [default: `ARGUS_DATA_DIR`, then the platform data
    /// directory].
    #[arg(long, global = true, value_name = "DIR")]
    data_dir: Option<PathBuf>,
    /// Print only problems, not per-file success lines.
    #[arg(short, long, global = true, conflicts_with = "verbose")]
    quiet: bool,
    /// Also print the data directory in use.
    #[arg(short, long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let global = Global {
        data_dir: cli.data_dir.as_deref(),
        quiet: cli.quiet,
        verbose: cli.verbose,
    };
    match commands::run(&cli.command, global) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("{:?}", miette::Report::new(err));
            ExitCode::FAILURE
        }
    }
}
