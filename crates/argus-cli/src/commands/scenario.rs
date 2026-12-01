//! `argus scenario`: checking scenario files.

use std::path::PathBuf;
use std::process::ExitCode;

use argus_core::Epoch;
use argus_io::scenario::Scenario;
use clap::{Args, Subcommand};

use super::Out;
use crate::error::CliError;

/// `argus scenario …`.
#[derive(Debug, Args)]
pub(crate) struct ScenarioArgs {
    #[command(subcommand)]
    command: ScenarioCommand,
}

#[derive(Debug, Subcommand)]
enum ScenarioCommand {
    /// Check a scenario file and the network files it includes.
    ///
    /// Prints `ok: <name>, <n> sensor(s), <start> to <end>`, or the problem
    /// located in the offending file. Needs no data directory.
    #[command(after_help = "Example:
  argus scenario check assets/scenarios/baseline.toml")]
    Check {
        /// The scenario file (TOML).
        #[arg(value_name = "FILE")]
        file: PathBuf,
    },
}

/// Runs `argus scenario …`.
///
/// # Errors
///
/// [`CliError::Scenario`] if the scenario is invalid, [`CliError::Output`]
/// if standard output cannot be written.
pub(crate) fn run(args: &ScenarioArgs) -> Result<ExitCode, CliError> {
    match &args.command {
        ScenarioCommand::Check { file } => {
            let scenario = argus_io::scenario::load(file)?;
            let mut out = Out::new();
            out.line(format_args!(
                "ok: {}, {}, {}",
                scenario.name,
                sensor_count(&scenario),
                period(&scenario)
            ))?;
            out.flush()?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// The number of sensors with its noun: `1 sensor`, `12 sensors`.
pub(crate) fn sensor_count(scenario: &Scenario) -> String {
    match scenario.sensors.len() {
        1 => "1 sensor".to_owned(),
        n => format!("{n} sensors"),
    }
}

/// The simulated period: `<start> to <end>`, UTC to the second.
pub(crate) fn period(scenario: &Scenario) -> String {
    format!(
        "{} to {}",
        utc(scenario.start),
        utc(scenario.start + scenario.duration.0)
    )
}

/// `time` in UTC, ISO 8601 to the second (truncated).
fn utc(time: Epoch) -> String {
    let (year, month, day, hour, minute, second, _) = time.to_gregorian_utc();
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}
