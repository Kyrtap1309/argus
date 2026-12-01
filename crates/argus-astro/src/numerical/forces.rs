//! The force models of the truth propagator. Everything here works in km,
//! km/s and km/s², in one inertial frame (GCRF).

use nalgebra::Vector3;

use super::body::Body;
use super::density::density;
use super::third_body::{MU_MOON, MU_SUN, third_body};

/// The Earth's gravitational parameter (km³/s²), shared with the orbit
/// classification.
pub(crate) const MU_EARTH: f64 = argus_core::orbit_class::MU_EARTH_KM3_S2;
/// The Earth's equatorial radius (km), shared with the orbit
/// classification.
pub(crate) const EARTH_RADIUS_KM: f64 = argus_core::orbit_class::EARTH_EQUATORIAL_RADIUS_KM;
/// The flattening of the WGS-84 ellipsoid.
pub(crate) const EARTH_FLATTENING: f64 = 1.0 / 298.257_223_563;
/// The Earth's rotation rate (rad/s).
const EARTH_ROTATION_RAD_S: f64 = 7.292_115_146_7e-5;
/// Solar radiation pressure at 1 AU (N/m²).
const SOLAR_PRESSURE_N_M2: f64 = 4.56e-6;
/// The astronomical unit (km).
const AU_KM: f64 = 1.495_978_707e8;
/// Unnormalised zonal coefficients J2..J6; index n − 2.
const J: [f64; 5] = [
    1.082_626_68e-3,
    -2.532_656_49e-6,
    -1.619_621_59e-6,
    -2.272_960_83e-7,
    5.406_812_39e-7,
];
/// The zonal harmonics included, up to which degree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zonal {
    /// No zonal terms.
    None,
    /// J2.
    J2,
    /// J2 and J3.
    J3,
    /// J2 to J4.
    J4,
    /// J2 to J5.
    J5,
    /// J2 to J6.
    J6,
}

impl Zonal {
    /// The highest degree included, 0 for none.
    #[must_use]
    pub const fn degree(self) -> u8 {
        match self {
            Self::None => 0,
            Self::J2 => 2,
            Self::J3 => 3,
            Self::J4 => 4,
            Self::J5 => 5,
            Self::J6 => 6,
        }
    }
}

/// Which forces act on the satellite beyond the central body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForceModel {
    /// The zonal harmonics.
    pub zonal: Zonal,
    /// Harris-Priester atmospheric drag.
    pub drag: bool,
    /// Sun and Moon point-mass gravity.
    pub third_body: bool,
    /// Cannonball solar radiation pressure with a cylindrical Earth shadow.
    pub srp: bool,
}

impl ForceModel {
    /// J2–J6, drag, Sun and Moon, and solar radiation pressure.
    #[must_use]
    pub fn truth() -> Self {
        Self {
            zonal: Zonal::J6,
            drag: true,
            third_body: true,
            srp: true,
        }
    }

    /// The central body alone.
    #[must_use]
    pub fn two_body() -> Self {
        Self {
            zonal: Zonal::None,
            drag: false,
            third_body: false,
            srp: false,
        }
    }

    /// The central body and J2.
    #[must_use]
    pub fn j2() -> Self {
        Self {
            zonal: Zonal::J2,
            ..Self::two_body()
        }
    }

    /// The total acceleration at position `r` and velocity `v`.
    pub(crate) fn acceleration(
        self,
        env: &EnvSample,
        body: &Body,
        r: &Vector3<f64>,
        v: &Vector3<f64>,
    ) -> Vector3<f64> {
        let r_norm = r.norm();
        let mut a = -MU_EARTH / (r_norm * r_norm * r_norm) * r;
        if self.zonal != Zonal::None {
            a += zonal(r, &env.pole, self.zonal.degree());
        }
        // Drag and radiation pressure share the Sun direction.
        let sun_hat = env.sun_km.normalize();
        if self.drag {
            a += drag(r, v, env, &sun_hat, body.cd_area_mass_m2_kg);
        }
        if self.third_body {
            a += third_body(r, &env.sun_km, MU_SUN) + third_body(r, &env.moon_km, MU_MOON);
        }
        if self.srp {
            a += solar_radiation_pressure(r, &env.sun_km, &sun_hat, body.cr_area_mass_m2_kg);
        }
        a
    }
}

/// The environment at one instant: the Earth's rotation pole (unit vector)
/// and the geocentric Sun and Moon positions (km).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EnvSample {
    pub(crate) pole: Vector3<f64>,
    pub(crate) sun_km: Vector3<f64>,
    pub(crate) moon_km: Vector3<f64>,
}

/// The acceleration of zonal harmonics J2..J`degree` about `pole`.
///
/// With s = r̂·pole, the gradient of `−μ/r Σ Jₙ (R/r)^n Pₙ(s)` is
/// `μ/r² Σ Jₙ (R/r)^n [((n+1) Pₙ + s P′ₙ) r̂ − P′ₙ pole]`.
fn zonal(r: &Vector3<f64>, pole: &Vector3<f64>, degree: u8) -> Vector3<f64> {
    let r2 = r.norm_squared();
    let r_norm = r2.sqrt();
    let r_hat = r / r_norm;
    let s = r_hat.dot(pole);
    let ratio = EARTH_RADIUS_KM / r_norm;

    // Legendre polynomials and their derivatives by recurrence.
    let (mut p_prev, mut p) = (1.0, s);
    let mut dp = 1.0;
    let mut ratio_n = ratio;
    let (mut radial, mut polar) = (0.0, 0.0);
    for (n, j_n) in (2..=degree).zip(J) {
        let nf = f64::from(n);
        let p_next = ((2.0 * nf - 1.0) * s * p - (nf - 1.0) * p_prev) / nf;
        dp = nf * p + s * dp;
        p_prev = p;
        p = p_next;
        ratio_n *= ratio;
        let c = j_n * ratio_n;
        radial += c * ((nf + 1.0) * p + s * dp);
        polar += c * dp;
    }
    MU_EARTH / r2 * (radial * r_hat - polar * pole)
}

/// Drag in an atmosphere co-rotating with the Earth.
fn drag(
    r: &Vector3<f64>,
    v: &Vector3<f64>,
    env: &EnvSample,
    sun_hat: &Vector3<f64>,
    cd_area_mass_m2_kg: f64,
) -> Vector3<f64> {
    let rho_kg_m3 = density(r, sun_hat, &env.pole);
    let v_rel = v - EARTH_ROTATION_RAD_S * env.pole.cross(r);
    // ½ρ(Cd·A/m)|v|v in m/s² is 1e3 times that expression in km units, and
    // the result is converted back by 1e-3: a net factor of 1e3.
    -0.5e3 * rho_kg_m3 * cd_area_mass_m2_kg * v_rel.norm() * v_rel
}

/// Whether a point at `r_km` lies in the Earth's cylindrical shadow from
/// the Sun at `sun_km`: behind the Earth's centre, and closer than the
/// equatorial radius to the Earth–Sun axis.
///
/// Both vectors are relative to the Earth's centre, in any one frame. This
/// is the shadow model of the solar radiation pressure force.
#[must_use]
pub fn in_earth_shadow(r_km: &Vector3<f64>, sun_km: &Vector3<f64>) -> bool {
    in_earth_shadow_unit(r_km, &sun_km.normalize())
}

/// [`in_earth_shadow`] with the Sun direction `sun_hat` already normalised,
/// for callers that test many points against one Sun position.
#[inline]
#[must_use]
pub fn in_earth_shadow_unit(r: &Vector3<f64>, sun_hat: &Vector3<f64>) -> bool {
    let along = r.dot(sun_hat);
    along < 0.0 && (r - along * sun_hat).norm() < EARTH_RADIUS_KM
}

/// Cannonball solar radiation pressure, zero inside the cylindrical shadow.
fn solar_radiation_pressure(
    r: &Vector3<f64>,
    sun_km: &Vector3<f64>,
    sun_hat: &Vector3<f64>,
    cr_area_mass_m2_kg: f64,
) -> Vector3<f64> {
    if in_earth_shadow_unit(r, sun_hat) {
        return Vector3::zeros();
    }
    let from_sun = r - sun_km;
    let d = from_sun.norm();
    let scale = AU_KM / d;
    // N/m² · m²/kg = m/s², then 1e-3 to km/s².
    1e-3 * SOLAR_PRESSURE_N_M2 * cr_area_mass_m2_kg * scale * scale / d * from_sun
}

#[cfg(test)]
mod tests {
    use approx::{assert_abs_diff_eq, assert_relative_eq};

    use super::*;

    /// Central differences of the zonal potential.
    fn zonal_gradient(r: &Vector3<f64>, degree: u8) -> Vector3<f64> {
        let potential = |x: &Vector3<f64>| {
            let rn = x.norm();
            let s = x.z / rn;
            let (mut p_prev, mut p) = (1.0, s);
            let mut sum = 0.0;
            for (n, j_n) in (2..=degree).zip(J) {
                let nf = f64::from(n);
                let p_next = ((2.0 * nf - 1.0) * s * p - (nf - 1.0) * p_prev) / nf;
                p_prev = p;
                p = p_next;
                sum += j_n * (EARTH_RADIUS_KM / rn).powi(i32::from(n)) * p;
            }
            -MU_EARTH / rn * sum
        };
        let h = 1e-3;
        Vector3::from_fn(|i, _| {
            let mut step = Vector3::zeros();
            step[i] = h;
            (potential(&(r + step)) - potential(&(r - step))) / (2.0 * h)
        })
    }

    #[test]
    fn zonal_is_the_gradient_of_the_potential() {
        let r = Vector3::new(4200.0, -3100.0, 4700.0);
        for degree in 2..=6 {
            let got = zonal(&r, &Vector3::z(), degree);
            let want = zonal_gradient(&r, degree);
            assert_relative_eq!(got, want, max_relative = 1e-6);
        }
    }

    #[test]
    fn srp_is_zero_in_shadow_and_points_away_from_the_sun() {
        let sun = Vector3::new(AU_KM, 0.0, 0.0);
        assert_eq!(
            solar_radiation_pressure(
                &Vector3::new(-7000.0, 0.0, 0.0),
                &sun,
                &sun.normalize(),
                0.013
            ),
            Vector3::zeros()
        );
        let lit = solar_radiation_pressure(
            &Vector3::new(0.0, 7000.0, 0.0),
            &sun,
            &sun.normalize(),
            0.013,
        );
        assert!(lit.x < 0.0);
        assert_abs_diff_eq!(lit.norm(), 4.56e-9 * 0.013, epsilon = 1e-14);
    }

    #[test]
    fn shadow_matches_srp() {
        use proptest::prelude::*;
        use proptest::test_runner::{Config, RngSeed, TestRunner};

        // Points anywhere out to GEO, and as many again within 50 km of the
        // shadow cylinder, where an inconsistency between the two would show.
        let direction = (-1.0..1.0_f64, 0.0..std::f64::consts::TAU);
        let strategy = (
            direction.clone(),
            direction,
            prop_oneof![
                (6400.0..45_000.0_f64, Just(None)),
                (
                    6400.0..45_000.0_f64,
                    (EARTH_RADIUS_KM - 50.0..EARTH_RADIUS_KM + 50.0).prop_map(Some)
                ),
            ],
        );
        let unit = |(z, phi): (f64, f64)| {
            let rho = (1.0 - z * z).sqrt();
            Vector3::new(rho * phi.cos(), rho * phi.sin(), z)
        };
        let mut runner = TestRunner::new(Config {
            failure_persistence: None,
            rng_seed: RngSeed::Fixed(7),
            ..Config::with_cases(1000)
        });
        let shadowed = std::cell::Cell::new(0_u32);
        runner
            .run(&strategy, |(sun_dir, point_dir, (radius, off_axis))| {
                let sun_hat = unit(sun_dir);
                let sun = AU_KM * sun_hat;
                let r = match off_axis {
                    // A point behind the Earth at `off_axis` from the axis.
                    Some(d) => {
                        let across = unit(point_dir);
                        let across = (across - across.dot(&sun_hat) * sun_hat).normalize();
                        -radius * sun_hat + d * across
                    }
                    None => radius * unit(point_dir),
                };
                let in_shadow = in_earth_shadow(&r, &sun);
                if in_shadow {
                    shadowed.set(shadowed.get() + 1);
                }
                let srp = solar_radiation_pressure(&r, &sun, &sun_hat, 0.013);
                prop_assert_eq!(in_shadow, srp == Vector3::zeros(), "r {:?}", r);
                Ok(())
            })
            .unwrap();
        assert!(shadowed.get() > 100, "only {} shadowed", shadowed.get());
    }

    #[test]
    fn shadow_is_a_cylinder_behind_the_earth() {
        let sun = Vector3::new(AU_KM, 0.0, 0.0);
        assert!(in_earth_shadow(&Vector3::new(-7000.0, 6000.0, 0.0), &sun));
        assert!(!in_earth_shadow(&Vector3::new(-7000.0, 6500.0, 0.0), &sun));
        assert!(!in_earth_shadow(&Vector3::new(7000.0, 0.0, 0.0), &sun));
        assert!(in_earth_shadow(&Vector3::new(-42_164.0, 0.0, 6000.0), &sun));
    }
}
