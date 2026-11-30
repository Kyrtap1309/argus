//! OMM catalogs and the data directory: fetching, snapshots and verification.

// Libraries report through return values; only the binaries print.
#![warn(clippy::print_stdout, clippy::print_stderr)]

pub mod catalog;
pub mod data;
#[cfg(feature = "test-support")]
pub mod test_support;
