//! Resolving the data directory and locating the files a run needs.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::{DataError, Manifest, SnapshotKind, latest_snapshot};

/// The environment variable that overrides the platform data directory.
const ENV_VAR: &str = "ARGUS_DATA_DIR";

/// The planetary ephemeris kernel.
const DE440S: &str = "de440s.bsp";
/// The planetary constants kernel.
const PCK: &str = "pck11.pca";

/// The fix for a missing pinned file.
const FETCH_PINNED: &str = "argus data fetch pinned";
/// The fix for a missing Earth-orientation snapshot.
const FETCH_EARTH_ORIENTATION: &str = "argus data fetch earth-orientation";

/// The data files a propagation run loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataFiles {
    /// The `de440s.bsp` planetary ephemeris.
    pub de440s: PathBuf,
    /// The `pck11.pca` planetary constants.
    pub pck: PathBuf,
    /// The latest Earth-orientation (`.bpc`) snapshot.
    pub earth_orientation: PathBuf,
}

/// Resolves the data directory: `cli`, then `ARGUS_DATA_DIR`, then the
/// platform data directory.
///
/// # Errors
///
/// [`DataError::NoDataDir`] if neither is given and the platform has none.
pub fn resolve_dir(cli: Option<&Path>) -> Result<PathBuf, DataError> {
    resolve_dir_with(cli, std::env::var_os(ENV_VAR))
}

/// [`resolve_dir`] with the environment value passed in explicitly.
///
/// An empty `env` value counts as unset.
///
/// # Errors
///
/// [`DataError::NoDataDir`] if neither is given and the platform has none.
pub fn resolve_dir_with(cli: Option<&Path>, env: Option<OsString>) -> Result<PathBuf, DataError> {
    if let Some(dir) = cli {
        return Ok(dir.to_path_buf());
    }
    if let Some(dir) = env.filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    directories::ProjectDirs::from("", "", "argus")
        .map(|p| p.data_dir().to_path_buf())
        .ok_or(DataError::NoDataDir)
}

/// Locates the pinned kernels and the latest Earth-orientation snapshot in `dir`.
///
/// Only presence is checked; use [`verify`](super::verify) for integrity.
///
/// # Errors
///
/// [`DataError::Missing`] naming the first absent file and the
/// `argus data fetch …` command that provides it, or [`DataError::Io`] if the
/// snapshot directory cannot be read.
pub fn locate(dir: &Path, manifest: &Manifest) -> Result<DataFiles, DataError> {
    let de440s = pinned(dir, manifest, DE440S)?;
    let pck = pinned(dir, manifest, PCK)?;
    let earth_orientation = latest_snapshot(dir, SnapshotKind::EarthOrientation)?
        .ok_or_else(|| DataError::Missing {
            name: SnapshotKind::EarthOrientation.prefix().to_owned(),
            fix: FETCH_EARTH_ORIENTATION.to_owned(),
        })?
        .path;
    Ok(DataFiles {
        de440s,
        pck,
        earth_orientation,
    })
}

/// The path of the pinned file `name`, if the manifest lists it and it exists.
fn pinned(dir: &Path, manifest: &Manifest, name: &str) -> Result<PathBuf, DataError> {
    let path = dir.join(name);
    if manifest.file(name).is_some() && path.is_file() {
        Ok(path)
    } else {
        Err(DataError::Missing {
            name: name.to_owned(),
            fix: FETCH_PINNED.to_owned(),
        })
    }
}
