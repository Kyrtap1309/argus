//! Scenario files, CCSDS, Parquet, replay files, reports and the data manifest.

pub mod catalog;
pub mod data;
#[cfg(feature = "test-support")]
pub mod test_support;
