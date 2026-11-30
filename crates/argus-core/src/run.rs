//! The records of a finished run, shared by the engine that produces them,
//! the files that store them and the metrics computed from them.

use hifitime::Epoch;

use crate::id::NoradId;
use crate::orbit_class::OrbitClass;
use crate::pass::Pass;
use crate::sensor::SensorId;
use crate::units::{Deg, Km};

/// One object of the run's population.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectRecord {
    /// The object.
    pub norad: NoradId,
    /// Its catalog name, if the catalog gives one.
    pub name: Option<String>,
    /// Its orbit class, from the catalog elements.
    pub class: OrbitClass,
    /// Why the object dropped out of the run (SGP4 rejected its elements,
    /// its integration failed or it re-entered), if it did.
    pub rejected: Option<String>,
}

/// One sensor of the run, in resolved form.
#[derive(Debug, Clone, PartialEq)]
pub struct SensorRecord {
    /// The sensor id.
    pub id: SensorId,
    /// `radar` or `optical`.
    pub kind: String,
    /// Geodetic latitude.
    pub latitude: Deg,
    /// Longitude east.
    pub longitude: Deg,
    /// Height above the ellipsoid.
    pub altitude: Km,
}

/// Everything a run produced.
#[derive(Debug, Clone, PartialEq)]
pub struct RunData {
    /// The start of the simulated period.
    pub start: Epoch,
    /// The end of the simulated period.
    pub end: Epoch,
    /// The population, sorted by NORAD id.
    pub objects: Vec<ObjectRecord>,
    /// The sensors; a pass's [`crate::pass::SensorIndex`] is a position
    /// here.
    pub sensors: Vec<SensorRecord>,
    /// Every pass, sorted by [`Pass::sort_key`].
    pub passes: Vec<Pass>,
}
