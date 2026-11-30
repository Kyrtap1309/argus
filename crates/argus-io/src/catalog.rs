//! Loading of OMM (CCSDS Orbit Mean-Elements Message) catalogs in JSON.
//!
//! A catalog file is one JSON array of OMM objects, as written by CelesTrak and
//! Space-Track. Numbers may be JSON numbers or strings (Space-Track's style).

use std::fs;
use std::path::{Path, PathBuf};

use crate::data::sha256_bytes;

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

/// The bundled 100-object CelesTrak sample, built into the binary.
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
    parse(SAMPLE, Path::new("assets/catalog/celestrak-sample.json"))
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
