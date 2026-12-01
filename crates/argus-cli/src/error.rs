//! The errors of the `argus` command line.

use std::path::PathBuf;

use argus_astro::AstroError;
use argus_engine::EngineError;
use argus_io::catalog::CatalogError;
use argus_io::data::{DataError, FetchError, SnapshotKind};
use argus_io::run::RunFileError;
use argus_io::scenario::ScenarioError;
use miette::Diagnostic;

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
    /// A scenario file is invalid; its diagnostic is shown as is.
    #[error(transparent)]
    Scenario(#[from] ScenarioError),
    /// The scenario could not be prepared or run.
    #[error(transparent)]
    Engine(#[from] EngineError),
    /// A run directory could not be written or read.
    #[error(transparent)]
    RunFile(#[from] RunFileError),
    /// `argus run` without `--force` found its output directory.
    #[error("{} already exists; pass --force to replace it", .0.display())]
    OutExists(PathBuf),
    /// `argus run --force` found an output directory that is neither empty
    /// nor a run directory.
    #[error("{} is not an Argus run directory; refusing to replace it", .0.display())]
    NotRunDir(PathBuf),
    /// `argus run --force` was asked to replace the current directory or
    /// one of its ancestors.
    #[error("{} is the current directory or contains it; refusing to replace it", .0.display())]
    OutContainsCwd(PathBuf),
    /// `argus report --compare --out` names a run directory, whose own
    /// reports the comparison would overwrite.
    #[error("{} is a run directory; refusing to write a comparison into it", .0.display())]
    CompareIntoRun(PathBuf),
    /// The old output directory could not be removed.
    #[error("cannot replace `{}`", path.display())]
    Replace {
        /// The directory.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// The scenario's catalog snapshot is not in the data directory.
    #[error("catalog snapshot `{}` does not exist", .0.display())]
    MissingCatalogSnapshot(PathBuf),
    /// The scenario's catalog snapshot names something other than a file
    /// in the snapshot directory.
    #[error("catalog snapshot `{0}` is not a file name")]
    SnapshotName(String),
    /// The catalog snapshot's contents do not match the scenario's sha256.
    #[error("catalog snapshot `{file}` has sha256 {actual}, but the scenario expects {expected}")]
    CatalogHash {
        /// The snapshot file name.
        file: String,
        /// The scenario's `sha256`.
        expected: String,
        /// The file's SHA-256.
        actual: String,
    },
    /// The worker thread pool could not be started.
    #[error("cannot start {threads} worker threads: {reason}")]
    Threads {
        /// The requested number.
        threads: usize,
        /// Why it failed.
        reason: String,
    },
}

impl Diagnostic for CliError {
    fn code<'a>(&'a self) -> Option<Box<dyn std::fmt::Display + 'a>> {
        match self {
            Self::Scenario(e) => e.code(),
            _ => None,
        }
    }

    fn source_code(&self) -> Option<&dyn miette::SourceCode> {
        match self {
            Self::Scenario(e) => e.source_code(),
            _ => None,
        }
    }

    fn labels(&self) -> Option<Box<dyn Iterator<Item = miette::LabeledSpan> + '_>> {
        match self {
            Self::Scenario(e) => e.labels(),
            _ => None,
        }
    }

    fn related<'a>(&'a self) -> Option<Box<dyn Iterator<Item = &'a dyn Diagnostic> + 'a>> {
        match self {
            Self::Scenario(e) => e.related(),
            _ => None,
        }
    }

    fn help<'a>(&'a self) -> Option<Box<dyn std::fmt::Display + 'a>> {
        let help = match self {
            Self::Scenario(e) => return e.help(),
            Self::MissingCatalogSnapshot(_) => "run `argus data fetch catalog` and set the \
                scenario's `snapshot` to the new file's name, or copy the file into the \
                `snapshots` directory"
                .to_owned(),
            Self::CatalogHash { .. } => "the snapshot changed since the scenario was written: \
                restore the original file, or update the scenario's `sha256`"
                .to_owned(),
            Self::OutExists(_) => "choose another `--out`, or pass `--force`".to_owned(),
            Self::NotRunDir(_) => "if it is left over from a failed run, delete it; otherwise \
                choose another `--out`"
                .to_owned(),
            Self::OutContainsCwd(_) => "run from outside it, or pass a path that does not \
                contain the current directory"
                .to_owned(),
            Self::CompareIntoRun(_) => "omit `--out` to write into `<RUN_DIR>/compare-<name>`, \
                or choose another directory"
                .to_owned(),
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
