//! Numerical truth propagation: DOP853 with zonal J2–J6 gravity,
//! Harris-Priester drag, Sun and Moon gravity and cannonball solar radiation
//! pressure, in GCRF.

mod body;
mod density;
mod forces;
mod integrator;
mod third_body;

use argus_core::Epoch;
use argus_core::frame::Gcrf;
use argus_core::state::State;
use nalgebra::{Vector3, Vector6};

pub use body::Body;
pub use density::harris_priester;
use forces::EnvSample;
pub(crate) use forces::{EARTH_RADIUS_KM, MU_EARTH};
pub use forces::{ForceModel, Zonal, in_earth_shadow, in_earth_shadow_unit};
pub use integrator::{Dop853, Integrator};

use crate::{AstroError, Environment};

/// The spacing of [`EnvTable`] samples (s).
const TABLE_STEP_S: f64 = 600.0;

/// The Sun and Moon positions and the Earth's pole, sampled ahead of a
/// propagation so the force models need no ephemeris lookups.
///
/// Values between samples are interpolated linearly; the pole is
/// renormalised after interpolation.
#[derive(Debug, Clone)]
pub struct EnvTable {
    /// The first and last sample epochs; `None` for a constant table.
    window: Option<(Epoch, Epoch)>,
    samples: Vec<EnvSample>,
}

impl EnvTable {
    /// Samples `env` every 600 s from `t0` through at least `t1`.
    ///
    /// # Errors
    ///
    /// [`AstroError::OutsideCoverage`] or [`AstroError::Anise`] if the
    /// ephemeris or Earth-orientation data do not cover the window.
    pub fn sample(env: &Environment, t0: Epoch, t1: Epoch) -> Result<Self, AstroError> {
        let (start, end) = if t1 < t0 { (t1, t0) } else { (t0, t1) };
        let intervals = ((end - start).to_seconds() / TABLE_STEP_S).ceil();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "`intervals` is a small non-negative whole number"
        )]
        let count = intervals as usize + 1;
        let mut samples = Vec::with_capacity(count);
        let mut last = start;
        for k in 0..count {
            #[expect(clippy::cast_precision_loss, reason = "sample counts are small")]
            let epoch = start + TABLE_STEP_S * k as f64;
            samples.push(EnvSample {
                pole: env.earth_pole_gcrf(epoch)?,
                sun_km: env.sun_gcrf_km(epoch)?,
                moon_km: env.moon_gcrf_km(epoch)?,
            });
            last = epoch;
        }
        Ok(Self {
            window: Some((start, last)),
            samples,
        })
    }

    /// A table that gives the same pole, Sun and Moon at every epoch.
    ///
    /// This is for analytic checks (for example a fixed pole along GCRF z,
    /// under which zonal gravity conserves energy), not for real
    /// propagation. `pole` is normalised.
    #[must_use]
    pub fn constant(pole: Vector3<f64>, sun_km: Vector3<f64>, moon_km: Vector3<f64>) -> Self {
        Self {
            window: None,
            samples: vec![EnvSample {
                pole: pole.normalize(),
                sun_km,
                moon_km,
            }],
        }
    }

    /// The Sun's position relative to the Earth at `epoch`, in GCRF (km),
    /// interpolated as the force models see it. Epochs outside the window
    /// take the nearest end's value.
    pub(crate) fn sun_gcrf_km(&self, epoch: Epoch) -> Vector3<f64> {
        self.at(self.offset_s(epoch)).sun_km
    }

    /// Fails unless `epoch` lies within the sampled window.
    fn check(&self, epoch: Epoch) -> Result<(), AstroError> {
        match self.window {
            Some((start, end)) if epoch < start || epoch > end => Err(AstroError::InvalidInput {
                message: format!(
                    "epoch {epoch} is outside the environment table, which spans {start} to {end}"
                ),
            }),
            _ => Ok(()),
        }
    }

    /// Seconds from the first sample to `epoch` (0 for a constant table).
    fn offset_s(&self, epoch: Epoch) -> f64 {
        self.window
            .map_or(0.0, |(start, _)| (epoch - start).to_seconds())
    }

    /// The environment `t_s` seconds after the first sample.
    fn at(&self, t_s: f64) -> EnvSample {
        let last = self.samples.len() - 1;
        if last == 0 {
            return self.samples[0];
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "sample counts are far below 2^53"
        )]
        let last_f = last as f64;
        let position = (t_s / TABLE_STEP_S).clamp(0.0, last_f);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "`position` is clamped to [0, last]"
        )]
        let i = (position.floor() as usize).min(last - 1);
        #[expect(
            clippy::cast_precision_loss,
            reason = "sample counts are far below 2^53"
        )]
        let weight = position - i as f64;
        let (before, after) = (&self.samples[i], &self.samples[i + 1]);
        EnvSample {
            pole: before.pole.lerp(&after.pole, weight).normalize(),
            sun_km: before.sun_km.lerp(&after.sun_km, weight),
            moon_km: before.moon_km.lerp(&after.moon_km, weight),
        }
    }
}

/// A numerical propagator: a force model and the integrator that solves it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumericalPropagator<I: Integrator> {
    /// The forces acting on the satellite.
    pub model: ForceModel,
    /// The ODE solver.
    pub integrator: I,
}

impl NumericalPropagator<Dop853> {
    /// The truth model with default DOP853 tolerances: what `argus propagate
    /// --model truth`, the benches and the performance gate run.
    #[must_use]
    pub fn truth() -> Self {
        Self {
            model: ForceModel::truth(),
            integrator: Dop853::default(),
        }
    }
}

impl<I: Integrator> NumericalPropagator<I> {
    /// Propagates `s` to each epoch of `t_out`, which must be strictly
    /// increasing, not before `s.epoch`, and inside `table`'s window.
    ///
    /// # Errors
    ///
    /// [`AstroError::InvalidInput`] if an epoch lies outside `table` or
    /// `t_out` is not ordered, [`AstroError::Integration`] if integration
    /// fails.
    pub fn propagate(
        &self,
        table: &EnvTable,
        s: &State<Gcrf>,
        body: &Body,
        t_out: &[Epoch],
    ) -> Result<Vec<State<Gcrf>>, AstroError> {
        Ok(self.propagate_with_step(table, s, body, t_out, None)?.0)
    }

    /// [`propagate`](Self::propagate), starting with step `h0` (seconds)
    /// and returning the step the integrator would take next, so a run cut
    /// into windows continues without re-estimating it.
    ///
    /// # Errors
    ///
    /// As [`propagate`](Self::propagate).
    pub fn propagate_with_step(
        &self,
        table: &EnvTable,
        s: &State<Gcrf>,
        body: &Body,
        t_out: &[Epoch],
        h0: Option<f64>,
    ) -> Result<(Vec<State<Gcrf>>, Option<f64>), AstroError> {
        table.check(s.epoch)?;
        for t in t_out {
            table.check(*t)?;
        }
        let offset = table.offset_s(s.epoch);
        let times: Vec<f64> = t_out.iter().map(|t| (*t - s.epoch).to_seconds()).collect();
        let model = self.model;
        // The integrator's time is seconds since `s.epoch`.
        let rhs = |t: f64, y: &Vector6<f64>| -> Vector6<f64> {
            let env = table.at(offset + t);
            let r = y.fixed_rows::<3>(0).into_owned();
            let v = y.fixed_rows::<3>(3).into_owned();
            let a = model.acceleration(&env, body, &r, &v);
            Vector6::new(v.x, v.y, v.z, a.x, a.y, a.z)
        };
        let (states, next) = self
            .integrator
            .solve(&rhs, 0.0, s.to_vector6(), &times, h0)?;
        let states = t_out
            .iter()
            .zip(states)
            .map(|(t, y)| State::from_vector6(*t, y))
            .collect();
        Ok((states, next))
    }
}
