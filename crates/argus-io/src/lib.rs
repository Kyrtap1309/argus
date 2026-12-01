//! The file layer: OMM catalogs, the data directory (fetching, snapshots and
//! verification), scenario files, run directories and their reports.

// Libraries report through return values; only the binaries print.
#![warn(clippy::print_stdout, clippy::print_stderr)]

pub mod catalog;
pub mod data;
pub mod report;
pub mod run;
pub mod scenario;
#[cfg(feature = "test-support")]
pub mod test_support;
pub mod time;
