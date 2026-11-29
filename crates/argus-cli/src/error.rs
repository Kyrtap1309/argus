//! The errors of the `argus` command line.

use std::path::PathBuf;

use argus_astro::AstroError;
use argus_io::catalog::CatalogError;
use argus_io::data::{DataError, FetchError};

/// A command that failed. `main` renders it through [`miette::Report`].
#[derive(Debug, thiserror::Error)]
pub enum CliError {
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
    /// No `--catalog`, no catalog snapshot and no bundled sample.
    #[error(
        "no catalog: pass `--catalog <path>` or run `argus data fetch catalog` (no snapshot in {}, no {})",
        snapshots.display(),
        sample.display()
    )]
    NoCatalog {
        /// The data directory's snapshot folder that was searched.
        snapshots: PathBuf,
        /// The sample path that was tried.
        sample: PathBuf,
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

impl miette::Diagnostic for CliError {}
