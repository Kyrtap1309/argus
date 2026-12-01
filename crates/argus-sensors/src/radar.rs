//! A radar: geometric visibility at any time of day.

use argus_astro::{Environment, Site};
use argus_core::frame::Itrf;
use argus_core::position::Position;
use argus_core::scenario::{SensorKind, SensorLimits};
use argus_core::sensor::{Sensor, SensorId, Sky, Station};
use argus_core::units::Deg;

use crate::SensorError;
use crate::fov::{Geometry, lower_elevation};

/// A radar that sees every target within its range, elevation band and
/// azimuth sector.
#[derive(Debug, Clone, PartialEq)]
pub struct Radar {
    geometry: Geometry,
}

impl Radar {
    /// A radar at `site`, with the station position from
    /// [`Environment::site_itrf`] so its elevations agree with
    /// [`Environment::look`].
    ///
    /// # Errors
    ///
    /// [`SensorError::InvalidParameter`] as for [`Radar::with_station`], or
    /// [`SensorError::Astro`] if the station position cannot be computed.
    pub fn new(
        env: &Environment,
        id: SensorId,
        site: Site,
        limits: SensorLimits,
    ) -> Result<Self, SensorError> {
        let (position, up) = env.site_itrf(&site)?;
        Self::with_station(id, site, Station { position, up }, limits)
    }

    /// A radar at a precomputed `station`, which must be the position and
    /// local vertical of `site`; azimuths are measured from the site's
    /// longitude.
    ///
    /// # Errors
    ///
    /// [`SensorError::InvalidParameter`] if `limits` fail
    /// [`SensorLimits::validate`] or give a Sun limit, which only optical
    /// sensors have.
    pub fn with_station(
        id: SensorId,
        site: Site,
        station: Station,
        limits: SensorLimits,
    ) -> Result<Self, SensorError> {
        Geometry::new(SensorKind::Radar, id, site, station, limits)
            .map(|geometry| Self { geometry })
    }

    /// The site.
    #[must_use]
    pub fn site(&self) -> &Site {
        &self.geometry.site
    }

    /// The limits, as given.
    #[must_use]
    pub fn limits(&self) -> &SensorLimits {
        &self.geometry.limits
    }
}

impl Sensor for Radar {
    fn id(&self) -> &SensorId {
        &self.geometry.id
    }

    fn station(&self) -> &Station {
        &self.geometry.station
    }

    /// The higher of the horizon mask and the band's lower bound.
    fn min_elevation(&self) -> Deg {
        lower_elevation(&self.geometry.limits)
    }

    #[inline]
    fn sees(&self, target: &Position<Itrf>, _sky: &Sky) -> bool {
        self.geometry.sees(target)
    }
}
