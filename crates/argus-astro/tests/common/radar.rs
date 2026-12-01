//! A radar for the astro tests and benches: a [`SiteGeometry`] behind the
//! [`Sensor`] trait. Astro cannot depend on `argus-sensors`, which depends
//! on astro, so the tests carry this minimal implementation instead.

use argus_astro::SiteGeometry;
use argus_core::frame::Itrf;
use argus_core::position::Position;
use argus_core::sensor::{Sensor, SensorId, Sky, Station};
use argus_core::units::Deg;

/// A sensor that sees what its [`SiteGeometry`] sees, at any time of day.
#[derive(Debug, Clone)]
pub(crate) struct TestRadar {
    id: SensorId,
    station: Station,
    geometry: SiteGeometry,
}

impl TestRadar {
    /// A radar named `name` with the mask and range of `geometry`.
    pub(crate) fn new(name: &str, geometry: SiteGeometry) -> Self {
        Self {
            id: SensorId(name.to_owned()),
            station: Station {
                position: geometry.position,
                up: geometry.up,
            },
            geometry,
        }
    }
}

impl Sensor for TestRadar {
    fn id(&self) -> &SensorId {
        &self.id
    }

    fn station(&self) -> &Station {
        &self.station
    }

    fn min_elevation(&self) -> Deg {
        Deg(self.geometry.sin_min_elevation.asin().to_degrees())
    }

    fn sees(&self, target: &Position<Itrf>, _sky: &Sky) -> bool {
        self.geometry.sees(target)
    }
}
