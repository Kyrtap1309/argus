//! Loading of OMM (CCSDS Orbit Mean-Elements Message) catalogs in JSON.
//!
//! A catalog file is one JSON array of OMM objects, as written by `CelesTrak` and
//! Space-Track. Numbers may be JSON numbers or strings (Space-Track's style).

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use crate::data::{DataError, sha256_file};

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
    #[error("{}: {source}", path.display())]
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
    let io_error = |source| CatalogError::Io {
        path: path.to_path_buf(),
        source,
    };
    let file = File::open(path).map_err(io_error)?;
    let mut elements: Vec<sgp4::Elements> =
        serde_json::from_reader(BufReader::new(file)).map_err(|e| {
            if e.is_io() {
                io_error(e.into())
            } else {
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
            }
        })?;
    let sha256 = sha256_file(path).map_err(|e| match e {
        DataError::Io { source, .. } => io_error(source),
        other => io_error(std::io::Error::other(other.to_string())),
    })?;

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
