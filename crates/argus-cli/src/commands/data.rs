//! `argus data`: fetching and verifying the data directory.

use std::path::Path;
use std::process::ExitCode;

use argus_core::Epoch;
use argus_io::data::{
    FetchError, FileStatus, Manifest, Snapshot, SnapshotKind, SpaceTrackCredentials, UreqHttp,
    fetch_celestrak, fetch_earth_orientation, fetch_pinned, fetch_spacetrack, latest_snapshot,
    verify,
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
    /// CelesTrak GP groups (at most once per 2 h per group).
    Celestrak,
    /// Space-Track GP query (at most once per hour; needs credentials).
    Spacetrack,
}

/// Runs `argus data …`.
///
/// # Errors
///
/// Any [`CliError`] of the command. A fetch refused as too soon is not an
/// error while a snapshot of that kind exists: it is reported as up to date.
pub fn run(args: &DataArgs, global: Global<'_>) -> Result<ExitCode, CliError> {
    let dir = global.data_dir()?;
    let mut out = Out::new();
    let code = match &args.command {
        DataCommand::Verify => run_verify(&dir, &mut out, global.quiet)?,
        DataCommand::Fetch(target) => {
            run_fetch(target, &dir, &mut out, global.quiet)?;
            ExitCode::SUCCESS
        }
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
            let fetched = fetch_earth_orientation(&UreqHttp::new(), dir, now()?);
            report(out, dir, SnapshotKind::EarthOrientation, fetched, quiet)
        }
        FetchTarget::Catalog { source } => {
            let creds = SpaceTrackCredentials::from_env();
            let source = source.unwrap_or(if creds.is_some() {
                CatalogSource::Spacetrack
            } else {
                CatalogSource::Celestrak
            });
            let (kind, fetched) = match source {
                CatalogSource::Celestrak => (
                    SnapshotKind::CatalogCelestrak,
                    fetch_celestrak(&UreqHttp::new(), dir, now()?),
                ),
                CatalogSource::Spacetrack => {
                    let creds = creds.ok_or(CliError::MissingCredentials)?;
                    (
                        SnapshotKind::CatalogSpaceTrack,
                        fetch_spacetrack(&UreqHttp::new(), dir, &creds, now()?),
                    )
                }
            };
            report(out, dir, kind, fetched, quiet)
        }
    }
}

/// Prints the new snapshot, or the existing one of `kind` when the provider
/// may not be asked yet.
fn report(
    out: &mut Out,
    dir: &Path,
    kind: SnapshotKind,
    fetched: Result<Snapshot, FetchError>,
    quiet: bool,
) -> Result<(), CliError> {
    let line = match fetched {
        Ok(snapshot) => format!("snapshot {}", snapshot.path.display()),
        Err(FetchError::TooSoon {
            url,
            last_attempt,
            next_allowed,
        }) => match latest_snapshot(dir, kind)? {
            Some(existing) => format!(
                "up to date {} (next fetch allowed at {next_allowed})",
                existing.path.display()
            ),
            None => {
                return Err(FetchError::TooSoon {
                    url,
                    last_attempt,
                    next_allowed,
                }
                .into());
            }
        },
        Err(e) => return Err(e.into()),
    };
    if !quiet {
        out.line(line)?;
    }
    Ok(())
}

/// The current time from the system clock.
fn now() -> Result<Epoch, CliError> {
    Epoch::now().map_err(|e| CliError::Clock(e.to_string()))
}
