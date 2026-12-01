//! The `argus` command line.

mod commands;
mod error;
mod progress;

use std::io::IsTerminal;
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
    arg_required_else_help = true,
    after_help = "First run: `argus data fetch pinned`, then `argus data fetch earth-orientation`."
)]
struct Cli {
    /// The data directory [default: `ARGUS_DATA_DIR`, then the platform data
    /// directory].
    #[arg(
        long,
        global = true,
        value_name = "DIR",
        help_heading = "Global options"
    )]
    data_dir: Option<PathBuf>,
    /// Print only results and problems, no informational lines.
    #[arg(
        short,
        long,
        global = true,
        conflicts_with = "verbose",
        help_heading = "Global options"
    )]
    quiet: bool,
    /// Also print the data directory in use.
    #[arg(short, long, global = true, help_heading = "Global options")]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

fn main() -> ExitCode {
    // Long messages (paths, one-line reasons) stay on one line so they can
    // be searched and copied. Installing fails only if a hook already
    // exists, which cannot happen this early.
    // Without a terminal, or with NO_COLOR, errors are plain ASCII.
    let fancy = std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let _ = miette::set_hook(Box::new(move |_| {
        Box::new(
            miette::MietteHandlerOpts::new()
                .wrap_lines(false)
                .unicode(fancy)
                .color(fancy)
                .build(),
        )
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
