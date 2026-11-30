//! The field of regard and the geometric visibility test shared by all
//! sensors.

use argus_astro::{Site, SiteGeometry};
use argus_core::frame::Itrf;
use argus_core::position::Position;
use argus_core::sensor::{SensorId, Station};
use argus_core::units::{Deg, Km};
use nalgebra::Vector3;

use crate::SensorError;

/// The directions a sensor can point at, in local azimuth and elevation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldOfRegard {
    /// A sector of azimuths from north, clockwise from the first bound to
    /// the second, wrapping through north when the first is greater. Both
    /// bounds are within `[0, 360]`; `(0, 360)` and `None` mean all
    /// azimuths.
    pub azimuth: Option<(Deg, Deg)>,
    /// The lowest and highest elevation, each within ±90°.
    pub elevation: (Deg, Deg),
}

impl FieldOfRegard {
    /// The whole sky: every azimuth and elevation.
    pub const ALL_SKY: Self = Self {
        azimuth: None,
        elevation: (Deg(-90.0), Deg(90.0)),
    };
}

impl Default for FieldOfRegard {
    fn default() -> Self {
        Self::ALL_SKY
    }
}

/// An azimuth sector with the local axes needed to measure azimuth.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sector {
    east: Vector3<f64>,
    north: Vector3<f64>,
    /// The first bound (deg).
    start: f64,
    /// The clockwise width from `start` (deg), within `[0, 360)`.
    width: f64,
}

impl Sector {
    /// Whether the line of sight `rho` lies within the sector.
    #[inline]
    fn contains(&self, rho: &Vector3<f64>) -> bool {
        let az = rho.dot(&self.east).atan2(rho.dot(&self.north)).to_degrees();
        (az - self.start).rem_euclid(360.0) <= self.width
    }
}

/// The sensor parameters common to all kinds, validated, with the
/// precomputed geometry of the visibility test.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Geometry {
    pub(crate) id: SensorId,
    pub(crate) site: Site,
    pub(crate) station: Station,
    pub(crate) min_elevation: Deg,
    pub(crate) max_range: Km,
    pub(crate) field: FieldOfRegard,
    /// The range and the effective lower elevation limit.
    kernel: SiteGeometry,
    /// The sine of the upper elevation limit; `None` if it is 90°.
    sin_max_elevation: Option<f64>,
    sector: Option<Sector>,
}

impl Geometry {
    /// Validates the parameters and precomputes the test.
    pub(crate) fn new(
        id: SensorId,
        site: Site,
        station: Station,
        min_elevation: Deg,
        max_range: Km,
        field: FieldOfRegard,
    ) -> Result<Self, SensorError> {
        let invalid = |message: String| {
            Err(SensorError::InvalidParameter {
                sensor: id.clone(),
                message,
            })
        };
        if !(-5.0..=90.0).contains(&min_elevation.0) {
            return invalid(format!(
                "minimum elevation {} deg is not within -5 to 90",
                min_elevation.0
            ));
        }
        if max_range.0.is_nan() || max_range.0 <= 0.0 {
            return invalid(format!("maximum range {} km is not positive", max_range.0));
        }
        let (low, high) = (field.elevation.0.0, field.elevation.1.0);
        if !(-90.0..=90.0).contains(&low) || !(-90.0..=90.0).contains(&high) {
            return invalid(format!(
                "field-of-regard elevation ({low}, {high}) deg is not within ±90"
            ));
        }
        let lower = min_elevation.0.max(low);
        if lower > high {
            return invalid(format!(
                "elevation band from {lower} to {high} deg is empty \
                 (minimum elevation {}, field of regard ({low}, {high}))",
                min_elevation.0
            ));
        }
        let sector = match field.azimuth {
            None => None,
            Some((Deg(a), Deg(b))) => {
                if !(0.0..=360.0).contains(&a) || !(0.0..=360.0).contains(&b) {
                    return invalid(format!(
                        "field-of-regard azimuth ({a}, {b}) deg is not within 0 to 360"
                    ));
                }
                if b - a >= 360.0 {
                    None
                } else {
                    let lambda = site.longitude().0.to_radians();
                    let east = Vector3::new(-lambda.sin(), lambda.cos(), 0.0);
                    Some(Sector {
                        east,
                        north: station.up.cross(&east),
                        start: a,
                        width: (b - a).rem_euclid(360.0),
                    })
                }
            }
        };
        let kernel = SiteGeometry {
            position: station.position,
            up: station.up,
            sin_min_elevation: lower.to_radians().sin(),
            max_range_km: max_range.0,
        };
        Ok(Self {
            id,
            site,
            station,
            min_elevation,
            max_range,
            field,
            kernel,
            sin_max_elevation: (high < 90.0).then(|| high.to_radians().sin()),
            sector,
        })
    }

    /// The elevation below which nothing is seen: the mask or the field's
    /// lower bound, whichever is higher.
    pub(crate) fn lower_elevation(&self) -> Deg {
        Deg(self.min_elevation.0.max(self.field.elevation.0.0))
    }

    /// Whether `target` is within range, the elevation band and the
    /// azimuth sector.
    #[inline]
    pub(crate) fn sees(&self, target: &Position<Itrf>) -> bool {
        if !self.kernel.sees(target) {
            return false;
        }
        let rho = target.km - self.station.position.km;
        if let Some(s) = self.sin_max_elevation
            && !at_or_below(rho.dot(&self.station.up), rho.norm_squared(), s)
        {
            return false;
        }
        self.sector.is_none_or(|sector| sector.contains(&rho))
    }
}

/// Whether the elevation with sine `h / √rho2` is at or below the one with
/// sine `s`, on squares as in [`SiteGeometry::sees`].
#[inline]
pub(crate) fn at_or_below(h: f64, rho2: f64, s: f64) -> bool {
    let bound2 = s * s * rho2;
    if s >= 0.0 {
        h <= 0.0 || h * h <= bound2
    } else {
        h <= 0.0 && h * h >= bound2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_or_below_matches_the_angles() {
        for el in (-89..=89).map(f64::from) {
            let (h, rho2) = (el.to_radians().sin(), 1.0);
            for limit in [-60.0, -12.0, -0.5, 0.0, 0.5, 30.0, 85.0_f64] {
                if (el - limit).abs() > 1e-9 {
                    assert_eq!(
                        at_or_below(h * 3.0, rho2 * 9.0, limit.to_radians().sin()),
                        el <= limit,
                        "el {el}, limit {limit}"
                    );
                }
            }
        }
    }
}
