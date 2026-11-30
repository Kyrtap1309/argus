//! OMM catalogs and the data directory: fetching, snapshots and verification.

pub mod catalog;
pub mod data;
#[cfg(feature = "test-support")]
pub mod test_support;
