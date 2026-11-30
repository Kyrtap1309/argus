//! Ground sites and the look angles from them to a target.

use argus_core::units::{Deg, Km, KmPerS};

use crate::AstroError;

/// A ground site on the Earth's reference ellipsoid.
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    name: String,
    latitude: Deg,
    longitude: Deg,
    altitude: Km,
}

impl Site {
    /// A site at geodetic `latitude` (positive north), `longitude` (positive
    /// east) and `altitude` above the ellipsoid.
    ///
    /// # Errors
    ///
    /// [`AstroError::InvalidInput`] unless the latitude is within ±90°, the
    /// longitude within −180° to 360° and the altitude finite.
    pub fn new(
        name: impl Into<String>,
        latitude: Deg,
        longitude: Deg,
        altitude: Km,
    ) -> Result<Self, AstroError> {
        let invalid = |message: String| Err(AstroError::InvalidInput { message });
        if !(-90.0..=90.0).contains(&latitude.0) {
            return invalid(format!(
                "site latitude {} deg is not within ±90",
                latitude.0
            ));
        }
        if !(-180.0..=360.0).contains(&longitude.0) {
            return invalid(format!(
                "site longitude {} deg is not within -180 to 360",
                longitude.0
            ));
        }
        if !altitude.0.is_finite() {
            return invalid(format!("site altitude {} km is not finite", altitude.0));
        }
        Ok(Self {
            name: name.into(),
            latitude,
            longitude,
            altitude,
        })
    }

    /// A human-readable name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Geodetic latitude, positive north.
    #[must_use]
    pub const fn latitude(&self) -> Deg {
        self.latitude
    }

    /// Longitude, positive east.
    #[must_use]
    pub const fn longitude(&self) -> Deg {
        self.longitude
    }

    /// Height above the ellipsoid.
    #[must_use]
    pub const fn altitude(&self) -> Km {
        self.altitude
    }
}

/// Look angles from a site to a target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// Azimuth from north, clockwise, in `[0, 360)`.
    pub azimuth: Deg,
    /// Elevation above the local horizontal.
    pub elevation: Deg,
    /// Distance from the site to the target.
    pub range: Km,
    /// Rate of change of `range`; positive when receding.
    pub range_rate: KmPerS,
}
