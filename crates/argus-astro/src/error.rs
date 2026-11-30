//! Errors of the astrodynamics adapters.

use std::path::PathBuf;

use anise::errors::{AlmanacError, PhysicsError};
use anise::naif::daf::DAFError;
use anise::orientations::OrientationError;
use anise::time::TimeScale;
use argus_core::Epoch;
use argus_core::id::NoradId;

/// An error from loading data, transforming states or propagating.
#[derive(Debug, thiserror::Error)]
pub enum AstroError {
    /// A data file could not be loaded.
    ///
    /// The message suggests `argus data verify` and, since a snapshot that
    /// is the newest of its kind is always the one loaded, deleting the
    /// failing file if it is a snapshot.
    #[error(
        "{}: {message}. Run `argus data verify`; if this file is a snapshot, delete it and \
         its `.sha256` file so the previous snapshot is used, or fetch a new one",
        path.display()
    )]
    Data {
        /// The file that failed to load.
        path: PathBuf,
        /// Why it failed.
        message: String,
    },
    /// The requested epoch lies outside the loaded data's coverage.
    #[error("epoch {epoch} is outside the loaded Earth-orientation coverage: {detail}")]
    OutsideCoverage {
        /// The requested epoch (UTC).
        epoch: String,
        /// What the data covers, as reported by ANISE.
        detail: String,
    },
    /// SGP4 rejected an object's elements or failed to propagate them.
    #[error("SGP4 failed for NORAD {norad}: {message}")]
    Sgp4 {
        /// The object.
        norad: NoradId,
        /// Why it failed.
        message: String,
    },
    /// The numerical integrator failed.
    #[error("integration failed: {message}")]
    Integration {
        /// Why it failed.
        message: String,
    },
    /// Any other ANISE error.
    #[error("ANISE: {0}")]
    Anise(String),
}

/// The span of the loaded Earth-orientation data.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Coverage {
    pub(crate) start: Epoch,
    pub(crate) end: Epoch,
}

impl Coverage {
    fn outside(self, epoch: Epoch) -> Option<AstroError> {
        (epoch < self.start || epoch > self.end).then(|| AstroError::OutsideCoverage {
            epoch: utc(epoch),
            detail: format!(
                "the Earth-orientation kernel covers {} to {}",
                utc(self.start),
                utc(self.end)
            ),
        })
    }
}

impl AstroError {
    /// Classifies an ANISE almanac error raised for a request at `epoch`.
    pub(crate) fn from_almanac(err: &AlmanacError, epoch: Epoch, coverage: Coverage) -> Self {
        match err {
            AlmanacError::Orientation { source, .. } => {
                Self::from_orientation(source, epoch, coverage)
            }
            other => Self::Anise(other.to_string()),
        }
    }

    /// Classifies an ANISE orientation error raised for a request at `epoch`.
    ///
    /// When the Earth-orientation kernel misses an epoch, ANISE falls back to
    /// the planetary constants and reports that lookup's failure instead, so
    /// the epoch is also checked against the kernel's span.
    pub(crate) fn from_orientation(
        err: &OrientationError,
        epoch: Epoch,
        coverage: Coverage,
    ) -> Self {
        if let Some(outside) = coverage.outside(epoch) {
            return outside;
        }
        match err {
            OrientationError::BPC { source, .. } if is_coverage(source) => Self::OutsideCoverage {
                epoch: utc(epoch),
                detail: source.to_string(),
            },
            other => Self::Anise(other.to_string()),
        }
    }

    /// Wraps an ANISE physics error.
    pub(crate) fn from_physics(err: &PhysicsError) -> Self {
        Self::Anise(err.to_string())
    }
}

/// `epoch` formatted in UTC.
fn utc(epoch: Epoch) -> String {
    epoch.to_time_scale(TimeScale::UTC).to_string()
}

/// Whether a DAF error means "no data at the requested epoch".
fn is_coverage(err: &DAFError) -> bool {
    matches!(
        err,
        DAFError::SummaryIdAtEpochError { .. }
            | DAFError::SummaryNameAtEpochError { .. }
            | DAFError::InterpolationDataErrorFromId { .. }
            | DAFError::InterpolationDataErrorFromName { .. }
    )
}
