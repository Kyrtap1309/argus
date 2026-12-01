//! The subcommands of `argus` and what they share.

pub(crate) mod data;
pub(crate) mod propagate;
pub(crate) mod report;
pub(crate) mod run;
pub(crate) mod scenario;

use std::io::{BufWriter, StdoutLock, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Subcommand;

use crate::error::CliError;

/// The subcommands of `argus`.
#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Fetch and verify reference data and catalog snapshots.
    Data(data::DataArgs),
    /// Propagate one catalog object and print its GCRF positions.
    ///
    /// Prints one row every `--step` seconds from `--from` to `--to`
    /// inclusive; with `--site`, also the azimuth, elevation and range from
    /// that site.
    #[command(after_help = "Examples:
  argus propagate --norad 25544 --from 2026-11-29T10:00:00Z --to 2026-11-29T11:00:00Z
  argus propagate --norad 25544 --from 2026-11-29T10:00:00Z --to 2026-11-29T11:00:00Z \\
    --step 300 --site 52.23,21.01,0.1 --model truth")]
    Propagate(propagate::PropagateArgs),
    /// Check scenario files.
    Scenario(scenario::ScenarioArgs),
    /// Simulate a scenario and write its run directory.
    ///
    /// Writes `run.json`, `objects.parquet`, `passes.parquet`,
    /// `timings.json`, `metrics.json`, `report.md` and `report.html` into
    /// `--out`, then prints the directory and a summary. An existing `--out`
    /// is refused unless `--force` is given, and even then only an empty
    /// directory or an earlier run directory is replaced.
    #[command(after_help = "Examples:
  argus run assets/scenarios/baseline.toml
  argus run assets/scenarios/plus-australia.toml --out runs/plus-australia --threads 4
  argus run assets/scenarios/baseline.toml --out runs/baseline --force")]
    Run(run::RunArgs),
    /// Rebuild a run's reports from its files, or compare two runs.
    ///
    /// Without `--compare`, rewrites the run's `metrics.json`, `report.md`
    /// and `report.html`. With `--compare`, writes `comparison.json`,
    /// `report.md` and `report.html` (A is `RUN_DIR`, B the other run) to
    /// `--out`, replacing those files in place, and prints warnings about
    /// inputs that differ.
    #[command(after_help = "Examples:
  argus report runs/baseline
  argus report runs/baseline --compare runs/plus-australia
  argus report runs/baseline --compare runs/plus-australia --out runs/comparison")]
    Report(report::ReportArgs),
}

/// The options given before (or after) any subcommand.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Global<'a> {
    /// `--data-dir`, if given.
    pub(crate) data_dir: Option<&'a Path>,
    /// `-q`: suppress informational lines.
    pub(crate) quiet: bool,
    /// `-v`: report the data directory in use on stderr.
    pub(crate) verbose: bool,
}

impl Global<'_> {
    /// The data directory: `--data-dir`, then `ARGUS_DATA_DIR`, then the
    /// platform data directory. Reported on stderr with `-v`.
    ///
    /// # Errors
    ///
    /// [`CliError::Data`] if none can be determined.
    pub(crate) fn data_dir(&self) -> Result<PathBuf, CliError> {
        let dir = argus_io::data::resolve_dir(self.data_dir)?;
        if self.verbose {
            eprintln!("data directory {}", dir.display());
        }
        Ok(dir)
    }
}

/// Runs `command`; the exit code distinguishes success from a reported
/// failure (such as a corrupt file) that is not an error.
///
/// # Errors
///
/// Any [`CliError`] of the command.
pub(crate) fn run(command: &Command, global: Global<'_>) -> Result<ExitCode, CliError> {
    match command {
        Command::Data(args) => data::run(args, global),
        Command::Propagate(args) => propagate::run(args, global),
        Command::Scenario(args) => scenario::run(args),
        Command::Run(args) => run::run(args, global),
        Command::Report(args) => report::run(args),
    }
}

/// Buffered standard output, with write failures as [`CliError::Output`].
/// Callers must [`flush`](Self::flush) so a late write error is reported.
pub(crate) struct Out(BufWriter<StdoutLock<'static>>);

impl Out {
    /// The locked, buffered standard output.
    pub(crate) fn new() -> Self {
        Self(BufWriter::new(std::io::stdout().lock()))
    }

    /// Writes `line` and a newline.
    ///
    /// # Errors
    ///
    /// [`CliError::Output`] if standard output cannot be written.
    pub(crate) fn line(&mut self, line: impl std::fmt::Display) -> Result<(), CliError> {
        writeln!(self.0, "{line}").map_err(CliError::Output)
    }

    /// Flushes standard output.
    ///
    /// # Errors
    ///
    /// [`CliError::Output`] if standard output cannot be written.
    pub(crate) fn flush(&mut self) -> Result<(), CliError> {
        self.0.flush().map_err(CliError::Output)
    }
}
