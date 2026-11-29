//! Ground sites and the look angles from them to a target.

use argus_core::units::{Deg, Km, KmPerS};

/// A ground site on the Earth's reference ellipsoid.
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    /// A human-readable name.
    pub name: String,
    /// Geodetic latitude, positive north.
    pub latitude: Deg,
    /// Longitude, positive east.
    pub longitude: Deg,
    /// Height above the ellipsoid.
    pub altitude: Km,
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
