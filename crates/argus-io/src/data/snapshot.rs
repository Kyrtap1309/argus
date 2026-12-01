//! Dated snapshots of data that changes upstream (ADR 0011).

use std::fs;
use std::path::{Path, PathBuf};

use argus_core::Epoch;

use super::DataError;
use super::verify::sha256_bytes;

/// The subdirectory of the data directory that holds snapshots.
pub(crate) const SNAPSHOT_DIR: &str = "snapshots";

/// The length of a stamp, `YYYYMMDDTHHMMZ`.
const STAMP_LEN: usize = 14;

/// What a snapshot contains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SnapshotKind {
    /// The NAIF high-precision Earth-orientation kernel.
    EarthOrientation,
    /// CelesTrak GP elements (JSON).
    CatalogCelestrak,
    /// Space-Track GP elements (JSON).
    CatalogSpaceTrack,
}

impl SnapshotKind {
    /// Every snapshot kind.
    pub const ALL: [Self; 3] = [
        Self::EarthOrientation,
        Self::CatalogCelestrak,
        Self::CatalogSpaceTrack,
    ];

    /// The file name prefix.
    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::EarthOrientation => "earth-orientation",
            Self::CatalogCelestrak => "catalog-celestrak",
            Self::CatalogSpaceTrack => "catalog-spacetrack",
        }
    }

    /// A short name for messages.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::EarthOrientation => "Earth-orientation",
            Self::CatalogCelestrak => "CelesTrak catalog",
            Self::CatalogSpaceTrack => "Space-Track catalog",
        }
    }

    /// The file extension, without the dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::EarthOrientation => "bpc",
            Self::CatalogCelestrak | Self::CatalogSpaceTrack => "json",
        }
    }

    /// Whether `file_name` names a snapshot of this kind.
    pub(super) fn matches(self, file_name: &str) -> bool {
        self.stamp_of(file_name).is_some()
    }

    /// The stamp of `file_name` if it names a snapshot of this kind.
    fn stamp_of(self, file_name: &str) -> Option<&str> {
        let stamp = file_name
            .strip_prefix(self.prefix())?
            .strip_prefix('-')?
            .strip_suffix(self.extension())?
            .strip_suffix('.')?;
        is_stamp(stamp).then_some(stamp)
    }
}

/// A saved snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// What the snapshot contains.
    pub kind: SnapshotKind,
    /// The snapshot file.
    pub path: PathBuf,
    /// When it was taken, UTC `YYYYMMDDTHHMMZ`.
    pub stamp: String,
    /// The SHA-256 recorded in its sidecar, lowercase hex.
    pub sha256: String,
}

/// Writes `bytes` as `snapshots/<prefix>-<stamp>.<ext>` with a `.sha256`
/// sidecar. A snapshot with the same stamp is replaced.
///
/// # Errors
///
/// [`DataError::Io`] if the directory or a file cannot be written.
pub fn save_snapshot(
    dir: &Path,
    kind: SnapshotKind,
    bytes: &[u8],
    now: Epoch,
) -> Result<Snapshot, DataError> {
    let snapshots = dir.join(SNAPSHOT_DIR);
    fs::create_dir_all(&snapshots).map_err(DataError::io(&snapshots))?;

    let stamp = stamp(now);
    let file_name = format!("{}-{stamp}.{}", kind.prefix(), kind.extension());
    let path = snapshots.join(&file_name);
    fs::write(&path, bytes).map_err(DataError::io(&path))?;

    let sha256 = sha256_bytes(bytes);
    let sidecar = sidecar_path(&path);
    fs::write(&sidecar, format!("{sha256}  {file_name}\n")).map_err(DataError::io(&sidecar))?;

    Ok(Snapshot {
        kind,
        path,
        stamp,
        sha256,
    })
}

/// The newest snapshot of `kind` by stamp, or `None` if there is none.
///
/// Snapshot files without a sidecar (an interrupted save) are skipped.
///
/// # Errors
///
/// [`DataError::Io`] if the snapshot directory or a sidecar cannot be read.
pub fn latest_snapshot(dir: &Path, kind: SnapshotKind) -> Result<Option<Snapshot>, DataError> {
    let mut newest: Option<(String, PathBuf)> = None;
    for path in snapshot_files(dir)? {
        let Some(stamp) = file_name(&path).and_then(|n| kind.stamp_of(n)) else {
            continue;
        };
        // Fixed-width digits, so the lexical order is the time order.
        if newest.as_ref().is_some_and(|(s, _)| s.as_str() >= stamp)
            || !sidecar_path(&path).is_file()
        {
            continue;
        }
        newest = Some((stamp.to_owned(), path));
    }
    newest
        .map(|(stamp, path)| {
            let sha256 = read_sidecar(&sidecar_path(&path))?;
            Ok(Snapshot {
                kind,
                path,
                stamp,
                sha256,
            })
        })
        .transpose()
}

/// The UTC stamp `YYYYMMDDTHHMMZ` of `epoch`.
fn stamp(epoch: Epoch) -> String {
    let (y, mo, d, h, mi, _, _) = epoch.to_gregorian_utc();
    format!("{y:04}{mo:02}{d:02}T{h:02}{mi:02}Z")
}

fn is_stamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == STAMP_LEN
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'T'
        && b[9..13].iter().all(u8::is_ascii_digit)
        && b[13] == b'Z'
}

/// Every snapshot data file (not sidecar) in `dir/snapshots`, sorted by path.
/// A missing snapshot directory yields none.
pub(super) fn snapshot_files(dir: &Path) -> Result<Vec<PathBuf>, DataError> {
    let snapshots = dir.join(SNAPSHOT_DIR);
    let entries = match fs::read_dir(&snapshots) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(DataError::io(&snapshots)(e)),
    };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.map_err(DataError::io(&snapshots))?.path();
        let is_snapshot = file_name(&path)
            .is_some_and(|n| SnapshotKind::ALL.iter().any(|k| k.stamp_of(n).is_some()));
        if is_snapshot && path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// The sidecar of a snapshot file: `<file>.sha256`.
pub(super) fn sidecar_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".sha256");
    PathBuf::from(name)
}

/// The hash recorded in a sidecar (its first whitespace-separated field).
pub(super) fn read_sidecar(sidecar: &Path) -> Result<String, DataError> {
    let text = fs::read_to_string(sidecar).map_err(DataError::io(sidecar))?;
    Ok(text
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase())
}

pub(super) fn file_name(path: &Path) -> Option<&str> {
    path.file_name().and_then(|n| n.to_str())
}
