//! The data directory: pinned kernels, dated snapshots and their verification.
//!
//! Layout of a data directory:
//!
//! - `<name>` for every pinned file of the [`Manifest`] (for example `de440s.bsp`);
//! - `snapshots/<prefix>-<stamp>.<ext>` for every [`Snapshot`], each with a
//!   `<file>.sha256` sidecar holding its SHA-256;
//! - `fetch-log.toml`, the [`FetchLog`] of the last request per URL.

mod credentials;
mod dir;
mod fetch;
mod http;
mod manifest;
mod snapshot;
mod verify;

use std::path::PathBuf;

pub use credentials::SpaceTrackCredentials;
#[cfg(feature = "test-support")]
pub(crate) use dir::pinned;
pub use dir::{DataFiles, locate, resolve_dir, resolve_dir_with};
pub use fetch::{
    CELESTRAK_URLS, EARTH_ORIENTATION_URL, FetchError, FetchLog, SPACETRACK_LOGIN_URL,
    SPACETRACK_QUERY_URL, fetch_celestrak, fetch_earth_orientation, fetch_pinned, fetch_spacetrack,
};
pub use http::{Http, HttpError, HttpResponse, UreqHttp};
pub use manifest::{Manifest, PinnedFile};
pub(crate) use snapshot::SNAPSHOT_DIR;
pub use snapshot::{Snapshot, SnapshotKind, latest_snapshot, save_snapshot};
pub(crate) use verify::sha256_bytes;
pub use verify::{FileStatus, sha256_file, verify};

/// An error while resolving, reading or writing the data directory.
#[derive(Debug, thiserror::Error)]
pub enum DataError {
    /// A pinned file of the manifest is absent.
    #[error("missing data file `{}`", dir.join(name).display())]
    MissingPinned {
        /// The data directory.
        dir: PathBuf,
        /// The pinned file name.
        name: String,
    },
    /// No snapshot of a kind the run needs exists.
    #[error("no {} snapshot in `{}`", kind.label(), dir.join("snapshots").display())]
    MissingSnapshot {
        /// The data directory.
        dir: PathBuf,
        /// The kind of snapshot needed.
        kind: SnapshotKind,
    },
    /// No data directory was given and the platform has none.
    #[error("no data directory: set `ARGUS_DATA_DIR` (no platform data directory found)")]
    NoDataDir,
    /// The data manifest is not valid TOML of the expected shape.
    #[error("invalid data manifest: {0}")]
    Manifest(#[from] toml::de::Error),
    /// The fetch log is not valid TOML of the expected shape.
    #[error("{}: invalid fetch log ({reason}); delete it to reset the download limits", path.display())]
    FetchLog {
        /// The fetch log file.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// A file system operation failed. The cause is only the [`source`]
    /// (not repeated in the message), so a report shows it once.
    ///
    /// [`source`]: std::error::Error::source
    #[error("cannot access `{}`", path.display())]
    Io {
        /// The path being read or written.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
}

impl DataError {
    fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { path, source }
    }
}
