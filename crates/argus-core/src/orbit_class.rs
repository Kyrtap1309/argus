//! ESA orbit classes.
//!
//! The classification follows the orbital-regime table of ESA's Space
//! Environment Report (ESA Space Debris Office), as published with
//! Issue 10 (2026) on ESA's DISCOS statistics page
//! (<https://sdup.esoc.esa.int/discosweb/statistics/>). The numeric bounds
//! below were checked against that table in November 2026 and agree with it.
//!
//! The rules are tested in table order and the first match wins. ESA states
//! the bounds as open inequalities without saying which side a boundary
//! value falls on, so Argus fixes that here:
//!
//! - altitude and semi-major-axis bands are half-open, `[low, high)`;
//! - inclination and eccentricity bounds are inclusive, except that IGO
//!   starts just above 25° so that 25° itself stays with GEO and EGO;
//! - "h > x" bounds are strict;
//! - perigee bands that ESA leaves open below start at 0 km here, so an
//!   orbit whose perigee lies below the reference ellipsoid is `UFO`.
//!
//! | class | rule |
//! |---|---|
//! | GEO | `i ∈ [0, 25], h_p ∈ [35 586, 35 986), h_a ∈ [35 586, 35 986)` |
//! | IGO | `a ∈ [37 948, 46 380), e ∈ [0, 0.25], i ∈ (25, 180]` |
//! | EGO | `a ∈ [37 948, 46 380), e ∈ [0, 0.25], i ∈ [0, 25]` |
//! | NSO | `i ∈ [50, 70], h_p ∈ [18 100, 24 300), h_a ∈ [18 100, 24 300)` |
//! | GTO | `i ∈ [0, 90], h_p ∈ [0, 2 000), h_a ∈ [31 570, 40 002)` |
//! | MEO | `h_p ∈ [2 000, 31 570), h_a ∈ [2 000, 31 570)` |
//! | GHO | `h_p ∈ [31 570, 40 002), h_a > 40 002` |
//! | LEO | `h_p ∈ [0, 2 000), h_a ∈ [0, 2 000)` |
//! | HAO | `h_p > 40 002, h_a > 40 002` |
//! | MGO | `h_p ∈ [2 000, 31 570), h_a ∈ [31 570, 40 002)` |
//! | HEO | `h_p ∈ [0, 31 570), h_a > 40 002` |
//! | LMO | `h_p ∈ [0, 2 000), h_a ∈ [2 000, 31 570)` |
//! | ESO | `e ≥ 1` |
//! | UFO | anything else |
//!
//! Altitudes are in km above a sphere of radius
//! [`EARTH_EQUATORIAL_RADIUS_KM`]: `h_p = a(1 − e) − Rₑ` and
//! `h_a = a(1 + e) − Rₑ`. Inclinations are in degrees.

use std::{fmt, str::FromStr};

use crate::units::{Deg, Km};

/// Earth's equatorial radius (WGS 84), in km, used to turn radii into
/// altitudes.
pub const EARTH_EQUATORIAL_RADIUS_KM: f64 = 6378.137;

/// Earth's gravitational parameter, in km³/s².
pub const MU_EARTH_KM3_S2: f64 = 398_600.441_8;

/// Seconds in a day, for converting mean motion to rad/s.
const SECONDS_PER_DAY: f64 = 86_400.0;

/// An orbit class from ESA's Space Environment Report.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OrbitClass {
    /// Geostationary orbit.
    Geo,
    /// Inclined geosynchronous orbit.
    Igo,
    /// Extended geostationary orbit.
    Ego,
    /// Navigation satellites orbit.
    Nso,
    /// GEO transfer orbit.
    Gto,
    /// Medium Earth orbit.
    Meo,
    /// GEO-superGEO crossing orbit.
    Gho,
    /// Low Earth orbit.
    Leo,
    /// High-altitude Earth orbit.
    Hao,
    /// MEO-GEO crossing orbit.
    Mgo,
    /// Highly eccentric Earth orbit.
    Heo,
    /// LEO-MEO crossing orbit.
    Lmo,
    /// Undefined orbit: matches none of the other classes.
    Ufo,
    /// Escape orbit.
    Eso,
}

impl OrbitClass {
    /// Every class, in the order of ESA's report.
    pub const ALL: [OrbitClass; 14] = [
        OrbitClass::Geo,
        OrbitClass::Igo,
        OrbitClass::Ego,
        OrbitClass::Nso,
        OrbitClass::Gto,
        OrbitClass::Meo,
        OrbitClass::Gho,
        OrbitClass::Leo,
        OrbitClass::Hao,
        OrbitClass::Mgo,
        OrbitClass::Heo,
        OrbitClass::Lmo,
        OrbitClass::Ufo,
        OrbitClass::Eso,
    ];

    /// The upper-case ESA abbreviation, such as `"LEO"`.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            OrbitClass::Geo => "GEO",
            OrbitClass::Igo => "IGO",
            OrbitClass::Ego => "EGO",
            OrbitClass::Nso => "NSO",
            OrbitClass::Gto => "GTO",
            OrbitClass::Meo => "MEO",
            OrbitClass::Gho => "GHO",
            OrbitClass::Leo => "LEO",
            OrbitClass::Hao => "HAO",
            OrbitClass::Mgo => "MGO",
            OrbitClass::Heo => "HEO",
            OrbitClass::Lmo => "LMO",
            OrbitClass::Ufo => "UFO",
            OrbitClass::Eso => "ESO",
        }
    }

    /// The class name in words, lower case, such as `"low Earth orbit"`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            OrbitClass::Geo => "geostationary orbit",
            OrbitClass::Igo => "inclined geosynchronous orbit",
            OrbitClass::Ego => "extended geostationary orbit",
            OrbitClass::Nso => "navigation satellites orbit",
            OrbitClass::Gto => "GEO transfer orbit",
            OrbitClass::Meo => "medium Earth orbit",
            OrbitClass::Gho => "GEO-superGEO crossing orbit",
            OrbitClass::Leo => "low Earth orbit",
            OrbitClass::Hao => "high-altitude Earth orbit",
            OrbitClass::Mgo => "MEO-GEO crossing orbit",
            OrbitClass::Heo => "highly eccentric Earth orbit",
            OrbitClass::Lmo => "LEO-MEO crossing orbit",
            OrbitClass::Ufo => "undefined orbit",
            OrbitClass::Eso => "escape orbit",
        }
    }
}

impl fmt::Display for OrbitClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// The error returned when a string is not an ESA orbit-class code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown orbit class `{input}`")]
pub struct ParseOrbitClassError {
    /// The string that failed to parse.
    pub input: String,
}

impl FromStr for OrbitClass {
    type Err = ParseOrbitClassError;

    /// Parses an upper-case ESA code such as `"LEO"`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        OrbitClass::ALL
            .into_iter()
            .find(|class| class.code() == s)
            .ok_or_else(|| ParseOrbitClassError {
                input: s.to_owned(),
            })
    }
}

/// Whether `x` lies in the half-open band `[low, high)`.
fn in_band(x: f64, low: f64, high: f64) -> bool {
    (low..high).contains(&x)
}

/// Whether `x` lies in the closed range `[low, high]`.
fn in_closed(x: f64, low: f64, high: f64) -> bool {
    (low..=high).contains(&x)
}

/// Classifies an orbit by ESA's scheme (see the module docs for the rules).
#[must_use]
pub fn classify(semi_major_axis: Km, eccentricity: f64, inclination: Deg) -> OrbitClass {
    let a = semi_major_axis.0;
    let e = eccentricity;
    let i = inclination.0;
    let h_p = a * (1.0 - e) - EARTH_EQUATORIAL_RADIUS_KM;
    let h_a = a * (1.0 + e) - EARTH_EQUATORIAL_RADIUS_KM;
    classify_with_altitudes(a, e, i, h_p, h_a)
}

/// Applies the rule table to an orbit whose perigee and apogee altitudes
/// (km) are already known. Kept separate from [`classify`] so the band edges
/// can be tested with exact altitudes, free of the rounding in `a ± Rₑ`.
fn classify_with_altitudes(a: f64, e: f64, i: f64, h_p: f64, h_a: f64) -> OrbitClass {
    if in_closed(i, 0.0, 25.0)
        && in_band(h_p, 35_586.0, 35_986.0)
        && in_band(h_a, 35_586.0, 35_986.0)
    {
        OrbitClass::Geo
    } else if in_band(a, 37_948.0, 46_380.0) && in_closed(e, 0.0, 0.25) && i > 25.0 && i <= 180.0 {
        OrbitClass::Igo
    } else if in_band(a, 37_948.0, 46_380.0) && in_closed(e, 0.0, 0.25) && in_closed(i, 0.0, 25.0) {
        OrbitClass::Ego
    } else if in_closed(i, 50.0, 70.0)
        && in_band(h_p, 18_100.0, 24_300.0)
        && in_band(h_a, 18_100.0, 24_300.0)
    {
        OrbitClass::Nso
    } else if in_closed(i, 0.0, 90.0)
        && in_band(h_p, 0.0, 2_000.0)
        && in_band(h_a, 31_570.0, 40_002.0)
    {
        OrbitClass::Gto
    } else if in_band(h_p, 2_000.0, 31_570.0) && in_band(h_a, 2_000.0, 31_570.0) {
        OrbitClass::Meo
    } else if in_band(h_p, 31_570.0, 40_002.0) && h_a > 40_002.0 {
        OrbitClass::Gho
    } else if in_band(h_p, 0.0, 2_000.0) && in_band(h_a, 0.0, 2_000.0) {
        OrbitClass::Leo
    } else if h_p > 40_002.0 && h_a > 40_002.0 {
        OrbitClass::Hao
    } else if in_band(h_p, 2_000.0, 31_570.0) && in_band(h_a, 31_570.0, 40_002.0) {
        OrbitClass::Mgo
    } else if in_band(h_p, 0.0, 31_570.0) && h_a > 40_002.0 {
        OrbitClass::Heo
    } else if in_band(h_p, 0.0, 2_000.0) && in_band(h_a, 2_000.0, 31_570.0) {
        OrbitClass::Lmo
    } else if e >= 1.0 {
        OrbitClass::Eso
    } else {
        OrbitClass::Ufo
    }
}

/// The semi-major axis of a Keplerian orbit with the given mean motion, in
/// revolutions per day, from a = (μ / n²)^(1/3).
#[must_use]
pub fn semi_major_axis_from_mean_motion(rev_per_day: f64) -> Km {
    let n = rev_per_day * std::f64::consts::TAU / SECONDS_PER_DAY;
    Km((MU_EARTH_KM3_S2 / (n * n)).cbrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a circular orbit at the given altitude.
    fn circular(altitude_km: f64) -> Km {
        Km(altitude_km + EARTH_EQUATORIAL_RADIUS_KM)
    }

    #[test]
    fn iss_is_leo() {
        let a = semi_major_axis_from_mean_motion(15.5);
        assert_eq!(classify(a, 0.0005, Deg(51.6)), OrbitClass::Leo);
    }

    #[test]
    fn geo_station_is_geo() {
        let a = semi_major_axis_from_mean_motion(1.0027);
        assert_eq!(classify(a, 0.0002, Deg(0.05)), OrbitClass::Geo);
    }

    #[test]
    fn gps_is_nso() {
        let a = semi_major_axis_from_mean_motion(2.0056);
        assert_eq!(classify(a, 0.01, Deg(55.0)), OrbitClass::Nso);
    }

    #[test]
    fn molniya_below_40002_is_gto() {
        assert_eq!(classify(Km(26_600.0), 0.74, Deg(63.4)), OrbitClass::Gto);
    }

    #[test]
    fn high_apogee_is_heo() {
        assert_eq!(classify(Km(27_000.0), 0.75, Deg(63.4)), OrbitClass::Heo);
    }

    #[test]
    fn bands_are_half_open() {
        assert_eq!(classify(circular(1_999.9), 0.0, Deg(51.6)), OrbitClass::Leo);
        // (2000 + Re) - Re rounds to just below 2000 km, so the exact edge is
        // checked on the rule table itself.
        let a = 2_000.0 + EARTH_EQUATORIAL_RADIUS_KM;
        assert_eq!(
            classify_with_altitudes(a, 0.0, 51.6, 1_999.9, 1_999.9),
            OrbitClass::Leo
        );
        assert_eq!(
            classify_with_altitudes(a, 0.0, 51.6, 2_000.0, 2_000.0),
            OrbitClass::Meo
        );
        assert_eq!(
            classify(circular(2_000.001), 0.0, Deg(51.6)),
            OrbitClass::Meo
        );
    }

    #[test]
    fn inclination_25_stays_with_geo_and_ego() {
        // Exact altitudes, free of the rounding in a ± Rₑ.
        let geo_a = 35_786.0 + EARTH_EQUATORIAL_RADIUS_KM;
        let geo = |i: f64| classify_with_altitudes(geo_a, 0.0, i, 35_786.0, 35_786.0);
        assert_eq!(geo(25.0), OrbitClass::Geo);
        assert_eq!(geo(25.0 + 1e-9), OrbitClass::Igo);
        // Outside the GEO altitude band but in the EGO/IGO semi-major axis band.
        let a = 40_000.0;
        let (h_p, h_a) = (
            a - EARTH_EQUATORIAL_RADIUS_KM,
            a - EARTH_EQUATORIAL_RADIUS_KM,
        );
        let ego = |i: f64| classify_with_altitudes(a, 0.0, i, h_p, h_a);
        assert_eq!(ego(25.0), OrbitClass::Ego);
        assert_eq!(ego(25.0 + 1e-9), OrbitClass::Igo);
        assert_eq!(ego(180.0), OrbitClass::Igo);
    }

    #[test]
    fn eccentricity_025_is_inclusive() {
        let a = 40_000.0;
        let class = |e: f64, i: f64| {
            let h_p = a * (1.0 - e) - EARTH_EQUATORIAL_RADIUS_KM;
            let h_a = a * (1.0 + e) - EARTH_EQUATORIAL_RADIUS_KM;
            classify_with_altitudes(a, e, i, h_p, h_a)
        };
        assert_eq!(class(0.25, 10.0), OrbitClass::Ego);
        assert_eq!(class(0.25, 40.0), OrbitClass::Igo);
        assert_ne!(class(0.25 + 1e-9, 10.0), OrbitClass::Ego);
        assert_ne!(class(0.25 + 1e-9, 40.0), OrbitClass::Igo);
    }

    #[test]
    fn hyperbolic_is_eso() {
        assert_eq!(classify(Km(-10_000.0), 1.5, Deg(30.0)), OrbitClass::Eso);
    }

    #[test]
    fn unknown_code_is_an_error() {
        let err = "leo".parse::<OrbitClass>().unwrap_err();
        assert_eq!(err.to_string(), "unknown orbit class `leo`");
    }

    #[test]
    fn iss_semi_major_axis_is_about_6_790_km() {
        let a = semi_major_axis_from_mean_motion(15.5);
        assert!((a.0 - 6_796.0).abs() < 5.0, "a = {}", a.0);
    }

    #[test]
    fn codes_round_trip() {
        for class in OrbitClass::ALL {
            assert_eq!(class.code().parse::<OrbitClass>().ok(), Some(class));
        }
    }
}
