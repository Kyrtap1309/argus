//! `argus data`: fetching and verifying the data directory.

use std::path::Path;
use std::process::ExitCode;

use argus_core::Epoch;
use argus_io::data::{
    FetchError, FileStatus, Manifest, Snapshot, SpaceTrackCredentials, UreqHttp, fetch_celestrak,
    fetch_earth_orientation, fetch_pinned, fetch_spacetrack, verify,
};
use clap::{Args, Subcommand, ValueEnum};

use super::{Global, Out};
use crate::error::CliError;

/// `argus data …`.
#[derive(Debug, Args)]
pub struct DataArgs {
    #[command(subcommand)]
    command: DataCommand,
}

#[derive(Debug, Subcommand)]
enum DataCommand {
    /// Download data into the data directory, within the providers' limits.
    #[command(subcommand)]
    Fetch(FetchTarget),
    /// Check every pinned file and snapshot against its recorded SHA-256.
    Verify,
}

#[derive(Debug, Subcommand)]
enum FetchTarget {
    /// The pinned kernels (`de440s.bsp`, `pck11.pca`) that are absent or invalid.
    Pinned,
    /// A new Earth-orientation snapshot from NAIF (at most once per 24 h).
    EarthOrientation,
    /// A new catalog snapshot of GP elements.
    Catalog {
        /// The provider; defaults to `spacetrack` when `SPACETRACK_IDENTITY`
        /// and `SPACETRACK_PASSWORD` are set, `celestrak` otherwise.
        #[arg(long, value_enum)]
        source: Option<CatalogSource>,
    },
}

/// A provider of GP elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CatalogSource {
    /// `CelesTrak` GP groups (at most once per 2 h per group).
    Celestrak,
    /// Space-Track GP query (at most once per hour; needs credentials).
    Spacetrack,
}

/// Runs `argus data …`.
///
/// # Errors
///
/// Any [`CliError`] other than a download refused as too soon, which is
/// reported on stderr with exit code 1.
pub fn run(args: &DataArgs, global: Global<'_>) -> Result<ExitCode, CliError> {
    let dir = global.data_dir()?;
    let mut out = Out::new();
    let code = match &args.command {
        DataCommand::Verify => run_verify(&dir, &mut out, global.quiet)?,
        DataCommand::Fetch(target) => match run_fetch(target, &dir, &mut out, global.quiet) {
            Ok(()) => ExitCode::SUCCESS,
            Err(CliError::Fetch(FetchError::TooSoon {
                url,
                last_attempt,
                next_allowed,
            })) => {
                let utc = |t: &str| t.strip_suffix('Z').unwrap_or(t).to_owned();
                eprintln!(
                    "not fetched: {url} was last requested at {} UTC; allowed again at {} UTC",
                    utc(&last_attempt),
                    utc(&next_allowed)
                );
                ExitCode::FAILURE
            }
            Err(e) => return Err(e),
        },
    };
    out.flush()?;
    Ok(code)
}

/// Prints one line per file; failure unless every file is ok.
fn run_verify(dir: &Path, out: &mut Out, quiet: bool) -> Result<ExitCode, CliError> {
    let mut all_ok = true;
    for status in verify(dir, &Manifest::bundled()) {
        match status {
            FileStatus::Ok { name } => {
                if !quiet {
                    out.line(format_args!("ok {name}"))?;
                }
            }
            FileStatus::Missing { name } => {
                all_ok = false;
                out.line(format_args!("missing {name}"))?;
            }
            FileStatus::Corrupt {
                name,
                expected,
                actual,
            } => {
                all_ok = false;
                out.line(format_args!(
                    "corrupt {name} (expected {expected}, got {actual})"
                ))?;
            }
        }
    }
    Ok(if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn run_fetch(target: &FetchTarget, dir: &Path, out: &mut Out, quiet: bool) -> Result<(), CliError> {
    match target {
        FetchTarget::Pinned => {
            let manifest = Manifest::bundled();
            let fetched = fetch_pinned(&UreqHttp::new(), dir, &manifest)?;
            if !quiet {
                for file in &manifest.files {
                    let state = if fetched.contains(&file.name) {
                        "fetched"
                    } else {
                        "up to date"
                    };
                    out.line(format_args!("{state} {}", file.name))?;
                }
            }
            Ok(())
        }
        FetchTarget::EarthOrientation => {
            let now = now()?;
            let snapshot = fetch_earth_orientation(&UreqHttp::new(), dir, now)?;
            print_snapshot(out, &snapshot, quiet)
        }
        FetchTarget::Catalog { source } => {
            let creds = SpaceTrackCredentials::from_env();
            let source = source.unwrap_or(if creds.is_some() {
                CatalogSource::Spacetrack
            } else {
                CatalogSource::Celestrak
            });
            let snapshot = match source {
                CatalogSource::Celestrak => fetch_celestrak(&UreqHttp::new(), dir, now()?)?,
                CatalogSource::Spacetrack => {
                    let creds = creds.ok_or(CliError::MissingCredentials)?;
                    fetch_spacetrack(&UreqHttp::new(), dir, &creds, now()?)?
                }
            };
            print_snapshot(out, &snapshot, quiet)
        }
    }
}

fn print_snapshot(out: &mut Out, snapshot: &Snapshot, quiet: bool) -> Result<(), CliError> {
    if quiet {
        return Ok(());
    }
    out.line(format_args!("snapshot {}", snapshot.path.display()))
}

/// The current time from the system clock.
fn now() -> Result<Epoch, CliError> {
    Epoch::now().map_err(|e| CliError::Clock(e.to_string()))
}
