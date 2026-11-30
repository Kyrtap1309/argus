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

/// Fractions of a step at which the solver's interpolant is sampled to
/// recover the coefficients it evaluates wrongly (see [`DenseOutput`]).
const PROBES: [f64; 3] = [0.1, 0.25, 0.4];

/// Collects the states at the requested times from DOP853's dense output.
///
/// `differential-equations` 0.7.0 evaluates Hairer's `contd8` polynomial
/// with `s` and `1 − s` swapped inside its correction part (`conpar`), so
/// its interpolant is `y_bug(s) = y(s) − u²(2s − 1)(c₅ + u c₇)` with
/// `u = s(1 − s)` and `c₅`, `c₇` the sixth and eighth dense-output
/// coefficients. The error is about 1000 times the step error (ADR 0012).
/// The coefficients are
/// private, so this recovers them from the odd part of `y_bug` about
/// `s = ½`, which is `(2s − 1)·u/2·(c₃ − c₅u − c₇u²)` beyond the linear
/// term, sampled at three probe pairs, and adds the missing term back.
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
        y_prev: &Vector6<f64>,
        interpolator: &mut I,
        solution: &mut Solution<f64, Vector6<f64>>,
    ) -> ControlFlag<f64, Vector6<f64>>
    where
        I: Interpolation<f64, Vector6<f64>> + ?Sized,
    {
        let h = t_curr - t_prev;
        // The last step may stop a rounding error short of the final time.
        let at_curr = 16.0 * f64::EPSILON * t_curr.abs().max(1.0);
        let mut correction: Option<(Vector6<f64>, Vector6<f64>)> = None;
        while let Some(&t) = self.t_out.get(self.next) {
            if (t - t_curr).abs() <= at_curr {
                solution.push(t, *y_curr);
            } else if t > t_prev && t < t_curr {
                let coefficients = match correction {
                    Some(c) => c,
                    None => match recover_c5_c7(t_prev, h, y_prev, y_curr, interpolator) {
                        Ok(c) => *correction.insert(c),
                        Err(message) => return self.fail(message),
                    },
                };
                let y_bug = match interpolator.interpolate(t) {
                    Ok(y) => y,
                    Err(e) => return self.fail(format!("dense output at t = {t} s: {e}")),
                };
                let s = (t - t_prev) / h;
                let u = s * (1.0 - s);
                let (c5, c7) = coefficients;
                solution.push(t, y_bug + u * u * (2.0 * s - 1.0) * (c5 + u * c7));
            } else {
                break;
            }
            self.next += 1;
        }
        ControlFlag::Continue
    }
}

impl DenseOutput<'_> {
    /// Records why output stops and stops the integration.
    fn fail(&mut self, message: String) -> ControlFlag<f64, Vector6<f64>> {
        self.failure = Some(message);
        ControlFlag::Terminate
    }
}

/// Recovers `c₅` and `c₇` of the step `[t_prev, t_prev + h]` from the
/// solver's interpolant.
///
/// # Errors
///
/// The solver's message if it refuses a probe time.
fn recover_c5_c7<I>(
    t_prev: f64,
    h: f64,
    y_prev: &Vector6<f64>,
    y_curr: &Vector6<f64>,
    interpolator: &mut I,
) -> Result<(Vector6<f64>, Vector6<f64>), String>
where
    I: Interpolation<f64, Vector6<f64>> + ?Sized,
{
    let c1 = y_curr - y_prev;
    // q(u) = c₃ − c₅u − c₇u² at each probe.
    let mut u = [0.0; 3];
    let mut q = [Vector6::zeros(); 3];
    for (k, s) in PROBES.into_iter().enumerate() {
        let w = 2.0 * s - 1.0;
        u[k] = s * (1.0 - s);
        let probe = |t: f64| format!("dense-output probe at t = {t} s");
        let (t_ahead, t_behind) = (t_prev + s * h, t_prev + (1.0 - s) * h);
        let ahead = interpolator
            .interpolate(t_ahead)
            .map_err(|e| format!("{}: {e}", probe(t_ahead)))?;
        let behind = interpolator
            .interpolate(t_behind)
            .map_err(|e| format!("{}: {e}", probe(t_behind)))?;
        q[k] = (ahead - behind - w * c1) / (w * u[k]);
    }
    // Divided differences of q over u: the second is −c₇, and the first,
    // less −c₇ (u₀ + u₁), is −c₅.
    let d01 = (q[1] - q[0]) / (u[1] - u[0]);
    let d12 = (q[2] - q[1]) / (u[2] - u[1]);
    let c7 = -(d12 - d01) / (u[2] - u[0]);
    let c5 = -(d01 + c7 * (u[0] + u[1]));
    Ok((c5, c7))
}

#[cfg(test)]
mod tests {
    use differential_equations::error::Error;
    use differential_equations::prelude::IVP;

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
        assert!(
            message.contains("dense-output probe at t = 0.1 s"),
            "{message}"
        );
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
        let (ours, _) = integrator
            .solve(&oscillator, 0.0, exact(0.0), &t_out, None)
            .unwrap();

        // The crate's own `t_eval` output, for comparison.
        let method = ExplicitRungeKutta::dop853()
            .rtol(integrator.rtol)
            .atol(integrator.atol);
        let theirs = IVP::ode(&Closure(&oscillator), 0.0, t_out[399], exact(0.0))
            .t_eval(&t_out)
            .method(method)
            .solve()
            .unwrap();

        // The global error at a step point, where no interpolation happens.
        let end = integrator
            .solve(&oscillator, 0.0, exact(0.0), &t_out[399..], None)
            .unwrap()
            .0;
        let step_error = max_error(&end, &t_out[399..]);

        let ours_error = max_error(&ours, &t_out);
        let theirs_error = max_error(&theirs.y, &t_out);
        println!(
            "dense output error: corrected {ours_error:.2e}, crate {theirs_error:.2e}, \
             step point {step_error:.2e}"
        );
        assert!(
            ours_error <= 2.0 * step_error,
            "corrected error {ours_error}"
        );
        assert!(
            ours_error * 10.0 < theirs_error,
            "the crate's interpolant was fixed"
        );
    }
}
