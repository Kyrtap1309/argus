//! Positions and rotations tagged with their reference frames.
//!
//! A rotation from `A` to `B` only applies to positions in `A`:
//!
//! ```compile_fail
//! use argus_core::frame::{Gcrf, Itrf, Teme};
//! use argus_core::position::{Position, Rotation};
//! use nalgebra::{Matrix3, Vector3};
//!
//! let to_itrf = Rotation::<Gcrf, Itrf>::from_matrix(Matrix3::identity());
//! let _ = to_itrf * Position::<Teme>::new(Vector3::zeros());
//! ```

use std::fmt;
use std::marker::PhantomData;
use std::ops::Mul;

use nalgebra::{Matrix3, Vector3};

use crate::frame::Frame;

/// A position in kilometres, expressed in frame `F`.
///
/// The common traits are implemented by hand, as for
/// [`State`](crate::state::State).
pub struct Position<F: Frame> {
    /// The coordinates in kilometres.
    pub km: Vector3<f64>,
    frame: PhantomData<F>,
}

impl<F: Frame> Position<F> {
    /// A position at `km`.
    #[must_use]
    pub const fn new(km: Vector3<f64>) -> Self {
        Self {
            km,
            frame: PhantomData,
        }
    }
}

impl<F: Frame> fmt::Debug for Position<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Position")
            .field("frame", &F::NAME)
            .field("km", &self.km)
            .finish()
    }
}

impl<F: Frame> Clone for Position<F> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<F: Frame> Copy for Position<F> {}

impl<F: Frame> PartialEq for Position<F> {
    fn eq(&self, other: &Self) -> bool {
        self.km == other.km
    }
}

/// A rotation taking vectors in frame `A` to frame `B`.
pub struct Rotation<A: Frame, B: Frame> {
    matrix: Matrix3<f64>,
    frames: PhantomData<(A, B)>,
}

impl<A: Frame, B: Frame> Rotation<A, B> {
    /// The rotation whose matrix maps `A` coordinates to `B` coordinates.
    #[must_use]
    pub const fn from_matrix(matrix: Matrix3<f64>) -> Self {
        Self {
            matrix,
            frames: PhantomData,
        }
    }

    /// The matrix mapping `A` coordinates to `B` coordinates.
    #[must_use]
    pub const fn matrix(&self) -> &Matrix3<f64> {
        &self.matrix
    }
}

impl<A: Frame, B: Frame> fmt::Debug for Rotation<A, B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rotation")
            .field("from", &A::NAME)
            .field("to", &B::NAME)
            .field("matrix", &self.matrix)
            .finish()
    }
}

impl<A: Frame, B: Frame> Clone for Rotation<A, B> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<A: Frame, B: Frame> Copy for Rotation<A, B> {}

impl<A: Frame, B: Frame> PartialEq for Rotation<A, B> {
    fn eq(&self, other: &Self) -> bool {
        self.matrix == other.matrix
    }
}

impl<A: Frame, B: Frame> Mul<Position<A>> for Rotation<A, B> {
    type Output = Position<B>;

    #[inline]
    fn mul(self, p: Position<A>) -> Position<B> {
        Position::new(self.matrix * p.km)
    }
}

impl<A: Frame, B: Frame> Mul<Position<A>> for &Rotation<A, B> {
    type Output = Position<B>;

    #[inline]
    fn mul(self, p: Position<A>) -> Position<B> {
        Position::new(self.matrix * p.km)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{Gcrf, Itrf};

    #[test]
    fn rotation_maps_positions_between_frames() {
        // A quarter turn about z.
        let to_itrf = Rotation::<Gcrf, Itrf>::from_matrix(Matrix3::new(
            0.0, 1.0, 0.0, //
            -1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0,
        ));
        let p: Position<Itrf> = to_itrf * Position::<Gcrf>::new(Vector3::new(7000.0, 0.0, 0.0));
        assert_eq!(p.km, Vector3::new(0.0, -7000.0, 0.0));
    }
}
