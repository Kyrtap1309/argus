//! Point-mass third-body perturbations in Battin's cancellation-free form.

use nalgebra::Vector3;

/// μ of the Sun (km³/s²).
pub(crate) const MU_SUN: f64 = 1.327_124_400_18e11;
/// μ of the Moon (km³/s²).
pub(crate) const MU_MOON: f64 = 4_902.800_066;

/// The perturbing acceleration (km/s²) on a satellite at `r` from a body of
/// gravitational parameter `mu` at `s`, both geocentric.
///
/// The direct form `μ((s − r)/|s − r|³ − s/|s|³)` subtracts two nearly
/// equal terms; Battin (1999, §8.4) rewrites it as
/// `−μ/|s − r|³ (r + F(q) s)` with `q = r·(r − 2s)/s·s` and
/// `F(q) = q (3 + 3q + q²) / (1 + (1 + q)^{3/2})`.
pub(crate) fn third_body(r: &Vector3<f64>, s: &Vector3<f64>, mu: f64) -> Vector3<f64> {
    let q = r.dot(&(r - 2.0 * s)) / s.norm_squared();
    let w = 1.0 + q;
    let battin_f = q * (3.0 + q * (3.0 + q)) / (1.0 + w * w.sqrt());
    let distance = (s - r).norm();
    -mu / (distance * distance * distance) * (r + battin_f * s)
}

#[cfg(test)]
mod tests {
    use approx::assert_relative_eq;

    use super::*;

    #[test]
    fn matches_direct_form() {
        let r: Vector3<f64> = Vector3::new(6800.0, -1200.0, 2500.0);
        let s: Vector3<f64> = Vector3::new(1.2e5, 3.6e5, -4.0e4);
        let d = s - r;
        let direct = MU_MOON * (d / d.norm().powi(3) - s / s.norm().powi(3));
        let battin = third_body(&r, &s, MU_MOON);
        assert_relative_eq!(battin, direct, max_relative = 1e-9);
    }
}
