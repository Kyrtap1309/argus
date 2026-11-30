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
    // Long messages (paths, one-line reasons) stay on one line so they can
    // be searched and copied. Installing fails only if a hook already
    // exists, which cannot happen this early.
    let _ = miette::set_hook(Box::new(|_| {
        Box::new(miette::MietteHandlerOpts::new().wrap_lines(false).build())
    }));
    let cli = Cli::parse();
    let global = Global {
        data_dir: cli.data_dir.as_deref(),
        quiet: cli.quiet,
        verbose: cli.verbose,
    };
    match commands::run(&cli.command, global) {
        Ok(code) => code,
        // A reader that stops early (`argus ... | head`) is not a failure.
        Err(error::CliError::Output(e)) if e.kind() == std::io::ErrorKind::BrokenPipe => {
            ExitCode::SUCCESS
        }
        Err(err) => {
            let code = if matches!(err, error::CliError::Usage(_)) {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            };
            eprintln!("{:?}", miette::Report::new(err));
            code
        }
    }
}
