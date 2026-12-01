//! The `cargo xtask` command line.

use std::path::PathBuf;
use std::str::FromStr;

use clap::{Parser, Subcommand};

use crate::{bench_gate, pass_loss};

/// Repository automation for Argus.
#[derive(Debug, Parser)]
#[command(name = "xtask", bin_name = "cargo xtask")]
pub struct Cli {
    /// What to run.
    #[command(subcommand)]
    pub command: Command,
}

/// A `cargo xtask` command.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Check the crate dependency rule (ADR 0010).
    CheckDeps {
        /// The workspace to check instead of this one.
        #[arg(long, value_name = "Cargo.toml")]
        manifest_path: Option<PathBuf>,
    },
    /// Run the performance gate.
    ///
    /// The full gate is 40,000 objects, 20 sites and 7 days; with --quick
    /// it is 1,000 objects, 5 sites and 1 day. Without --threads it runs
    /// with 8 and with 20 threads, each in a child process.
    BenchGate(bench_gate::Options),
    /// Measure the passes coarse sampling misses against a 1 s reference
    /// (ADR 0013).
    ///
    /// By default 1,000 LEO objects for 24 h over the 20 gate radars, or
    /// over the sensors of the --scenario file.
    PassLoss(pass_loss::Options),
}

/// Parses a flag value that must be a positive integer.
pub(crate) fn positive<T: FromStr + Default + PartialOrd>(value: &str) -> Result<T, String> {
    match value.parse::<T>() {
        Ok(n) if n > T::default() => Ok(n),
        _ => Err("needs a positive integer".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use clap::CommandFactory as _;

    use super::*;

    fn parse(args: &[&str]) -> Result<Command, clap::Error> {
        Cli::try_parse_from(std::iter::once("xtask").chain(args.iter().copied()))
            .map(|cli| cli.command)
    }

    #[test]
    fn definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_the_documented_invocations() {
        assert!(matches!(
            parse(&["check-deps"]),
            Ok(Command::CheckDeps {
                manifest_path: None
            })
        ));
        assert!(matches!(
            parse(&["check-deps", "--manifest-path", "x/Cargo.toml"]),
            Ok(Command::CheckDeps { manifest_path: Some(p) }) if p == Path::new("x/Cargo.toml")
        ));
        assert!(matches!(
            parse(&["bench-gate", "--quick", "--threads", "4"]),
            Ok(Command::BenchGate(o)) if o.quick && o.threads == Some(4)
        ));
        assert!(matches!(
            parse(&["pass-loss", "--scenario", "assets/scenarios/baseline.toml"]),
            Ok(Command::PassLoss(o)) if o.scenario.is_some()
        ));
    }

    #[test]
    fn rejects_bad_usage() {
        use clap::error::ErrorKind;
        let kind = |args: &[&str]| parse(args).map(|_| ()).unwrap_err().kind();
        assert_eq!(kind(&["bogus"]), ErrorKind::InvalidSubcommand);
        assert_eq!(
            kind(&[]),
            ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        );
        assert_eq!(
            kind(&["check-deps", "--manifest-path"]),
            ErrorKind::InvalidValue
        );
        assert_eq!(kind(&["check-deps", "extra"]), ErrorKind::UnknownArgument);
    }
}
