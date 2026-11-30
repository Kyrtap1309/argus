//! Lockstep propagation of a whole catalog, window by window, with
//! visibility counted at each object's sample times.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use argus_core::frame::{Gcrf, Itrf, Teme};
use argus_core::id::NoradId;
use argus_core::position::Rotation;
use argus_core::state::State;
use argus_core::units::Seconds;
use argus_core::{Duration, Epoch};
use rayon::prelude::*;

use crate::numerical::{Body, EARTH_RADIUS_KM, EnvTable, Integrator, NumericalPropagator};
use crate::{AstroError, Environment, Sgp4, SiteGeometry};

/// Mean motion above which an orbit counts as LEO (rev/day).
const LEO_MIN_REV_PER_DAY: f64 = 11.25;
/// Mean motion at or below which an orbit counts as GEO or higher (rev/day).
const GEO_MAX_REV_PER_DAY: f64 = 1.1;
/// An object below this geocentric radius has re-entered: the drag table
/// ends at 100 km and the dynamics no longer mean anything.
const REENTRY_RADIUS_KM: f64 = EARTH_RADIUS_KM + 100.0;

/// One propagated object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopObject {
    /// The object.
    pub norad: NoradId,
    /// Its current state.
    pub state: State<Gcrf>,
    /// Its drag and radiation-pressure parameters.
    pub body: Body,
    /// The spacing of its visibility samples.
    pub step: Seconds,
    /// The integrator step to start the next window with (s); `None` until
    /// the first window.
    pub next_step_s: Option<f64>,
}

/// A catalog being propagated, all at one epoch, plus the objects that
/// dropped out and why.
#[derive(Debug, Clone)]
pub struct Population {
    epoch: Epoch,
    objects: Vec<PopObject>,
    rejected: Vec<(NoradId, String)>,
}

/// What one window counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowStats {
    /// The (object, sample time) pairs evaluated.
    pub samples: u64,
    /// The (object, site, sample time) triples with the object visible.
    pub visible: u64,
}

/// The visibility sample spacing for a mean motion in rev/day (spec §3.6):
/// above 11.25 (LEO) 20 s, at or below 1.1 (GEO and above) 600 s, and 120 s
/// in between (MEO).
#[must_use]
pub fn step_for_mean_motion(rev_per_day: f64) -> Seconds {
    if rev_per_day > LEO_MIN_REV_PER_DAY {
        Seconds(20.0)
    } else if rev_per_day <= GEO_MAX_REV_PER_DAY {
        Seconds(600.0)
    } else {
        Seconds(120.0)
    }
}

impl Population {
    /// Initialises every object at `start`: SGP4 to `start`, then TEME to
    /// GCRF. The body comes from B* and the step from the mean motion
    /// ([`step_for_mean_motion`]).
    ///
    /// Objects SGP4 rejects, or whose state cannot be transformed, go to
    /// `rejected` instead of failing the whole population.
    #[must_use]
    pub fn from_elements(env: &Environment, elements: &[sgp4::Elements], start: Epoch) -> Self {
        let mut pop = Self {
            epoch: start,
            objects: Vec::new(),
            rejected: Vec::new(),
        };
        let results: Vec<Result<PopObject, (NoradId, String)>> = elements
            .par_iter()
            .map(|e| {
                let norad = NoradId(e.norad_id);
                let init = || -> Result<PopObject, AstroError> {
                    let teme: State<Teme> = Sgp4::new(e)?.state_at(start)?;
                    Ok(PopObject {
                        norad,
                        state: env.transform(&teme)?,
                        body: Body::from_bstar(e.drag_term),
                        step: step_for_mean_motion(e.mean_motion),
                        next_step_s: None,
                    })
                };
                init().map_err(|err| (norad, err.to_string()))
            })
            .collect();
        for result in results {
            match result {
                Ok(object) => pop.objects.push(object),
                Err(rejected) => pop.rejected.push(rejected),
            }
        }
        pop
    }

    /// A population of `objects`, all at `epoch`.
    ///
    /// # Errors
    ///
    /// [`AstroError::InvalidInput`] if an object is not at `epoch` or its
    /// step is not between 1 ms and 1 day.
    pub fn new(epoch: Epoch, objects: Vec<PopObject>) -> Result<Self, AstroError> {
        for object in &objects {
            if object.state.epoch != epoch {
                return Err(AstroError::InvalidInput {
                    message: format!(
                        "NORAD {} is at {}, not at the population epoch {epoch}",
                        object.norad.0, object.state.epoch
                    ),
                });
            }
            if step_ms(object.step).is_none() {
                return Err(AstroError::InvalidInput {
                    message: format!(
                        "NORAD {}: visibility step {} s is not between 1 ms and 1 day",
                        object.norad.0, object.step.0
                    ),
                });
            }
        }
        Ok(Self {
            epoch,
            objects,
            rejected: Vec::new(),
        })
    }

    /// The epoch every object is at.
    #[must_use]
    pub const fn epoch(&self) -> Epoch {
        self.epoch
    }

    /// The objects still propagating, in input order.
    #[must_use]
    pub fn objects(&self) -> &[PopObject] {
        &self.objects
    }

    /// The objects that SGP4, the frame transform or the integrator rejected,
    /// or that re-entered, with the reason, in the order they dropped out.
    #[must_use]
    pub fn rejected(&self) -> &[(NoradId, String)] {
        &self.rejected
    }
}

/// Whole milliseconds in `d`, rounded.
fn millis(d: Duration) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "windows and steps are far below 2^53 ms"
    )]
    let ms = (d.to_seconds() * 1000.0).round() as i64;
    ms
}

/// The sample offsets of one step size within a window: `0, step, 2·step, …`
/// strictly before `window_ms`.
fn sample_offsets(step_ms: i64, window_ms: i64) -> impl Iterator<Item = i64> {
    (0..)
        .map(move |k| k * step_ms)
        .take_while(move |&ms| ms < window_ms)
}

/// `step` in whole milliseconds, if it is a positive, finite number of them
/// (at most one day).
fn step_ms(step: Seconds) -> Option<i64> {
    let ms = (step.0 * 1000.0).round();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the range check bounds `ms`, and NaN fails it"
    )]
    (1.0..=86_400_000.0).contains(&ms).then_some(ms as i64)
}

impl Population {
    /// Advances every object from [`epoch`](Self::epoch) `t0` to `t1` and
    /// counts the (object, site, sample) triples where a site sees the
    /// object.
    ///
    /// Each object is sampled on its own grid `t0, t0 + step, …` over the
    /// half-open window `[t0, t1)`: the sample at `t1` belongs to the next
    /// window, so consecutive windows chain without counting a boundary
    /// twice. The grid restarts at each window's `t0`, so windows should be
    /// a whole number of steps long (1 h is, for every default step).
    ///
    /// The environment is sampled once for the window and one GCRF→ITRF
    /// rotation is computed per distinct sample time. Objects propagate in
    /// parallel on the current rayon pool, and results are merged in object
    /// order, so they do not depend on the thread count. Objects whose
    /// integration fails, or that re-enter, move to
    /// [`rejected`](Self::rejected).
    ///
    /// # Errors
    ///
    /// [`AstroError::InvalidInput`] if `t1` is before the epoch;
    /// [`AstroError::OutsideCoverage`] or [`AstroError::Anise`] if the data do
    /// not cover the window. The population is unchanged on error.
    pub fn advance<I: Integrator>(
        &mut self,
        env: &Environment,
        propagator: &NumericalPropagator<I>,
        t1: Epoch,
        sites: &[SiteGeometry],
    ) -> Result<WindowStats, AstroError> {
        let t0 = self.epoch;
        if t1 < t0 {
            return Err(AstroError::InvalidInput {
                message: format!("window end {t1} is before the population epoch {t0}"),
            });
        }
        let window_ms = millis(t1 - t0);
        let table = EnvTable::sample(env, t0, t1)?;
        // Normally three distinct steps (20, 120 and 600 s).
        let steps: BTreeSet<i64> = self
            .objects
            .iter()
            .filter_map(|o| step_ms(o.step))
            .collect();
        let mut dcms: BTreeMap<i64, Rotation<Gcrf, Itrf>> = BTreeMap::new();
        for &step in &steps {
            for ms in sample_offsets(step, window_ms) {
                if let Entry::Vacant(slot) = dcms.entry(ms) {
                    slot.insert(env.gcrf_to_itrf(at(t0, ms))?);
                }
            }
        }
        // Each step's rotations in sample order, so objects index them by
        // sample number instead of looking up every sample time.
        let grids: BTreeMap<i64, Vec<Rotation<Gcrf, Itrf>>> = steps
            .iter()
            .map(|&step| {
                let grid = sample_offsets(step, window_ms)
                    .filter_map(|ms| dcms.get(&ms).copied())
                    .collect();
                (step, grid)
            })
            .collect();

        let window = Window {
            prop: propagator,
            table: &table,
            grids: &grids,
            t0,
            t1,
            length_ms: window_ms,
            sites,
        };
        let results: Vec<Result<Advanced, String>> =
            self.objects.par_iter().map(|o| window.advance(o)).collect();

        let mut totals = WindowStats::default();
        let mut kept = Vec::with_capacity(self.objects.len());
        for (object, result) in self.objects.iter().zip(results) {
            match result {
                Ok(advanced) => {
                    totals.samples += advanced.samples;
                    totals.visible += advanced.visible;
                    kept.push(PopObject {
                        state: advanced.state,
                        next_step_s: advanced.next_step_s,
                        ..*object
                    });
                }
                Err(reason) => self.rejected.push((object.norad, reason)),
            }
        }
        self.objects = kept;
        self.epoch = t1;
        Ok(totals)
    }
}

/// `t0` plus `ms` milliseconds.
fn at(t0: Epoch, ms: i64) -> Epoch {
    #[expect(clippy::cast_precision_loss, reason = "offsets are far below 2^53 ms")]
    let ms = ms as f64;
    t0 + Duration::from_milliseconds(ms)
}

/// One object after a window.
struct Advanced {
    /// Its state at the window end.
    state: State<Gcrf>,
    /// The integrator step to continue with.
    next_step_s: Option<f64>,
    /// The sample times evaluated.
    samples: u64,
    /// The (site, sample time) pairs with the object visible.
    visible: u64,
}

/// What every object of one window shares.
struct Window<'a, I: Integrator> {
    prop: &'a NumericalPropagator<I>,
    table: &'a EnvTable,
    /// For each step (ms), the GCRF→ITRF rotation at each of its samples.
    grids: &'a BTreeMap<i64, Vec<Rotation<Gcrf, Itrf>>>,
    t0: Epoch,
    t1: Epoch,
    /// The window length in milliseconds.
    length_ms: i64,
    sites: &'a [SiteGeometry],
}

impl<I: Integrator> Window<'_, I> {
    /// Propagates one object through the window and counts its visible
    /// (site, sample) pairs, or says why the object failed.
    fn advance(&self, object: &PopObject) -> Result<Advanced, String> {
        let step = step_ms(object.step).ok_or_else(|| {
            format!(
                "visibility step {} s is not between 1 ms and 1 day",
                object.step.0
            )
        })?;
        let dcms = self
            .grids
            .get(&step)
            .ok_or_else(|| format!("no GCRF to ITRF rotations cached for step {step} ms"))?;
        let mut t_out: Vec<Epoch> = sample_offsets(step, self.length_ms)
            .map(|ms| at(self.t0, ms))
            .collect();
        let samples = t_out.len();
        if self.t1 > self.t0 {
            t_out.push(self.t1);
        }
        let (states, next_step_s) = self
            .prop
            .propagate_with_step(
                self.table,
                &object.state,
                &object.body,
                &t_out,
                object.next_step_s,
            )
            .map_err(|e| e.to_string())?;
        if let Some(low) = states
            .iter()
            .find(|s| s.position_km.norm() < REENTRY_RADIUS_KM)
        {
            return Err(format!(
                "re-entered: below 100 km altitude at {}",
                low.epoch
            ));
        }
        let mut visible = 0_u64;
        for (dcm, state) in dcms.iter().zip(&states) {
            let r_itrf = dcm * state.position();
            visible += self.sites.iter().filter(|site| site.sees(&r_itrf)).count() as u64;
        }
        Ok(Advanced {
            state: states.last().copied().unwrap_or(object.state),
            next_step_s,
            samples: samples as u64,
            visible,
        })
    }
}
