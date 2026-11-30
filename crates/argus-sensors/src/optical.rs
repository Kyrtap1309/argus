//! An optical sensor: geometric visibility of a sunlit target from a dark
//! site.

use argus_astro::{Environment, Site, in_earth_shadow_unit};
use argus_core::frame::Itrf;
use argus_core::position::Position;
use argus_core::sensor::{Sensor, SensorId, Sky, Station};
use argus_core::units::{Deg, Km};

use crate::SensorError;
use crate::fov::{FieldOfRegard, Geometry, at_or_below};

/// A telescope that sees a target within its range and field of regard when
/// the site is dark and the target is outside the Earth's shadow.
#[derive(Debug, Clone, PartialEq)]
pub struct Optical {
    geometry: Geometry,
    sun_elevation_max: Deg,
    sin_sun_elevation_max: f64,
}

impl Optical {
    /// The default darkness limit: the end of nautical twilight, the Sun
    /// 12° below the horizon.
    pub const DEFAULT_SUN_ELEVATION_MAX: Deg = Deg(-12.0);

    /// An optical sensor at `site`, with the station position from
    /// [`Environment::site_itrf`]. It observes while the Sun's elevation at
    /// the site is at most `sun_elevation_max`.
    ///
    /// # Errors
    ///
    /// As for [`Optical::with_station`], or [`SensorError::Astro`] if the
    /// station position cannot be computed.
    pub fn new(
        env: &Environment,
        id: SensorId,
        site: Site,
        min_elevation: Deg,
        max_range: Km,
        field: FieldOfRegard,
        sun_elevation_max: Deg,
    ) -> Result<Self, SensorError> {
        let (position, up) = env.site_itrf(&site)?;
        Self::with_station(
            id,
            site,
            Station { position, up },
            min_elevation,
            max_range,
            field,
            sun_elevation_max,
        )
    }

    /// An optical sensor at a precomputed `station`, which must be the
    /// position and local vertical of `site`.
    ///
    /// # Errors
    ///
    /// [`SensorError::InvalidParameter`] for the reasons of
    /// [`crate::Radar::with_station`], or if `sun_elevation_max` is not
    /// within ±90°.
    pub fn with_station(
        id: SensorId,
        site: Site,
        station: Station,
        min_elevation: Deg,
        max_range: Km,
        field: FieldOfRegard,
        sun_elevation_max: Deg,
    ) -> Result<Self, SensorError> {
        if !(-90.0..=90.0).contains(&sun_elevation_max.0) {
            return Err(SensorError::InvalidParameter {
                sensor: id,
                message: format!(
                    "maximum Sun elevation {} deg is not within ±90",
                    sun_elevation_max.0
                ),
            });
        }
        let geometry = Geometry::new(id, site, station, min_elevation, max_range, field)?;
        Ok(Self {
            geometry,
            sun_elevation_max,
            sin_sun_elevation_max: sun_elevation_max.0.to_radians().sin(),
        })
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

    /// The highest Sun elevation at the site at which the sensor observes.
    #[must_use]
    pub fn sun_elevation_max(&self) -> Deg {
        self.sun_elevation_max
    }

    /// Whether the Sun at `sun_km` (ITRF93) is low enough at the site.
    #[inline]
    fn site_is_dark(&self, sun_km: &nalgebra::Vector3<f64>) -> bool {
        let station = &self.geometry.station;
        let to_sun = sun_km - station.position.km;
        at_or_below(
            to_sun.dot(&station.up),
            to_sun.norm_squared(),
            self.sin_sun_elevation_max,
        )
    }
}

impl Sensor for Optical {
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

    /// Darkness depends only on the sensor and the time, and fails for
    /// about half of all samples, so it is tested first; `sky.sun_unit`
    /// saves normalising the Sun direction for every target.
    #[inline]
    fn sees(&self, target: &Position<Itrf>, sky: &Sky) -> bool {
        self.site_is_dark(&sky.sun_itrf_km)
            && self.geometry.sees(target)
            && !in_earth_shadow_unit(&target.km, &sky.sun_unit)
    }
}
