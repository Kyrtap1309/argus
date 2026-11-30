//! Shared helpers for tests that need downloaded data.

use argus_astro::Environment;

/// Loads the [`Environment`] from the resolved data directory.
///
/// Returns `None` after printing `skipping: <reason>` if the data is missing,
/// unless `ARGUS_REQUIRE_DATA=1`, in which case it panics (see
/// [`argus_io::test_support::data_files`]).
pub(crate) fn environment() -> Option<Environment> {
    let (_, files) = argus_io::test_support::data_files()?;
    match Environment::load(&files.de440s, &files.pck, &files.earth_orientation) {
        Ok(env) => Some(env),
        Err(e) => panic!("data files present but failed to load: {e}"),
    }
}
