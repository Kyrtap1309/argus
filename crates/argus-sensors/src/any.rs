//! A closed set of sensor kinds, dispatched statically.

use argus_core::frame::Itrf;
use argus_core::position::Position;
use argus_core::scenario::SensorLimits;
use argus_core::sensor::{Sensor, SensorId, Sky, Station};
use argus_core::units::Deg;

use crate::{Optical, Radar};

/// Any sensor of a run. The pass finder is generic over [`Sensor`]; a
/// `&[AnySensor]` lets it mix kinds without dynamic dispatch.
#[derive(Debug, Clone, PartialEq)]
pub enum AnySensor {
    /// A radar.
    Radar(Radar),
    /// An optical sensor.
    Optical(Optical),
}

impl AnySensor {
    /// The limits, as [`Radar::limits`] and [`Optical::limits`] give them.
    #[must_use]
    pub fn limits(&self) -> &SensorLimits {
        match self {
            Self::Radar(s) => s.limits(),
            Self::Optical(s) => s.limits(),
        }
    }
}

impl Sensor for AnySensor {
    fn id(&self) -> &SensorId {
        match self {
            Self::Radar(s) => s.id(),
            Self::Optical(s) => s.id(),
        }
    }

    fn station(&self) -> &Station {
        match self {
            Self::Radar(s) => s.station(),
            Self::Optical(s) => s.station(),
        }
    }

    fn min_elevation(&self) -> Deg {
        match self {
            Self::Radar(s) => s.min_elevation(),
            Self::Optical(s) => s.min_elevation(),
        }
    }

    #[inline]
    fn sees(&self, target: &Position<Itrf>, sky: &Sky) -> bool {
        match self {
            Self::Radar(s) => s.sees(target, sky),
            Self::Optical(s) => s.sees(target, sky),
        }
    }
}
