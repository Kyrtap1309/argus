//! Helpers for tests that need the downloaded data (cargo feature
//! `test-support`, for dev-dependencies only).

use std::path::PathBuf;

use crate::data::{DataFiles, Manifest, locate, pinned, resolve_dir};

/// The frozen Earth-orientation kernel from the manifest. NAIF updates its
/// file in place, so tests use this copy instead of the latest snapshot and
/// their results do not change from one day to the next.
const PINNED_EARTH_ORIENTATION: &str = "earth_000101_270224_261128.bpc";

/// The resolved data directory (`ARGUS_DATA_DIR`, then the platform data
/// directory) and the files located in it with the bundled manifest, with
/// the pinned Earth-orientation kernel in place of the latest snapshot.
///
/// Returns `None` after printing `skipping: <reason>` if the data is
/// missing, unless `ARGUS_REQUIRE_DATA=1`.
///
/// # Panics
///
/// If the data is missing and `ARGUS_REQUIRE_DATA` is set to anything but
/// `0` or the empty string.
#[must_use]
pub fn data_files() -> Option<(PathBuf, DataFiles)> {
    let manifest = Manifest::bundled();
    let found = resolve_dir(None).and_then(|dir| {
        let files = DataFiles {
            earth_orientation: pinned(&dir, &manifest, PINNED_EARTH_ORIENTATION)?,
            ..locate(&dir, &manifest)?
        };
        Ok((dir, files))
    });
    match found {
        Ok(found) => Some(found),
        Err(e)
            if std::env::var_os("ARGUS_REQUIRE_DATA")
                .is_some_and(|v| !v.is_empty() && v != "0") =>
        {
            panic!("ARGUS_REQUIRE_DATA is set but data is missing: {e}")
        }
        Err(e) => {
            #[expect(clippy::print_stdout, reason = "a test reports why it skipped")]
            {
                println!("skipping: {e}");
            }
            None
        }
    }
}
