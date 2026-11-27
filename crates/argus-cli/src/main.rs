//! The `argus` command line.

// Declared now to fix the crate graph (spec §3.1); replaced by real use later.
use argus_astro as _;
use argus_catalog as _;
use argus_core as _;
use argus_engine as _;
use argus_io as _;
use argus_sensors as _;

use clap::{CommandFactory, Parser};

/// Simulator of a ground-based space surveillance network.
#[derive(Debug, Parser)]
#[command(name = "argus", version)]
struct Cli {}

fn main() -> std::io::Result<()> {
    let Cli {} = Cli::parse();
    // No subcommands yet (M1 adds `run`, `report` and `data`): show help.
    Cli::command().print_help()
}
