//! The `argus` command line.

use std::process::ExitCode;

use clap::{CommandFactory, Parser};

/// Simulator of a ground-based space surveillance network.
#[derive(Debug, Parser)]
#[command(name = "argus", bin_name = "argus", version)]
struct Cli {}

fn main() -> ExitCode {
    Cli::parse();
    // No subcommands yet (M1 adds `run`, `report` and `data`): show help.
    match Cli::command().print_help() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: cannot write help: {err}");
            ExitCode::FAILURE
        }
    }
}
