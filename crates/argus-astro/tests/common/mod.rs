//! Shared helpers for tests that need downloaded data.

use argus_astro::Environment;
use argus_io::data::{Manifest, locate, resolve_dir};

/// Loads the [`Environment`] from the resolved data directory.
///
/// Returns `None` after printing `skipping: <reason>` if the data is missing,
/// unless `ARGUS_REQUIRE_DATA=1`, in which case it panics.
pub fn environment() -> Option<Environment> {
    let files = resolve_dir(None).and_then(|dir| locate(&dir, &Manifest::bundled()));
    match files {
        Ok(files) => match Environment::load(&files.de440s, &files.pck, &files.earth_orientation) {
            Ok(env) => Some(env),
            Err(e) => panic!("data files present but failed to load: {e}"),
        },
        Err(e) if std::env::var_os("ARGUS_REQUIRE_DATA").is_some_and(|v| v == "1") => {
            panic!("ARGUS_REQUIRE_DATA=1 but data is missing: {e}")
        }
        Err(e) => {
            println!("skipping: {e}");
            None
        }
    }
}
