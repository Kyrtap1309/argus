//! The errors of the `argus` command line.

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
}

impl miette::Diagnostic for CliError {}
