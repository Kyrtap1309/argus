//! Unit newtypes for lengths, speeds, durations and angles.

use std::ops::{Add, Mul, Sub};

/// A length in kilometres.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Km(pub f64);

/// A speed in kilometres per second.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct KmPerS(pub f64);

/// A duration in seconds.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Seconds(pub f64);

/// An angle in degrees.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Deg(pub f64);

/// An angle in radians.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Rad(pub f64);

impl Deg {
    /// Converts this angle to radians.
    #[must_use]
    pub fn to_rad(self) -> Rad {
        Rad(self.0.to_radians())
    }
}

impl Rad {
    /// Converts this angle to degrees.
    #[must_use]
    pub fn to_deg(self) -> Deg {
        Deg(self.0.to_degrees())
    }
}

/// Implements `Add`, `Sub` and `Mul<f64>` for a scalar unit newtype.
macro_rules! impl_linear_ops {
    ($($unit:ident),+ $(,)?) => {$(
        impl Add for $unit {
            type Output = Self;
            fn add(self, rhs: Self) -> Self {
                Self(self.0 + rhs.0)
            }
        }

        impl Sub for $unit {
            type Output = Self;
            fn sub(self, rhs: Self) -> Self {
                Self(self.0 - rhs.0)
            }
        }

        impl Mul<f64> for $unit {
            type Output = Self;
            fn mul(self, rhs: f64) -> Self {
                Self(self.0 * rhs)
            }
        }
    )+};
}

impl_linear_ops!(Km, KmPerS, Seconds);

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;

    use super::*;

    #[test]
    fn deg_rad_round_trip() {
        let rad = Deg(180.0).to_rad();
        assert_abs_diff_eq!(rad.0, std::f64::consts::PI, epsilon = 1e-12);
        assert_abs_diff_eq!(rad.to_deg().0, 180.0, epsilon = 1e-12);
    }

    #[test]
    fn km_arithmetic() {
        assert_eq!(Km(1.5) + Km(2.0), Km(3.5));
        assert_eq!(Km(2.0) * 3.0, Km(6.0));
        assert_eq!(Km(3.5) - Km(1.5), Km(2.0));
        assert_eq!(KmPerS(1.0) + KmPerS(2.0) - KmPerS(0.5), KmPerS(2.5));
        assert_eq!(Seconds(10.0) * 0.5, Seconds(5.0));
    }
}
