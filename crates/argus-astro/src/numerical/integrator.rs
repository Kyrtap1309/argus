//! The ODE integrator behind the truth propagator (ADR 0012).

use differential_equations::prelude::{
    ControlFlag, ExplicitRungeKutta, IVP, Interpolation, ODE, Solout, Solution,
};
use nalgebra::Vector6;

use crate::AstroError;

/// The right-hand side of `dy/dt = f(t, y)` for a 6-component state.
type Rhs<'a> = dyn Fn(f64, &Vector6<f64>) -> Vector6<f64> + Sync + 'a;

/// An initial-value solver for 6-component states.
pub trait Integrator: Send + Sync {
    /// Integrates `rhs` forward from `(t0, y0)` and returns the state at
    /// each of `t_out`, which must be strictly increasing and not before
    /// `t0` (an entry may equal `t0`).
    ///
    /// # Errors
    ///
    /// [`AstroError::Integration`] if `t_out` is not ordered that way or the
    /// integration fails.
    fn solve(
        &self,
        rhs: &(dyn Fn(f64, &Vector6<f64>) -> Vector6<f64> + Sync),
        t0: f64,
        y0: Vector6<f64>,
        t_out: &[f64],
    ) -> Result<Vec<Vector6<f64>>, AstroError>;
}

/// Dormand-Prince 8(5,3) with adaptive steps and 7th-order dense output.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dop853 {
    /// Relative tolerance.
    pub rtol: f64,
    /// Absolute tolerance (km and km/s).
    pub atol: f64,
    /// The most steps one solve may take.
    pub max_steps: usize,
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
        rhs: &(dyn Fn(f64, &Vector6<f64>) -> Vector6<f64> + Sync),
        t0: f64,
        y0: Vector6<f64>,
        t_out: &[f64],
    ) -> Result<Vec<Vector6<f64>>, AstroError> {
        let Some(&tf) = t_out.last() else {
            return Ok(Vec::new());
        };
        check_output_times(t0, t_out)?;
        if tf <= t0 {
            // The checks above leave t0 as the only output time.
            return Ok(vec![y0]);
        }
        let method = ExplicitRungeKutta::dop853()
            .rtol(self.rtol)
            .atol(self.atol)
            .max_steps(self.max_steps);
        let solution = IVP::ode(&Closure(rhs), t0, tf, y0)
            .solout(DenseOutput::new(t_out))
            .method(method)
            .solve()
            .map_err(|e| AstroError::Integration {
                message: e.to_string(),
            })?;
        if solution.y.len() != t_out.len() {
            return Err(AstroError::Integration {
                message: format!(
                    "the solver returned {} of {} requested states",
                    solution.y.len(),
                    t_out.len()
                ),
            });
        }
        Ok(solution.y)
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
        Err(AstroError::Integration {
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
/// coefficients. The error is far above the step error (about 1e-8 relative
/// in orbital energy against 1e-11 at the step points). The coefficients are
/// private, so this recovers them from the odd part of `y_bug` about
/// `s = ½`, which is `(2s − 1)·u/2·(c₃ − c₅u − c₇u²)` beyond the linear
/// term, sampled at three probe pairs, and adds the missing term back.
struct DenseOutput<'a> {
    t_out: &'a [f64],
    next: usize,
}

impl<'a> DenseOutput<'a> {
    fn new(t_out: &'a [f64]) -> Self {
        Self { t_out, next: 0 }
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
                        Some(c) => *correction.insert(c),
                        None => return ControlFlag::Terminate,
                    },
                };
                let Ok(y_bug) = interpolator.interpolate(t) else {
                    return ControlFlag::Terminate;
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

/// Recovers `c₅` and `c₇` of the step `[t_prev, t_prev + h]` from the
/// solver's interpolant, or `None` if it refuses a probe time.
fn recover_c5_c7<I>(
    t_prev: f64,
    h: f64,
    y_prev: &Vector6<f64>,
    y_curr: &Vector6<f64>,
    interpolator: &mut I,
) -> Option<(Vector6<f64>, Vector6<f64>)>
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
        let ahead = interpolator.interpolate(t_prev + s * h).ok()?;
        let behind = interpolator.interpolate(t_prev + (1.0 - s) * h).ok()?;
        q[k] = (ahead - behind - w * c1) / (w * u[k]);
    }
    // Divided differences of q over u: the second is −c₇, and the first,
    // less −c₇ (u₀ + u₁), is −c₅.
    let d01 = (q[1] - q[0]) / (u[1] - u[0]);
    let d12 = (q[2] - q[1]) / (u[2] - u[1]);
    let c7 = -(d12 - d01) / (u[2] - u[0]);
    let c5 = -(d01 + c7 * (u[0] + u[1]));
    Some((c5, c7))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn dense_output_is_as_accurate_as_the_steps() {
        let t_out: Vec<f64> = (1..=400).map(|k| 0.1 * f64::from(k) + 0.0123).collect();
        let integrator = Dop853::default();
        let ours = integrator
            .solve(&oscillator, 0.0, exact(0.0), &t_out)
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
            .solve(&oscillator, 0.0, exact(0.0), &t_out[399..])
            .unwrap();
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
