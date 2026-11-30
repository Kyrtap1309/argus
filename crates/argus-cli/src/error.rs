//! The errors of the `argus` command line.

use std::path::PathBuf;

use argus_astro::AstroError;
use argus_io::catalog::CatalogError;
use argus_io::data::{DataError, FetchError, SnapshotKind};

/// A command that failed. `main` renders it through [`miette::Report`].
#[derive(Debug, thiserror::Error)]
pub(crate) enum CliError {
    /// `--source spacetrack` without the credentials in the environment.
    #[error("set SPACETRACK_IDENTITY and SPACETRACK_PASSWORD to fetch from Space-Track")]
    MissingCredentials,
    /// The system clock could not be read.
    #[error("cannot read the system clock: {0}")]
    Clock(String),
    /// Writing to standard output failed (for example a full disk).
    #[error("cannot write to stdout")]
    Output(#[source] std::io::Error),
    /// The data directory could not be resolved, read or written.
    #[error(transparent)]
    Data(#[from] DataError),
    /// A download did not complete.
    #[error(transparent)]
    Fetch(#[from] FetchError),
    /// Arguments that parse but do not fit together; exit code 2 like a
    /// parse error.
    #[error("{0}")]
    Usage(String),
    /// The data directory does not exist or is not a directory.
    #[error("data directory `{}` does not exist", .0.display())]
    NoDataDir(PathBuf),
    /// The object fell below 100 km: its elements no longer describe it.
    #[error("NORAD {norad} is below 100 km altitude at {at}; it has re-entered")]
    Reentered {
        /// The object.
        norad: u64,
        /// The first output time it is that low (UTC).
        at: String,
    },
    /// A catalog file could not be loaded.
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    /// The requested object is not in the catalog.
    #[error("NORAD {norad} is not in {}", catalog.display())]
    UnknownNorad {
        /// The requested id.
        norad: u64,
        /// The catalog searched.
        catalog: PathBuf,
    },
    /// Propagation, a frame transformation or the data load failed.
    #[error(transparent)]
    Astro(#[from] AstroError),
}

impl miette::Diagnostic for CliError {
    fn help<'a>(&'a self) -> Option<Box<dyn std::fmt::Display + 'a>> {
        let help = match self {
            Self::Data(e) | Self::Fetch(FetchError::Data(e)) => data_help(e)?,
            Self::Fetch(e) => fetch_help(e)?,
            Self::NoDataDir(_) => "run `argus data fetch pinned` to create it, or check \
                `--data-dir` and `ARGUS_DATA_DIR`"
                .to_owned(),
            Self::Astro(AstroError::Data { .. }) => "run `argus data verify`; if the file is a \
                snapshot, delete it and its `.sha256` file so the previous snapshot is used, or \
                fetch a new one"
                .to_owned(),
            Self::Astro(AstroError::OutsideCoverage { .. }) => "choose times inside the \
                coverage, or run `argus data fetch earth-orientation` for a newer kernel"
                .to_owned(),
            _ => return None,
        };
        Some(Box::new(help))
    }
}

/// The command that fixes a data-directory problem.
fn data_help(error: &DataError) -> Option<String> {
    Some(match error {
        DataError::MissingPinned { .. } => "run `argus data fetch pinned`".to_owned(),
        DataError::MissingSnapshot {
            kind: SnapshotKind::EarthOrientation,
            ..
        } => "run `argus data fetch earth-orientation`".to_owned(),
        DataError::MissingSnapshot { .. } => "run `argus data fetch catalog`".to_owned(),
        DataError::NoDataDir => "pass `--data-dir <DIR>`".to_owned(),
        _ => return None,
    })
}

/// What to do after a failed download.
fn fetch_help(error: &FetchError) -> Option<String> {
    Some(match error {
        FetchError::TooSoon { next_allowed, .. } => {
            format!("run the same command after {next_allowed}")
        }
        FetchError::LoginRejected { next_allowed } => format!(
            "check `SPACETRACK_IDENTITY` and `SPACETRACK_PASSWORD`, then retry after {next_allowed}"
        ),
        FetchError::Status {
            next_allowed: Some(at),
            ..
        }
        | FetchError::InvalidBody {
            next_allowed: at, ..
        } => format!("run the same command after {at}"),
        FetchError::Status {
            next_allowed: None, ..
        } => "check the URL in the data manifest, then run `argus data fetch pinned` again"
            .to_owned(),
        _ => return None,
    })
}
