//! Helpers for tests that need the downloaded data (cargo feature
//! `test-support`, for dev-dependencies only).

use std::path::PathBuf;

use crate::data::{DataFiles, Manifest, locate, resolve_dir};

/// The resolved data directory (`ARGUS_DATA_DIR`, then the platform data
/// directory) and the files located in it with the bundled manifest.
///
/// Returns `None` after printing `skipping: <reason>` if the data is
/// missing, unless `ARGUS_REQUIRE_DATA=1`.
///
/// # Panics
///
/// If the data is missing and `ARGUS_REQUIRE_DATA=1`.
#[must_use]
pub fn data_files() -> Option<(PathBuf, DataFiles)> {
    let found =
        resolve_dir(None).and_then(|dir| locate(&dir, &Manifest::bundled()).map(|f| (dir, f)));
    match found {
        Ok(found) => Some(found),
        Err(e) if std::env::var_os("ARGUS_REQUIRE_DATA").is_some_and(|v| v == "1") => {
            panic!("ARGUS_REQUIRE_DATA=1 but data is missing: {e}")
        }
        Err(e) => {
            println!("skipping: {e}");
            None
        }
    }
}
