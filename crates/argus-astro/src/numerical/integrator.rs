//! The ODE integrator behind the truth propagator (ADR 0012).

use differential_equations::ode::{OrdinaryNumericalMethod, solve_ode};
use differential_equations::prelude::{
    ControlFlag, ExplicitRungeKutta, Interpolation, ODE, Solout, Solution,
};
use nalgebra::Vector6;

use crate::AstroError;

/// The right-hand side of `dy/dt = f(t, y)` for a 6-component state.
type Rhs<'a> = dyn Fn(f64, &Vector6<f64>) -> Vector6<f64> + Sync + 'a;

/// An initial-value solver for 6-component states.
pub trait Integrator: Send + Sync {
    /// Integrates `rhs` forward from `(t0, y0)` and returns the state at
    /// each of `t_out`, which must be strictly increasing and not before
    /// `t0` (an entry may equal `t0`), and the step size the solver would
    /// take next.
    ///
    /// `h0` is the first step to try; `None` lets the solver estimate it.
    /// Passing the returned step to the next solve of the same orbit skips
    /// that estimate and the ramp-up after it.
    ///
    /// # Errors
    ///
    /// [`AstroError::InvalidInput`] if `t_out` is not ordered that way,
    /// [`AstroError::Integration`] if the integration fails.
    fn solve(
        &self,
        rhs: &Rhs<'_>,
        t0: f64,
        y0: Vector6<f64>,
        t_out: &[f64],
        h0: Option<f64>,
    ) -> Result<(Vec<Vector6<f64>>, Option<f64>), AstroError>;
}

/// Dormand-Prince 8(5,3) with adaptive steps and 7th-order dense output.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dop853 {
    rtol: f64,
    atol: f64,
    max_steps: usize,
}

impl Dop853 {
    /// DOP853 with relative tolerance `rtol`, absolute tolerance `atol` (km
    /// and km/s) and at most `max_steps` steps per solve.
    ///
    /// # Errors
    ///
    /// [`AstroError::InvalidInput`] unless both tolerances are finite and
    /// positive and `max_steps` is positive.
    pub fn new(rtol: f64, atol: f64, max_steps: usize) -> Result<Self, AstroError> {
        for (name, value) in [("rtol", rtol), ("atol", atol)] {
            if !(value.is_finite() && value > 0.0) {
                return Err(AstroError::InvalidInput {
                    message: format!("DOP853 {name} must be finite and positive, got {value}"),
                });
            }
        }
        if max_steps == 0 {
            return Err(AstroError::InvalidInput {
                message: "DOP853 max_steps must be positive, got 0".to_owned(),
            });
        }
        Ok(Self {
            rtol,
            atol,
            max_steps,
        })
    }
}

impl Default for Dop853 {
    fn default() -> Self {
        Self {
            rtol: 1e-10,
            atol: 1e-9,
            max_steps: 1_000_000,
        }
    }
}

/// Adapts a closure to the solver's [`ODE`] trait.
struct Closure<'a>(&'a Rhs<'a>);

impl ODE<f64, Vector6<f64>> for Closure<'_> {
    fn diff(&self, t: f64, y: &Vector6<f64>, dydt: &mut Vector6<f64>) {
        *dydt = (self.0)(t, y);
    }
}

impl Integrator for Dop853 {
    fn solve(
        &self,
        rhs: &Rhs<'_>,
        t0: f64,
        y0: Vector6<f64>,
        t_out: &[f64],
        h0: Option<f64>,
    ) -> Result<(Vec<Vector6<f64>>, Option<f64>), AstroError> {
        let Some(&tf) = t_out.last() else {
            return Ok((Vec::new(), h0));
        };
        check_output_times(t0, t_out)?;
        if tf <= t0 {
            // The checks above leave t0 as the only output time.
            return Ok((vec![y0], h0));
        }
        let mut method = ExplicitRungeKutta::dop853()
            .rtol(self.rtol)
            .atol(self.atol)
            .max_steps(self.max_steps);
        if let Some(h) = h0.filter(|h| h.is_finite() && *h > 0.0) {
            // The solver refuses a first step longer than the interval.
            method = method.h0(h.min(tf - t0));
        }
        let mut output = DenseOutput::new(t_out);
        let solution =
            solve_ode(&mut method, &Closure(rhs), t0, tf, &y0, &mut output).map_err(|e| {
                AstroError::Integration {
                    message: e.to_string(),
                }
            })?;
        if let Some(message) = output.failure {
            return Err(AstroError::Integration { message });
        }
        if solution.y.len() != t_out.len() {
            return Err(AstroError::Integration {
                message: format!(
                    "the solver returned {} of {} requested states",
                    solution.y.len(),
                    t_out.len()
                ),
            });
        }
        let next = method.h();
        Ok((solution.y, (next.is_finite() && next > 0.0).then_some(next)))
    }
}

/// Checks that `t_out` is finite, strictly increasing and not before `t0`.
fn check_output_times(t0: f64, t_out: &[f64]) -> Result<(), AstroError> {
    let ordered = t0.is_finite()
        && t_out.iter().all(|t| t.is_finite())
        && t_out.first().is_some_and(|t| *t >= t0)
        && t_out.windows(2).all(|w| w[1] > w[0]);
    if ordered {
        Ok(())
    } else {
        Err(AstroError::InvalidInput {
            message:
                "output times must be finite, strictly increasing and not before the start time"
                    .to_owned(),
        })
    }
}

/// Collects the states at the requested times from DOP853's dense output.
///
/// The crate's own `t_eval` output panics if interpolation fails and drops
/// the last time when the final step stops a rounding error short of it.
struct DenseOutput<'a> {
    t_out: &'a [f64],
    next: usize,
    /// Why output stopped early, if it did.
    failure: Option<String>,
}

impl<'a> DenseOutput<'a> {
    fn new(t_out: &'a [f64]) -> Self {
        Self {
            t_out,
            next: 0,
            failure: None,
        }
    }
}

impl Solout<f64, Vector6<f64>> for DenseOutput<'_> {
    fn solout<I>(
        &mut self,
        t_curr: f64,
        t_prev: f64,
        y_curr: &Vector6<f64>,
        _y_prev: &Vector6<f64>,
        interpolator: &mut I,
        solution: &mut Solution<f64, Vector6<f64>>,
    ) -> ControlFlag<f64, Vector6<f64>>
    where
        I: Interpolation<f64, Vector6<f64>> + ?Sized,
    {
        let at_curr = 16.0 * f64::EPSILON * t_curr.abs().max(1.0);
        while let Some(&t) = self.t_out.get(self.next) {
            if (t - t_curr).abs() <= at_curr {
                solution.push(t, *y_curr);
            } else if t > t_prev && t < t_curr {
                match interpolator.interpolate(t) {
                    Ok(y) => solution.push(t, y),
                    Err(e) => {
                        self.failure = Some(format!("dense output at t = {t} s: {e}"));
                        return ControlFlag::Terminate;
                    }
                }
            } else {
                break;
            }
            self.next += 1;
        }
        ControlFlag::Continue
    }
}

#[cfg(test)]
mod tests {
    use differential_equations::error::Error;

    use super::*;

    /// An interpolator that refuses every request.
    struct Refusing;

    impl Interpolation<f64, Vector6<f64>> for Refusing {
        fn interpolate(&mut self, t_interp: f64) -> Result<Vector6<f64>, Error<f64, Vector6<f64>>> {
            Err(Error::OutOfBounds {
                t_interp,
                t_prev: 0.0,
                t_curr: 0.0,
            })
        }
    }

    #[test]
    fn interpolation_failure_keeps_its_cause() {
        let t_out = [0.5];
        let mut output = DenseOutput::new(&t_out);
        let y = Vector6::zeros();
        let flag = output.solout(1.0, 0.0, &y, &y, &mut Refusing, &mut Solution::new());
        assert!(matches!(flag, ControlFlag::Terminate));
        let message = output.failure.unwrap();
        assert!(message.contains("dense output at t = 0.5 s"), "{message}");
        assert!(message.contains("Interpolation error"), "{message}");
    }

    /// The harmonic oscillator x'' = −x in each of three axes.
    fn oscillator(_t: f64, y: &Vector6<f64>) -> Vector6<f64> {
        Vector6::new(y[3], y[4], y[5], -y[0], -y[1], -y[2])
    }

    fn exact(t: f64) -> Vector6<f64> {
        let (sin, cos) = t.sin_cos();
        Vector6::new(cos, 0.5 * sin, 0.0, -sin, 0.5 * cos, 0.0)
    }

    fn max_error(out: &[Vector6<f64>], t_out: &[f64]) -> f64 {
        out.iter()
            .zip(t_out)
            .map(|(y, t)| (y - exact(*t)).amax())
            .fold(0.0, f64::max)
    }

    #[test]
    fn first_step_longer_than_the_interval_is_shortened() {
        let integrator = Dop853::default();
        let (out, next) = integrator
            .solve(&oscillator, 0.0, exact(0.0), &[0.5, 1.0], Some(1e6))
            .unwrap();
        assert!(max_error(&out, &[0.5, 1.0]) < 1e-9);
        assert!(next.is_some_and(|h| h > 0.0));
    }

    #[test]
    #[expect(
        clippy::print_stdout,
        reason = "the measured errors go in the test log"
    )]
    fn dense_output_is_as_accurate_as_the_steps() {
        let t_out: Vec<f64> = (1..=400).map(|k| 0.1 * f64::from(k) + 0.0123).collect();
        let integrator = Dop853::default();
        let (dense, _) = integrator
            .solve(&oscillator, 0.0, exact(0.0), &t_out, None)
            .unwrap();

        // The global error at a step point, where no interpolation happens.
        let end = integrator
            .solve(&oscillator, 0.0, exact(0.0), &t_out[399..], None)
            .unwrap()
            .0;
        let step_error = max_error(&end, &t_out[399..]);

        let dense_error = max_error(&dense, &t_out);
        println!("dense output error {dense_error:.2e}, step point {step_error:.2e}");
        assert!(
            dense_error <= 2.0 * step_error,
            "dense output error {dense_error}"
        );
    }
}
