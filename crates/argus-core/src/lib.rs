//! Domain types, time and units shared by the Argus crates.

pub mod frame;
pub mod id;
pub mod position;
pub mod state;
pub mod units;

pub use hifitime::{Duration, Epoch};
