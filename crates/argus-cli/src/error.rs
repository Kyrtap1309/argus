//! The errors of the `argus` command line.

use std::path::PathBuf;

use argus_astro::AstroError;
use argus_engine::EngineError;
use argus_io::catalog::{CatalogError, ResolveError};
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
    /// `argus run` without `--force` found an output directory that
    /// `--force` would replace.
    #[error("{} already exists; pass --force to replace it", .0.display())]
    OutExists(PathBuf),
    /// `argus run` found an output directory that is neither empty nor a
    /// run directory, which even `--force` does not replace.
    #[error("{} is not an Argus run directory; refusing to replace it", .0.display())]
    NotRunDir(PathBuf),
    /// `argus run` was given a file as its output directory.
    #[error("{} is a file, not a run directory; refusing to replace it", .0.display())]
    OutIsFile(PathBuf),
    /// `argus report` was given a path that does not exist.
    #[error("`{}` does not exist", .0.display())]
    NoSuchRun(PathBuf),
    /// `argus report` was given a path without a `run.json`.
    #[error("`{}` is not an Argus run directory (no run.json)", .0.display())]
    NotARun(PathBuf),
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
    /// The scenario's catalog cannot be had.
    #[error(transparent)]
    ScenarioCatalog(#[from] ResolveError),
    /// The loaded data do not cover the scenario period.
    #[error("the scenario period {period} is not covered by the {data} ({covered})")]
    NotCovered {
        /// The data that fall short.
        data: CoverageData,
        /// The scenario period, UTC.
        period: String,
        /// What the data cover, UTC.
        covered: String,
        /// Whether the period runs past the end of the data, rather than
        /// starting before them.
        late: bool,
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

/// The data whose span a run must lie in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CoverageData {
    /// The Earth-orientation snapshot.
    EarthOrientation,
    /// The pinned planetary ephemeris.
    Ephemeris,
}

impl std::fmt::Display for CoverageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::EarthOrientation => "Earth-orientation data",
            Self::Ephemeris => "planetary ephemeris",
        })
    }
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
            Self::ScenarioCatalog(ResolveError::MissingSnapshot(_)) => {
                "run `argus data fetch catalog` and set the \
                scenario's `snapshot` to the new file's name, or copy the file into the \
                `snapshots` directory"
                    .to_owned()
            }
            Self::ScenarioCatalog(ResolveError::Hash { .. }) => {
                "the snapshot changed since the scenario was written: \
                restore the original file, or update the scenario's `sha256`"
                    .to_owned()
            }
            Self::OutExists(_) => "choose another `--out`, or pass `--force`".to_owned(),
            Self::NotRunDir(_) => "choose another `--out`; if the directory is left over \
                from a failed run, delete it"
                .to_owned(),
            Self::OutIsFile(_) => "choose another `--out`".to_owned(),
            Self::NotARun(_) => "create one with `argus run`".to_owned(),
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
            Self::Astro(AstroError::OutsideCoverage { .. })
            | Self::Engine(EngineError::Window {
                reason: AstroError::OutsideCoverage { .. },
                ..
            }) => "choose times inside the coverage, or run `argus data fetch \
                earth-orientation` for a newer kernel"
                .to_owned(),
            Self::NotCovered {
                data: CoverageData::EarthOrientation,
                late: true,
                ..
            } => "fetch newer Earth-orientation data with `argus data fetch \
                earth-orientation`, or move the scenario's `start` earlier"
                .to_owned(),
            Self::NotCovered { .. } => "move the scenario's `start` (or shorten its \
                `duration`) so that the period lies inside what the data cover"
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
