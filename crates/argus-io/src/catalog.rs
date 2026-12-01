//! Loading of OMM (CCSDS Orbit Mean-Elements Message) catalogs in JSON.
//!
//! A catalog file is one JSON array of OMM objects, as written by CelesTrak and
//! Space-Track. Numbers may be JSON numbers or strings (Space-Track's style).

use std::fs;
use std::path::{Path, PathBuf};

use crate::data::{SNAPSHOT_DIR, sha256_bytes};
use crate::scenario::CatalogRef;

/// A loaded catalog.
#[derive(Debug, Clone)]
pub struct Catalog {
    /// The elements, sorted by `norad_id`, one per NORAD id (the latest epoch).
    pub elements: Vec<sgp4::Elements>,
    /// The SHA-256 of the file, lowercase hex.
    pub sha256: String,
    /// The file the catalog was loaded from.
    pub path: PathBuf,
}

/// An error while loading a catalog.
#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    /// The file cannot be opened or read.
    #[error("cannot read catalog {}", path.display())]
    Io {
        /// The catalog file.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// The file is not a JSON array of OMM objects.
    #[error("{}:{line}:{column}: invalid OMM JSON: {message}", path.display())]
    Parse {
        /// The catalog file.
        path: PathBuf,
        /// The 1-based line of the error.
        line: usize,
        /// The 1-based column of the error.
        column: usize,
        /// What is wrong.
        message: String,
    },
}

/// Loads the OMM JSON catalog at `path`.
///
/// The elements are sorted by NORAD id. When an id occurs more than once, the
/// entry with the latest epoch is kept.
///
/// # Errors
///
/// [`CatalogError::Io`] if the file cannot be read, [`CatalogError::Parse`]
/// if it is not a JSON array of OMM objects.
pub fn load(path: &Path) -> Result<Catalog, CatalogError> {
    let bytes = fs::read(path).map_err(|source| CatalogError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    parse(&bytes, path)
}

/// The file name of the bundled sample, as `run.json` records it.
pub const SAMPLE_FILE: &str = "celestrak-sample.json";

/// The bundled 100-object CelesTrak sample, built into the binary; the
/// file is [`SAMPLE_FILE`].
const SAMPLE: &[u8] = include_bytes!("../../../assets/catalog/celestrak-sample.json");

/// The bundled 100-object CelesTrak sample (`snapshot = "sample"` in a
/// scenario), parsed from the copy built into the binary. Its
/// [`Catalog::path`] is `assets/catalog/celestrak-sample.json`, the file in
/// the repository it was built from.
///
/// # Errors
///
/// [`CatalogError::Parse`] only if the bundled file were invalid, which
/// the tests rule out.
pub fn bundled_sample() -> Result<Catalog, CatalogError> {
    parse(SAMPLE, &Path::new("assets/catalog").join(SAMPLE_FILE))
}

/// Parses an OMM JSON catalog held in memory, as [`load`] does; `path` only
/// names it in errors and in [`Catalog::path`].
///
/// # Errors
///
/// [`CatalogError::Parse`] if `bytes` is not a JSON array of OMM objects.
pub fn parse(bytes: &[u8], path: &Path) -> Result<Catalog, CatalogError> {
    let mut elements: Vec<sgp4::Elements> = serde_json::from_slice(bytes).map_err(|e| {
        // The position is in `line` and `column`; drop serde_json's copy.
        let full = e.to_string();
        let position = format!(" at line {} column {}", e.line(), e.column());
        let message = full.strip_suffix(&position).unwrap_or(&full).to_owned();
        CatalogError::Parse {
            path: path.to_path_buf(),
            line: e.line(),
            column: e.column(),
            message,
        }
    })?;
    let sha256 = sha256_bytes(bytes);

    // Latest epoch first within each id, so `dedup_by_key` keeps it.
    elements.sort_by(|a, b| {
        a.norad_id
            .cmp(&b.norad_id)
            .then_with(|| b.datetime.cmp(&a.datetime))
    });
    elements.dedup_by_key(|e| e.norad_id);

    Ok(Catalog {
        elements,
        sha256,
        path: path.to_path_buf(),
    })
}

/// Whether `name` names a file directly in the snapshot directory: not
/// empty, no path separator, and not `.` or `..`. Scenario loading and
/// [`resolve`] both apply it, so a snapshot can never be read from
/// elsewhere.
#[must_use]
pub fn is_snapshot_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != ".."
}

/// Why a scenario's catalog cannot be had.
#[derive(Debug, thiserror::Error)]
pub enum ResolveError {
    /// The snapshot is not a plain file name ([`is_snapshot_name`]).
    #[error("catalog snapshot `{0}` is not a file name")]
    SnapshotName(String),
    /// The snapshot is not in the data directory.
    #[error("catalog snapshot `{}` does not exist", .0.display())]
    MissingSnapshot(PathBuf),
    /// The snapshot cannot be loaded.
    #[error(transparent)]
    Load(#[from] CatalogError),
    /// The snapshot's contents do not match the scenario's `sha256`.
    #[error("catalog snapshot `{file}` has sha256 {actual}, but the scenario expects {expected}")]
    Hash {
        /// The snapshot file name.
        file: String,
        /// The scenario's `sha256`.
        expected: String,
        /// The file's SHA-256.
        actual: String,
    },
}

/// Loads the catalog a scenario names: the bundled sample, or a snapshot
/// in `data_dir`, checked against the scenario's `sha256` if it gives one.
/// Returns it with the file name `run.json` records.
///
/// # Errors
///
/// [`ResolveError`] if the snapshot name is not a file name (a scenario
/// built in code is not checked by the loader), the file is absent or
/// unreadable, or its SHA-256 differs.
pub fn resolve(catalog: &CatalogRef, data_dir: &Path) -> Result<(Catalog, String), ResolveError> {
    match catalog {
        CatalogRef::Sample => Ok((bundled_sample()?, SAMPLE_FILE.to_owned())),
        CatalogRef::Snapshot { file, sha256 } => {
            if !is_snapshot_name(file) {
                return Err(ResolveError::SnapshotName(file.clone()));
            }
            let path = data_dir.join(SNAPSHOT_DIR).join(file);
            if !path.is_file() {
                return Err(ResolveError::MissingSnapshot(path));
            }
            let catalog = load(&path)?;
            if let Some(expected) = sha256
                && !expected.eq_ignore_ascii_case(&catalog.sha256)
            {
                return Err(ResolveError::Hash {
                    file: file.clone(),
                    expected: expected.clone(),
                    actual: catalog.sha256,
                });
            }
            Ok((catalog, file.clone()))
        }
    }
}
