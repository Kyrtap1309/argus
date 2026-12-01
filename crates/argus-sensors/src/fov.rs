//! The geometric visibility test shared by all sensors: range, elevation
//! band and azimuth sector.

use argus_astro::{Site, SiteGeometry};
use argus_core::frame::Itrf;
use argus_core::position::Position;
use argus_core::scenario::{SensorKind, SensorLimits, SensorSpecProblem};
use argus_core::sensor::{SensorId, Station};
use argus_core::units::Deg;
use nalgebra::Vector3;

use crate::SensorError;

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
    pub(crate) limits: SensorLimits,
    /// The range and the effective lower elevation limit.
    kernel: SiteGeometry,
    /// The sine of the upper elevation limit; `None` if it is 90°.
    sin_max_elevation: Option<f64>,
    sector: Option<Sector>,
}

impl Geometry {
    /// Validates `limits` with the scenario's checks
    /// ([`SensorLimits::validate`], and no Sun limit on a radar) and
    /// precomputes the test.
    pub(crate) fn new(
        kind: SensorKind,
        id: SensorId,
        site: Site,
        station: Station,
        limits: SensorLimits,
    ) -> Result<Self, SensorError> {
        let mut problems = Vec::new();
        if kind == SensorKind::Radar && limits.sun_elevation_max.is_some() {
            problems.push(SensorSpecProblem::SunElevationOnRadar);
        }
        if let Err(found) = limits.validate() {
            problems.extend(found);
        }
        if !problems.is_empty() {
            return Err(SensorError::InvalidParameter {
                sensor: id,
                problems,
            });
        }
        let high = limits.elevation.map_or(90.0, |(_, high)| high.0);
        let sector = match limits.azimuth {
            None => None,
            Some((Deg(a), Deg(b))) => {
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
            sin_min_elevation: lower_elevation(&limits).0.to_radians().sin(),
            max_range_km: limits.max_range.map_or(f64::INFINITY, |range| range.0),
        };
        Ok(Self {
            id,
            site,
            station,
            limits,
            kernel,
            sin_max_elevation: (high < 90.0).then(|| high.to_radians().sin()),
            sector,
        })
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

/// The elevation below which nothing is seen: the mask or the band's lower
/// bound, whichever is higher.
pub(crate) fn lower_elevation(limits: &SensorLimits) -> Deg {
    let low = limits.elevation.map_or(-90.0, |(low, _)| low.0);
    Deg(limits.min_elevation.0.max(low))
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
