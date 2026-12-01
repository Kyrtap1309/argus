//! Lockstep propagation of a whole catalog, window by window, with the
//! passes of every object over every sensor found along the way.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use argus_core::frame::{Gcrf, Teme};
use argus_core::id::NoradId;
use argus_core::pass::{Pass, SensorIndex};
use argus_core::position::Rotation;
use argus_core::sensor::Sensor;
use argus_core::state::State;
use argus_core::units::Seconds;
use argus_core::{Duration, Epoch};
use rayon::prelude::*;

use crate::numerical::{Body, Dop853, EARTH_RADIUS_KM, EnvTable, Integrator, NumericalPropagator};
use crate::passes::{Finder, Node, ObjectPasses, OpenPass, SampleFrame, Station, rotation_pole};
use crate::{AstroError, Environment, Sgp4};

/// Mean motion above which an orbit counts as LEO (rev/day).
const LEO_MIN_REV_PER_DAY: f64 = 11.25;
/// Mean motion at or below which an orbit counts as GEO or higher (rev/day).
const GEO_MAX_REV_PER_DAY: f64 = 1.1;
/// An object below this geocentric radius has re-entered: the drag table
/// ends at 100 km and the dynamics no longer mean anything.
const REENTRY_RADIUS_KM: f64 = EARTH_RADIUS_KM + 100.0;

/// The visibility sample spacing per mean-motion band (spec §3.6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampleSteps {
    /// Above 11.25 rev/day.
    pub leo: Seconds,
    /// Above 1.1 and at most 11.25 rev/day.
    pub meo: Seconds,
    /// At most 1.1 rev/day.
    pub geo: Seconds,
}

impl Default for SampleSteps {
    /// 20 s, 120 s and 600 s (ADR 0013; LEO back to 20 s after the
    /// public-network pass-loss measurement).
    fn default() -> Self {
        Self {
            leo: Seconds(20.0),
            meo: Seconds(120.0),
            geo: Seconds(600.0),
        }
    }
}

impl SampleSteps {
    /// The step for a mean motion in rev/day.
    #[must_use]
    pub fn for_mean_motion(&self, rev_per_day: f64) -> Seconds {
        if rev_per_day > LEO_MIN_REV_PER_DAY {
            self.leo
        } else if rev_per_day <= GEO_MAX_REV_PER_DAY {
            self.geo
        } else {
            self.meo
        }
    }
}

/// How the engine samples and refines visibility (scenario `[engine]`,
/// ADR 0013).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EngineConfig {
    /// The length of one lockstep window. [`Population::advance`] takes the
    /// window end from its caller; this is what the caller should use.
    pub window: Seconds,
    /// The sample steps per mean-motion band.
    pub steps: SampleSteps,
    /// The largest error allowed in a pass boundary, and the bracket width
    /// at which the golden-section searches stop.
    pub tolerance: Seconds,
    /// Whether to look for passes hidden between two samples.
    pub peak_search: bool,
}

impl Default for EngineConfig {
    /// A 1 h window, the default steps, a 1 s tolerance and the peak
    /// search on.
    fn default() -> Self {
        Self {
            window: Seconds(3600.0),
            steps: SampleSteps::default(),
            tolerance: Seconds(1.0),
            peak_search: true,
        }
    }
}

impl EngineConfig {
    /// Checks that every duration is positive, the window and the steps are
    /// whole milliseconds, the window is a whole multiple of each step,
    /// every step is at most a day, and the tolerance is at least 1 ms and at
    /// most the smallest step.
    ///
    /// # Errors
    ///
    /// [`AstroError::InvalidInput`] naming the first value that fails.
    pub fn validate(&self) -> Result<(), AstroError> {
        let invalid = |message: String| Err(AstroError::InvalidInput { message });
        let steps = [
            ("LEO step", self.steps.leo),
            ("MEO step", self.steps.meo),
            ("GEO step", self.steps.geo),
        ];
        for (name, value) in [
            ("window", self.window),
            ("boundary tolerance", self.tolerance),
        ]
        .into_iter()
        .chain(steps)
        {
            if !(value.0.is_finite() && value.0 > 0.0) {
                return invalid(format!("{name} {} s is not positive", value.0));
            }
        }
        let Some(window_ms) = whole_ms(self.window) else {
            return invalid(format!(
                "window {} s is not a whole number of milliseconds",
                self.window.0
            ));
        };
        for (name, step) in steps {
            let Some(ms) = whole_ms(step).filter(|_| step_ms(step).is_some()) else {
                return invalid(format!(
                    "{name} {} s is not a whole number of milliseconds between 1 ms and 1 day",
                    step.0
                ));
            };
            if window_ms % ms != 0 {
                return invalid(format!(
                    "window {} s is not a whole multiple of the {name} {} s",
                    self.window.0, step.0
                ));
            }
            if self.tolerance.0 < crate::passes::MIN_TOLERANCE_S {
                return invalid(format!(
                    "boundary tolerance {} s is below the 1 ms minimum",
                    self.tolerance.0
                ));
            }
            if self.tolerance.0 > step.0 {
                return invalid(format!(
                    "boundary tolerance {} s is longer than the {name} {} s",
                    self.tolerance.0, step.0
                ));
            }
        }
        Ok(())
    }
}

/// `value` in milliseconds, if it is a whole number of them (to 1 ns).
fn whole_ms(value: Seconds) -> Option<i64> {
    let ms = value.0 * 1000.0;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the range check bounds `ms`, and NaN fails it"
    )]
    ((ms - ms.round()).abs() < 1e-6 && ms.abs() < 9.0e15).then_some(ms.round() as i64)
}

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

/// A catalog being propagated, all at one epoch, with the passes in
/// progress and the objects that dropped out and why.
#[derive(Debug, Clone)]
pub struct Population {
    epoch: Epoch,
    objects: Vec<PopObject>,
    /// The passes in progress at `epoch`, per object (parallel to
    /// `objects`, so [`PopObject`] stays `Copy`), sorted by sensor.
    open: Vec<Vec<OpenPass>>,
    /// The SGP4 propagator of each object (parallel to `objects`), for
    /// [`Population::advance_sgp4`]; `None` for objects given as states.
    sgp4: Vec<Option<Sgp4>>,
    rejected: Vec<(NoradId, String)>,
    /// No window has run yet: visibility at `epoch` is evaluated, not
    /// carried, and passes found there start truncated.
    at_run_start: bool,
}

/// What one window counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowStats {
    /// The (object, sample time) pairs evaluated by objects that survived
    /// the window.
    pub samples: u64,
    /// The passes that ended in the window (`WindowOutput::closed`).
    pub passes_closed: u64,
}

/// What one window produced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WindowOutput {
    /// The counts.
    pub stats: WindowStats,
    /// The passes that started in the window: object, sensor and start, in
    /// object order and then by time and sensor.
    pub started: Vec<(NoradId, SensorIndex, Epoch)>,
    /// The passes that ended in the window, including those of objects
    /// rejected in it, sorted by [`Pass::sort_key`].
    pub closed: Vec<Pass>,
    /// The objects rejected in the window, with the reason, in object order.
    pub rejected: Vec<(NoradId, String)>,
}

impl Population {
    /// Initialises every object at `start`: SGP4 to `start`, then TEME to
    /// GCRF. The body comes from B* and the step from the mean motion
    /// ([`SampleSteps::for_mean_motion`]).
    ///
    /// Objects SGP4 rejects, or whose state cannot be transformed, go to
    /// `rejected` instead of failing the whole population.
    #[must_use]
    pub fn from_elements(
        env: &Environment,
        elements: &[sgp4::Elements],
        start: Epoch,
        steps: &SampleSteps,
    ) -> Self {
        let mut pop = Self {
            epoch: start,
            objects: Vec::new(),
            open: Vec::new(),
            sgp4: Vec::new(),
            rejected: Vec::new(),
            at_run_start: true,
        };
        let results: Vec<Result<(PopObject, Sgp4), (NoradId, String)>> = elements
            .par_iter()
            .map(|e| {
                let norad = NoradId(e.norad_id);
                let init = || -> Result<(PopObject, Sgp4), AstroError> {
                    let sgp4 = Sgp4::new(e)?;
                    let teme: State<Teme> = sgp4.state_at(start)?;
                    let object = PopObject {
                        norad,
                        state: env.transform(&teme)?,
                        body: Body::from_bstar(e.drag_term),
                        step: steps.for_mean_motion(e.mean_motion),
                        next_step_s: None,
                    };
                    Ok((object, sgp4))
                };
                init().map_err(|err| (norad, err.to_string()))
            })
            .collect();
        for result in results {
            match result {
                Ok((object, sgp4)) => {
                    pop.objects.push(object);
                    pop.sgp4.push(Some(sgp4));
                }
                Err(rejected) => pop.rejected.push(rejected),
            }
        }
        pop.open = vec![Vec::new(); pop.objects.len()];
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
            open: vec![Vec::new(); objects.len()],
            sgp4: vec![None; objects.len()],
            objects,
            rejected: Vec::new(),
            at_run_start: true,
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
/// strictly before `window_ms`, and always 0.
fn sample_offsets(step_ms: i64, window_ms: i64) -> impl Iterator<Item = i64> {
    (0..)
        .map(move |k| k * step_ms)
        .take_while(move |&ms| ms == 0 || ms < window_ms)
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
    /// finds its passes over `sensors`.
    ///
    /// Each object is sampled on its own grid `t0, t0 + step, …` before
    /// `t1`, plus `t1` itself. The grid restarts at each window's `t0`, so
    /// windows should be a whole number of steps long
    /// ([`EngineConfig::validate`]). Visibility at `t1` decides which passes
    /// stay open into the next window, whose sample at `t0` it is: a pass is
    /// never split at a window edge. Between samples the passes are refined
    /// as described in [`crate::passes`], with `config`'s tolerance and peak
    /// search. `sensors` must be the same list, in the same order, in every
    /// window of a run.
    ///
    /// The environment is sampled once for the window, and one GCRF→ITRF
    /// rotation and one Sun position are computed per distinct sample time.
    /// Objects propagate in parallel on the current rayon pool, and results
    /// are merged in object order, so they do not depend on the thread
    /// count. Objects whose integration fails, or that re-enter, move to
    /// [`rejected`](Self::rejected); their open passes close at their last
    /// good sample with `end_truncated`.
    ///
    /// # Errors
    ///
    /// [`AstroError::InvalidInput`] if `t1` is before the epoch, `config`
    /// is invalid, there are more than 65 536 sensors, or a pass is open
    /// over a sensor index that `sensors` does not have;
    /// [`AstroError::OutsideCoverage`] or
    /// [`AstroError::Anise`] if the data do not cover the window. The
    /// population is unchanged on error.
    pub fn advance<I: Integrator, S: Sensor>(
        &mut self,
        env: &Environment,
        propagator: &NumericalPropagator<I>,
        t1: Epoch,
        sensors: &[S],
        config: &EngineConfig,
    ) -> Result<WindowOutput, AstroError> {
        self.advance_with(env, Source::Numerical(propagator), t1, sensors, config)
    }

    /// [`advance`](Self::advance) with SGP4 as the truth: each sample is
    /// the object's SGP4 state from its catalog elements, rotated from TEME
    /// to GCRF with one rotation per distinct sample time (as the GCRF→ITRF
    /// rotations are). The [`PopObject`] states are updated to the window
    /// end but not used. Objects SGP4 fails on move to
    /// [`rejected`](Self::rejected), their open passes closing at their
    /// last good sample.
    ///
    /// # Errors
    ///
    /// As for [`advance`](Self::advance), and
    /// [`AstroError::InvalidInput`] if an object was not built by
    /// [`from_elements`](Self::from_elements) and so has no elements.
    pub fn advance_sgp4<S: Sensor>(
        &mut self,
        env: &Environment,
        t1: Epoch,
        sensors: &[S],
        config: &EngineConfig,
    ) -> Result<WindowOutput, AstroError> {
        if let Some((object, _)) = self
            .objects
            .iter()
            .zip(&self.sgp4)
            .find(|(_, sgp4)| sgp4.is_none())
        {
            return Err(AstroError::InvalidInput {
                message: format!(
                    "NORAD {} has no elements for SGP4 truth (not built from elements)",
                    object.norad.0
                ),
            });
        }
        self.advance_with::<Dop853, S>(env, Source::Sgp4, t1, sensors, config)
    }

    /// One window, with samples from `source`.
    fn advance_with<I: Integrator, S: Sensor>(
        &mut self,
        env: &Environment,
        source: Source<'_, I>,
        t1: Epoch,
        sensors: &[S],
        config: &EngineConfig,
    ) -> Result<WindowOutput, AstroError> {
        let t0 = self.epoch;
        if t1 < t0 {
            return Err(AstroError::InvalidInput {
                message: format!("window end {t1} is before the population epoch {t0}"),
            });
        }
        config.validate()?;
        if sensors.len() > usize::from(u16::MAX) + 1 {
            return Err(AstroError::InvalidInput {
                message: format!("{} sensors are more than 65 536", sensors.len()),
            });
        }
        if let Some(pass) = self
            .open
            .iter()
            .flatten()
            .find(|p| usize::from(p.sensor.0) >= sensors.len())
        {
            return Err(AstroError::InvalidInput {
                message: format!(
                    "a pass over sensor {} is open, but only {} sensors were given",
                    pass.sensor.0,
                    sensors.len()
                ),
            });
        }
        if t1 == t0 {
            return Ok(WindowOutput::default());
        }
        let table = EnvTable::sample(env, t0, t1)?;
        let grids = self.grids(env, &table, t1, matches!(source, Source::Sgp4))?;
        let stations: Vec<Station> = sensors.iter().map(Station::of).collect();

        let window = Window {
            source,
            table: &table,
            grids: &grids,
            finder: Finder {
                sensors,
                stations: &stations,
                tolerance: config.tolerance.0,
                peak_search: config.peak_search,
                t0,
            },
            at_run_start: self.at_run_start,
        };
        let results: Vec<Advanced> = self
            .objects
            .par_iter()
            .zip(self.open.par_iter())
            .zip(self.sgp4.par_iter())
            .map(|((o, open), sgp4)| window.advance(o, sgp4.as_ref(), open))
            .collect();

        let mut out = WindowOutput::default();
        let mut kept = Vec::with_capacity(self.objects.len());
        let mut open = Vec::with_capacity(self.objects.len());
        let mut sgp4 = Vec::with_capacity(self.objects.len());
        for ((object, advanced), propagator) in
            self.objects.iter().zip(results).zip(self.sgp4.drain(..))
        {
            let norad = object.norad;
            let passes = advanced.passes;
            out.started
                .extend(passes.started.into_iter().map(|(s, t)| (norad, s, t)));
            out.closed.extend(passes.closed);
            match advanced.outcome {
                Ok((state, next_step_s)) => {
                    out.stats.samples += advanced.samples;
                    kept.push(PopObject {
                        state,
                        next_step_s,
                        ..*object
                    });
                    open.push(passes.open);
                    sgp4.push(propagator);
                }
                Err(reason) => {
                    self.rejected.push((norad, reason.clone()));
                    out.rejected.push((norad, reason));
                }
            }
        }
        out.closed.par_sort_by_cached_key(Pass::sort_key);
        out.stats.passes_closed = out.closed.len() as u64;
        self.objects = kept;
        self.open = open;
        self.sgp4 = sgp4;
        self.epoch = t1;
        self.at_run_start = false;
        Ok(out)
    }

    /// For each distinct object step (ms), the samples of the window from
    /// the epoch to `t1`, ending with `t1`, with the rotation, the Earth's
    /// rotation axis and the Sun computed once per distinct sample time,
    /// and the TEME→GCRF rotation too if `teme`.
    fn grids(
        &self,
        env: &Environment,
        table: &EnvTable,
        t1: Epoch,
        teme: bool,
    ) -> Result<BTreeMap<i64, Vec<Sample>>, AstroError> {
        let t0 = self.epoch;
        let window_ms = millis(t1 - t0);
        let (to_itrf_0, to_itrf_1) = (env.gcrf_to_itrf(t0)?, env.gcrf_to_itrf(t1)?);
        let pole = rotation_pole(&to_itrf_0, &to_itrf_1);
        // Normally three distinct steps (20, 120 and 600 s).
        let mut steps: Vec<i64> = self
            .objects
            .iter()
            .filter_map(|o| step_ms(o.step))
            .collect();
        steps.sort_unstable();
        steps.dedup();
        let to_gcrf = |epoch: Epoch| teme.then(|| env.teme_to_gcrf(epoch)).transpose();
        let mut frames: BTreeMap<i64, (SampleFrame, Option<Rotation<Teme, Gcrf>>)> =
            BTreeMap::new();
        for &step in &steps {
            for ms in sample_offsets(step, window_ms) {
                if let Entry::Vacant(slot) = frames.entry(ms) {
                    let epoch = at(t0, ms);
                    let to_itrf = if ms == 0 {
                        to_itrf_0
                    } else {
                        env.gcrf_to_itrf(epoch)?
                    };
                    slot.insert((
                        SampleFrame::new(to_itrf, pole, table.sun_gcrf_km(epoch)),
                        to_gcrf(epoch)?,
                    ));
                }
            }
        }
        let end = Sample {
            t: (t1 - t0).to_seconds(),
            epoch: t1,
            frame: SampleFrame::new(to_itrf_1, pole, table.sun_gcrf_km(t1)),
            to_gcrf: to_gcrf(t1)?,
        };
        Ok(steps
            .iter()
            .map(|&step| {
                let grid = sample_offsets(step, window_ms)
                    .filter_map(|ms| {
                        frames.get(&ms).map(|(frame, to_gcrf)| Sample {
                            t: seconds(ms),
                            epoch: at(t0, ms),
                            frame: *frame,
                            to_gcrf: *to_gcrf,
                        })
                    })
                    .chain(std::iter::once(end))
                    .collect();
                (step, grid)
            })
            .collect())
    }

    /// Ends the run at `end`, normally the current [`epoch`](Self::epoch):
    /// every pass still open closes there with `end_truncated`. The passes
    /// are sorted by [`Pass::sort_key`].
    #[must_use]
    pub fn finish(self, end: Epoch) -> Vec<Pass> {
        let mut passes: Vec<Pass> = self
            .objects
            .iter()
            .zip(&self.open)
            .flat_map(|(object, open)| open.iter().map(|p| p.close(object.norad, end, true)))
            .collect();
        passes.sort_by_cached_key(Pass::sort_key);
        passes
    }
}

/// `t0` plus `ms` milliseconds.
fn at(t0: Epoch, ms: i64) -> Epoch {
    #[expect(clippy::cast_precision_loss, reason = "offsets are far below 2^53 ms")]
    let ms = ms as f64;
    t0 + Duration::from_milliseconds(ms)
}

/// `ms` milliseconds in seconds.
fn seconds(ms: i64) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "offsets are far below 2^53 ms")]
    let ms = ms as f64;
    ms / 1000.0
}

/// One sample time of a window's grid.
#[derive(Debug, Clone, Copy)]
struct Sample {
    /// Seconds since the window start.
    t: f64,
    epoch: Epoch,
    frame: SampleFrame,
    /// The TEME→GCRF rotation, for SGP4 truth only.
    to_gcrf: Option<Rotation<Teme, Gcrf>>,
}

/// Where a window's samples come from.
#[derive(Debug, Clone, Copy)]
enum Source<'a, I: Integrator> {
    /// Numerical integration from each object's state.
    Numerical(&'a NumericalPropagator<I>),
    /// SGP4 from each object's elements, rotated from TEME to GCRF.
    Sgp4,
}

/// One object after a window.
struct Advanced {
    /// Its state at the window end and the integrator step to continue
    /// with, or why it was rejected.
    outcome: Result<(State<Gcrf>, Option<f64>), String>,
    /// The sample times evaluated (excluding the window end).
    samples: u64,
    /// Its passes.
    passes: ObjectPasses,
}

/// What every object of one window shares.
struct Window<'a, I: Integrator, S: Sensor> {
    source: Source<'a, I>,
    table: &'a EnvTable,
    /// For each step (ms), its samples, ending with the window end.
    grids: &'a BTreeMap<i64, Vec<Sample>>,
    finder: Finder<'a, S>,
    at_run_start: bool,
}

impl<I: Integrator, S: Sensor> Window<'_, I, S> {
    /// Integrates `object` through `grid`: its states at the samples it
    /// reaches, the integrator step to continue with, and why it stopped
    /// early, if it did.
    fn integrate(
        &self,
        prop: &NumericalPropagator<I>,
        object: &PopObject,
        grid: &[Sample],
    ) -> (Vec<State<Gcrf>>, Option<f64>, Option<String>) {
        let t_out: Vec<Epoch> = grid.iter().map(|s| s.epoch).collect();
        let propagate = |t_out: &[Epoch]| {
            prop.propagate_with_step(
                self.table,
                &object.state,
                &object.body,
                t_out,
                object.next_step_s,
            )
        };
        match propagate(&t_out) {
            Ok((states, next_step_s)) => (states, next_step_s, None),
            Err(e) => {
                // A re-entering object usually takes the integrator down
                // with it. Find the samples it still reaches (bisecting on
                // their count), so its passes close at its last good one.
                let (mut good, mut bad) = (0, t_out.len());
                let mut states = Vec::new();
                while bad - good > 1 {
                    let mid = good + (bad - good) / 2;
                    if let Ok((reached, _)) = propagate(&t_out[..mid]) {
                        good = mid;
                        states = reached;
                    } else {
                        bad = mid;
                    }
                }
                (states, None, Some(e.to_string()))
            }
        }
    }

    /// Propagates one object through the window and finds its passes, or
    /// says why the object failed.
    fn advance(&self, object: &PopObject, sgp4: Option<&Sgp4>, open: &[OpenPass]) -> Advanced {
        let failed = |reason: String| Advanced {
            outcome: Err(reason),
            samples: 0,
            passes: self
                .finder
                .scan(object.norad, &[], open, self.at_run_start, true),
        };
        let Some(step) = step_ms(object.step) else {
            return failed(format!(
                "visibility step {} s is not between 1 ms and 1 day",
                object.step.0
            ));
        };
        let Some(grid) = self.grids.get(&step) else {
            return failed(format!("no samples cached for step {step} ms"));
        };
        let (states, next_step_s, failure) = match self.source {
            Source::Numerical(prop) => self.integrate(prop, object, grid),
            Source::Sgp4 => sgp4_samples(sgp4, grid),
        };
        let low = states
            .iter()
            .position(|s| s.position_km.norm() < REENTRY_RADIUS_KM);
        let good = low.unwrap_or(states.len());
        let nodes: Vec<Node<'_>> = grid
            .iter()
            .zip(&states[..good])
            .map(|(sample, state)| Node::new(sample.t, *state, &sample.frame))
            .collect();
        let rejected = low.is_some() || failure.is_some();
        let passes = self
            .finder
            .scan(object.norad, &nodes, open, self.at_run_start, rejected);
        let reason = match low {
            Some(low) => Some(format!(
                "re-entered: below 100 km altitude at {}",
                states[low].epoch
            )),
            None => failure,
        };
        if let Some(reason) = reason {
            return Advanced {
                outcome: Err(reason),
                samples: 0,
                passes,
            };
        }
        Advanced {
            outcome: Ok((states.last().copied().unwrap_or(object.state), next_step_s)),
            samples: grid.len() as u64 - 1,
            passes,
        }
    }
}

/// The SGP4 states of an object at the samples of `grid`, in GCRF, up to
/// the first sample SGP4 fails at, and why it failed there, if it did.
fn sgp4_samples(
    sgp4: Option<&Sgp4>,
    grid: &[Sample],
) -> (Vec<State<Gcrf>>, Option<f64>, Option<String>) {
    let Some(sgp4) = sgp4 else {
        return (Vec::new(), None, Some("no elements for SGP4".to_owned()));
    };
    let mut states = Vec::with_capacity(grid.len());
    for sample in grid {
        let Some(to_gcrf) = sample.to_gcrf else {
            return (states, None, Some("no TEME rotation cached".to_owned()));
        };
        match sgp4.state_at(sample.epoch) {
            Ok(teme) => {
                let m = to_gcrf.matrix();
                states.push(State::new(
                    sample.epoch,
                    m * teme.position_km,
                    m * teme.velocity_km_s,
                ));
            }
            Err(e) => return (states, None, Some(e.to_string())),
        }
    }
    (states, None, None)
}
