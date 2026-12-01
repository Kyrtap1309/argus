//! A radar: geometric visibility at any time of day.

use argus_astro::{Environment, Site};
use argus_core::frame::Itrf;
use argus_core::position::Position;
use argus_core::sensor::{Sensor, SensorId, Sky, Station};
use argus_core::units::{Deg, Km};

use crate::SensorError;
use crate::fov::{FieldOfRegard, Geometry};

/// A radar that sees every target within its range and field of regard.
#[derive(Debug, Clone, PartialEq)]
pub struct Radar {
    geometry: Geometry,
}

impl Radar {
    /// A radar at `site`, with the station position from
    /// [`Environment::site_itrf`] so its elevations agree with
    /// [`Environment::look`].
    ///
    /// `min_elevation` is the horizon mask; [`crate::NO_RANGE_LIMIT`] means
    /// no range limit.
    ///
    /// # Errors
    ///
    /// [`SensorError::InvalidParameter`] as for [`Radar::with_station`], or
    /// [`SensorError::Astro`] if the station position cannot be computed.
    pub fn new(
        env: &Environment,
        id: SensorId,
        site: Site,
        min_elevation: Deg,
        max_range: Km,
        field: FieldOfRegard,
    ) -> Result<Self, SensorError> {
        let (position, up) = env.site_itrf(&site)?;
        Self::with_station(
            id,
            site,
            Station { position, up },
            min_elevation,
            max_range,
            field,
        )
    }

    /// A radar at a precomputed `station`, which must be the position and
    /// local vertical of `site`; azimuths are measured from the site's
    /// longitude.
    ///
    /// # Errors
    ///
    /// [`SensorError::InvalidParameter`] if a value is not finite (other
    /// than [`crate::NO_RANGE_LIMIT`]), the minimum elevation is not within
    /// −5° to 90°, the range is not positive, the field of regard's bounds
    /// are out of range, the azimuth sector has zero width, or no elevation
    /// is left between the higher of the mask and the field's lower bound
    /// and the field's upper bound: the checks of
    /// [`argus_core::scenario::SensorLimits::validate`].
    pub fn with_station(
        id: SensorId,
        site: Site,
        station: Station,
        min_elevation: Deg,
        max_range: Km,
        field: FieldOfRegard,
    ) -> Result<Self, SensorError> {
        Geometry::new(id, site, station, min_elevation, max_range, field, None)
            .map(|geometry| Self { geometry })
    }

    /// The site.
    #[must_use]
    pub fn site(&self) -> &Site {
        &self.geometry.site
    }

    /// The horizon mask, as given.
    #[must_use]
    pub fn elevation_mask(&self) -> Deg {
        self.geometry.min_elevation
    }

    /// The maximum range.
    #[must_use]
    pub fn max_range(&self) -> Km {
        self.geometry.max_range
    }

    /// The field of regard.
    #[must_use]
    pub fn field(&self) -> &FieldOfRegard {
        &self.geometry.field
    }
}

impl Sensor for Radar {
    fn id(&self) -> &SensorId {
        &self.geometry.id
    }

    fn station(&self) -> &Station {
        &self.geometry.station
    }

    /// The higher of the horizon mask and the field's lower bound.
    fn min_elevation(&self) -> Deg {
        self.geometry.lower_elevation()
    }

    #[inline]
    fn sees(&self, target: &Position<Itrf>, _sky: &Sky) -> bool {
        self.geometry.sees(target)
    }
}
