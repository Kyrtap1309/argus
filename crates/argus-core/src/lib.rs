//! Domain types, time and units shared by the Argus crates.

// Libraries report through return values; only the binaries print.
#![warn(clippy::print_stdout, clippy::print_stderr)]

pub mod frame;
pub mod id;
pub mod orbit_class;
pub mod pass;
pub mod position;
pub mod run;
pub mod scenario;
pub mod sensor;
pub mod state;
pub mod units;

pub use hifitime::{Duration, Epoch, HifitimeError, ParsingError};
