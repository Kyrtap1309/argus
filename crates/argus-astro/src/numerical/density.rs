//! Harris-Priester atmospheric density (Montenbruck & Gill 2000, §3.5.2,
//! Table 3.8, cosine exponent n = 2).

use std::sync::LazyLock;

use nalgebra::Vector3;

use super::forces::{EARTH_FLATTENING, EARTH_RADIUS_KM};

/// The eastward lag of the diurnal density bulge behind the Sun is 30°;
/// its sine and cosine.
const LAG_SIN: f64 = 0.5;
const LAG_COS: f64 = 0.866_025_403_784_438_6;

/// Table 3.8: altitude (km), minimum and maximum density (kg/m³), for mean
/// solar activity.
const TABLE: [(f64, f64, f64); 50] = [
    (100.0, 4.974e-07, 4.974e-07),
    (120.0, 2.490e-08, 2.490e-08),
    (130.0, 8.377e-09, 8.710e-09),
    (140.0, 3.899e-09, 4.059e-09),
    (150.0, 2.122e-09, 2.215e-09),
    (160.0, 1.263e-09, 1.344e-09),
    (170.0, 8.008e-10, 8.758e-10),
    (180.0, 5.283e-10, 6.010e-10),
    (190.0, 3.617e-10, 4.297e-10),
    (200.0, 2.557e-10, 3.162e-10),
    (210.0, 1.839e-10, 2.396e-10),
    (220.0, 1.341e-10, 1.853e-10),
    (230.0, 9.949e-11, 1.455e-10),
    (240.0, 7.488e-11, 1.157e-10),
    (250.0, 5.709e-11, 9.308e-11),
    (260.0, 4.403e-11, 7.555e-11),
    (270.0, 3.430e-11, 6.182e-11),
    (280.0, 2.697e-11, 5.095e-11),
    (290.0, 2.139e-11, 4.226e-11),
    (300.0, 1.708e-11, 3.526e-11),
    (320.0, 1.099e-11, 2.511e-11),
    (340.0, 7.214e-12, 1.819e-11),
    (360.0, 4.824e-12, 1.337e-11),
    (380.0, 3.274e-12, 9.955e-12),
    (400.0, 2.249e-12, 7.492e-12),
    (420.0, 1.558e-12, 5.684e-12),
    (440.0, 1.091e-12, 4.355e-12),
    (460.0, 7.701e-13, 3.362e-12),
    (480.0, 5.474e-13, 2.612e-12),
    (500.0, 3.916e-13, 2.042e-12),
    (520.0, 2.819e-13, 1.605e-12),
    (540.0, 2.042e-13, 1.267e-12),
    (560.0, 1.488e-13, 1.005e-12),
    (580.0, 1.092e-13, 7.997e-13),
    (600.0, 8.070e-14, 6.390e-13),
    (620.0, 6.012e-14, 5.123e-13),
    (640.0, 4.519e-14, 4.121e-13),
    (660.0, 3.430e-14, 3.325e-13),
    (680.0, 2.632e-14, 2.691e-13),
    (700.0, 2.043e-14, 2.185e-13),
    (720.0, 1.607e-14, 1.779e-13),
    (740.0, 1.281e-14, 1.452e-13),
    (760.0, 1.036e-14, 1.190e-13),
    (780.0, 8.496e-15, 9.776e-14),
    (800.0, 7.069e-15, 8.059e-14),
    (840.0, 4.680e-15, 5.741e-14),
    (880.0, 3.200e-15, 4.210e-14),
    (920.0, 2.210e-15, 3.130e-14),
    (960.0, 1.560e-15, 2.360e-14),
    (1000.0, 1.150e-15, 1.810e-14),
];

/// Harris-Priester density (kg/m³) at `position_km`, given the Sun's
/// position `sun_km` and the Earth's rotation pole `pole` (unit vector), all
/// in the same inertial frame.
///
/// The altitude is the height above the reference ellipsoid to first order
/// in the flattening. Above the table's 1000 km the density is zero, as in
/// Montenbruck & Gill; below 100 km the 100 km density applies (objects that
/// low are rejected by the population anyway).
#[must_use]
pub fn harris_priester(
    position_km: &Vector3<f64>,
    sun_km: &Vector3<f64>,
    pole: &Vector3<f64>,
) -> f64 {
    density(position_km, &sun_km.normalize(), pole)
}

/// [`harris_priester`] with the Sun given as a unit vector `sun_hat`.
pub(crate) fn density(
    position_km: &Vector3<f64>,
    sun_hat: &Vector3<f64>,
    pole: &Vector3<f64>,
) -> f64 {
    let r = position_km.norm();
    let r_hat = position_km / r;
    let sin_lat = r_hat.dot(pole);
    let height = r - EARTH_RADIUS_KM * (1.0 - EARTH_FLATTENING * sin_lat * sin_lat);
    if height > TABLE[TABLE.len() - 1].0 {
        return 0.0;
    }
    let (rho_min, rho_max) = table_densities(height.max(TABLE[0].0));

    // The bulge apex: the Sun direction turned eastward about the pole by
    // the lag, which keeps its declination and adds the lag to its right
    // ascension.
    let s = sun_hat;
    let apex = s * LAG_COS + pole.cross(s) * LAG_SIN + pole * (pole.dot(s) * (1.0 - LAG_COS));
    // cos^n(ψ/2) with n = 2 is (1 + cos ψ) / 2.
    let bulge = f64::midpoint(1.0, r_hat.dot(&apex)).max(0.0);
    rho_min + (rho_max - rho_min) * bulge
}

/// The minimum and maximum densities at `height_km` (within the table),
/// interpolated exponentially between rows.
fn table_densities(height_km: f64) -> (f64, f64) {
    let i = TABLE
        .partition_point(|row| row.0 <= height_km)
        .saturating_sub(1)
        .min(TABLE.len() - 2);
    let (h0, min0, max0) = TABLE[i];
    let h1 = TABLE[i + 1].0;
    let (ln_min, ln_max) = LOG_RATIOS[i];
    let fraction = (height_km - h0) / (h1 - h0);
    (
        min0 * (fraction * ln_min).exp(),
        max0 * (fraction * ln_max).exp(),
    )
}

/// For each table row, `ln` of the next row's densities over its own, so
/// interpolation takes one `exp` instead of a `powf`.
static LOG_RATIOS: LazyLock<[(f64, f64); TABLE.len() - 1]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let (_, min0, max0) = TABLE[i];
        let (_, min1, max1) = TABLE[i + 1];
        ((min1 / min0).ln(), (max1 / max0).ln())
    })
});

#[cfg(test)]
mod tests {
    use approx::assert_relative_eq;

    use super::*;

    #[test]
    fn interpolation_hits_rows_and_stays_between_them() {
        let (lo, hi) = table_densities(400.0);
        assert_relative_eq!(lo, 2.249e-12, max_relative = 1e-12);
        assert_relative_eq!(hi, 7.492e-12, max_relative = 1e-12);
        let (lo, hi) = table_densities(1000.0);
        assert_relative_eq!(lo, 1.150e-15, max_relative = 1e-12);
        assert_relative_eq!(hi, 1.810e-14, max_relative = 1e-12);
        let (lo, _) = table_densities(410.0);
        assert!(lo < 2.249e-12 && lo > 1.558e-12);
    }
}
