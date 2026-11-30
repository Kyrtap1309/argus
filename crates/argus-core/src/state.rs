//! Cartesian states tagged with their reference frame.
//!
//! The frame is part of the type, so states in different frames cannot be
//! mixed up:
//!
//! ```compile_fail
//! use argus_core::Epoch;
//! use argus_core::frame::{Gcrf, Teme};
//! use argus_core::state::State;
//! use nalgebra::Vector3;
//!
//! let epoch = Epoch::from_gregorian_utc_at_midnight(2024, 1, 1);
//! let teme = State::<Teme>::new(epoch, Vector3::zeros(), Vector3::zeros());
//! let s: State<Gcrf> = teme;
//! ```

use std::fmt;
use std::marker::PhantomData;

use hifitime::Epoch;
use nalgebra::{Vector3, Vector6};

use crate::frame::Frame;

/// A Cartesian position and velocity at an epoch, expressed in frame `F`.
///
/// `Debug`, `Clone`, `Copy` and `PartialEq` are implemented by hand: derives
/// would demand them of the uninhabited frame marker `F` as well.
pub struct State<F: Frame> {
    /// The epoch the state refers to.
    pub epoch: Epoch,
    /// Position in kilometres.
    pub position_km: Vector3<f64>,
    /// Velocity in kilometres per second.
    pub velocity_km_s: Vector3<f64>,
    frame: PhantomData<F>,
}

impl<F: Frame> fmt::Debug for State<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("State")
            .field("frame", &F::NAME)
            .field("epoch", &self.epoch)
            .field("position_km", &self.position_km)
            .field("velocity_km_s", &self.velocity_km_s)
            .finish()
    }
}

impl<F: Frame> Clone for State<F> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<F: Frame> Copy for State<F> {}

impl<F: Frame> PartialEq for State<F> {
    fn eq(&self, other: &Self) -> bool {
        self.epoch == other.epoch
            && self.position_km == other.position_km
            && self.velocity_km_s == other.velocity_km_s
    }
}

impl<F: Frame> State<F> {
    /// Creates a state from its epoch, position (km) and velocity (km/s).
    #[must_use]
    pub fn new(epoch: Epoch, position_km: Vector3<f64>, velocity_km_s: Vector3<f64>) -> Self {
        Self {
            epoch,
            position_km,
            velocity_km_s,
            frame: PhantomData,
        }
    }

    /// The position alone.
    #[must_use]
    pub const fn position(&self) -> crate::position::Position<F> {
        crate::position::Position::new(self.position_km)
    }

    /// Stacks position then velocity into `[x, y, z, vx, vy, vz]`.
    #[must_use]
    pub fn to_vector6(&self) -> Vector6<f64> {
        let mut v = Vector6::zeros();
        v.fixed_rows_mut::<3>(0).copy_from(&self.position_km);
        v.fixed_rows_mut::<3>(3).copy_from(&self.velocity_km_s);
        v
    }

    /// Builds a state from `[x, y, z, vx, vy, vz]` (km, km/s).
    #[must_use]
    pub fn from_vector6(epoch: Epoch, v: Vector6<f64>) -> Self {
        Self::new(
            epoch,
            v.fixed_rows::<3>(0).into_owned(),
            v.fixed_rows::<3>(3).into_owned(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Teme;

    #[test]
    fn vector6_round_trip() {
        let epoch = Epoch::from_gregorian_utc_at_midnight(2024, 1, 1);
        let state = State::<Teme>::new(
            epoch,
            Vector3::new(7000.0, -12.5, 3.25),
            Vector3::new(0.1, 7.5, -1.0),
        );
        let v = state.to_vector6();
        assert_eq!(v, Vector6::new(7000.0, -12.5, 3.25, 0.1, 7.5, -1.0));
        assert_eq!(State::<Teme>::from_vector6(epoch, v), state);
    }
}
