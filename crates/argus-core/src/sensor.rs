//! The sensor abstraction: where a sensor stands and what it can see.

use std::fmt;

use nalgebra::Vector3;

use crate::frame::Itrf;
use crate::position::Position;
use crate::units::{Deg, Rad};

/// A sensor's name, unique within a run.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SensorId(pub String);

impl fmt::Display for SensorId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where a ground sensor stands, in ITRF93.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Station {
    /// The station position.
    pub position: Position<Itrf>,
    /// The local "up" unit vector, normal to the ellipsoid at the station.
    pub up: Vector3<f64>,
}

/// What every sensor may need at one instant, besides the target.
///
/// Build it with [`Sky::new`], so the derived fields match the Sun
/// position. The pass finder builds one per sample time and shares it
/// between all objects and sensors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    /// The Sun's position relative to the Earth's centre, in ITRF93 (km).
    pub sun_itrf_km: Vector3<f64>,
    /// `sun_itrf_km` normalised: the direction of the Sun.
    pub sun_unit: Vector3<f64>,
}

impl Sky {
    /// The sky with the Sun at `sun_itrf_km` (ITRF93, km from the Earth's
    /// centre).
    #[must_use]
    pub fn new(sun_itrf_km: Vector3<f64>) -> Self {
        Self {
            sun_itrf_km,
            sun_unit: sun_itrf_km.normalize(),
        }
    }
}

/// A sensor that decides, from geometry alone, whether it sees a target.
///
/// The pass finder calls [`Sensor::sees`] once per object, sensor and
/// sample, so implementations should be allocation-free.
pub trait Sensor: Send + Sync {
    /// The sensor's name.
    fn id(&self) -> &SensorId;

    /// Where the sensor stands.
    fn station(&self) -> &Station;

    /// The elevation below which the sensor never sees a target.
    fn min_elevation(&self) -> Deg;

    /// Whether the sensor sees a target at `target` under `sky`.
    fn sees(&self, target: &Position<Itrf>, sky: &Sky) -> bool;
}

/// The elevation of `target` above the local horizontal at `station`.
///
/// NaN if the target is at the station.
#[must_use]
pub fn elevation(station: &Station, target: &Position<Itrf>) -> Rad {
    let rho = target.km - station.position.km;
    Rad((rho.dot(&station.up) / rho.norm()).asin())
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;

    use super::*;

    fn station() -> Station {
        Station {
            position: Position::new(Vector3::new(6378.0, 0.0, 0.0)),
            up: Vector3::x(),
        }
    }

    #[test]
    fn sky_holds_the_sun_direction() {
        let sky = Sky::new(Vector3::new(0.0, 3.0, 4.0));
        assert_eq!(sky.sun_itrf_km, Vector3::new(0.0, 3.0, 4.0));
        assert_abs_diff_eq!(sky.sun_unit, Vector3::new(0.0, 0.6, 0.8));
    }

    #[test]
    fn sensor_id_displays_its_name() {
        assert_eq!(SensorId("FPS-85".to_owned()).to_string(), "FPS-85");
    }

    #[test]
    fn elevation_of_overhead_horizontal_and_slant_targets() {
        let s = station();
        let at = |x: f64, y: f64| Position::new(Vector3::new(6378.0 + x, y, 0.0));
        assert_abs_diff_eq!(
            elevation(&s, &at(500.0, 0.0)).0,
            std::f64::consts::FRAC_PI_2
        );
        assert_abs_diff_eq!(elevation(&s, &at(0.0, 500.0)).0, 0.0);
        assert_abs_diff_eq!(
            elevation(&s, &at(500.0, 500.0)).0,
            std::f64::consts::FRAC_PI_4,
            epsilon = 1e-12
        );
        assert_abs_diff_eq!(
            elevation(&s, &at(-500.0, 500.0)).0,
            -std::f64::consts::FRAC_PI_4,
            epsilon = 1e-12
        );
    }
}
