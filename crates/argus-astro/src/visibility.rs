//! A fast, allocation-free test of whether a site can see a target.

use argus_core::frame::Itrf;
use argus_core::position::Position;
use argus_core::units::{Deg, Km};
use nalgebra::Vector3;

use crate::{AstroError, Environment, Site};

/// A site reduced to what the visibility test needs, all in ITRF93.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SiteGeometry {
    /// The site position.
    pub position: Position<Itrf>,
    /// The local "up" unit vector, normal to the ellipsoid at the site.
    pub up: Vector3<f64>,
    /// The sine of the minimum elevation.
    pub sin_min_elevation: f64,
    /// The largest range at which the site sees a target (km).
    pub max_range_km: f64,
}

impl SiteGeometry {
    /// Builds the geometry of `site` with an elevation mask and a range limit.
    ///
    /// The position and "up" vector come from
    /// [`Environment::site_itrf`], so [`SiteGeometry::sees`] agrees with
    /// [`Environment::look`].
    ///
    /// # Errors
    ///
    /// [`AstroError::Anise`] if ANISE cannot convert the site coordinates.
    pub fn new(
        env: &Environment,
        site: &Site,
        min_elevation: Deg,
        max_range: Km,
    ) -> Result<Self, AstroError> {
        let (position, up) = env.site_itrf(site)?;
        Ok(Self {
            position,
            up,
            sin_min_elevation: min_elevation.0.to_radians().sin(),
            max_range_km: max_range.0,
        })
    }

    /// Whether a target at `target` is at or above the
    /// minimum elevation and no farther than the maximum range.
    ///
    /// With ρ the line of sight, the elevation test sin(el) = ρ·up / |ρ| ≥
    /// sin(min) is done on squares, so no square root is taken.
    #[inline]
    #[must_use]
    pub fn sees(&self, target: &Position<Itrf>) -> bool {
        let rho = target.km - self.position.km;
        let rho2 = rho.norm_squared();
        if rho2 > self.max_range_km * self.max_range_km {
            return false;
        }
        let h = rho.dot(&self.up);
        let s = self.sin_min_elevation;
        let bound2 = s * s * rho2;
        if s >= 0.0 {
            h >= 0.0 && h * h >= bound2
        } else {
            h >= 0.0 || h * h <= bound2
        }
    }
}
