//! Lockstep propagation of a whole catalog, window by window, with
//! visibility counted at each object's sample times.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use argus_core::frame::{Gcrf, Teme};
use argus_core::id::NoradId;
use argus_core::state::State;
use argus_core::units::Seconds;
use argus_core::{Duration, Epoch};
use nalgebra::Matrix3;
use rayon::prelude::*;

use crate::numerical::{Body, EnvTable, Integrator, NumericalPropagator};
use crate::{AstroError, Environment, Sgp4, SiteGeometry};

/// Mean motion above which an orbit counts as LEO (rev/day).
const LEO_MIN_REV_PER_DAY: f64 = 11.25;
/// Mean motion at or below which an orbit counts as GEO or higher (rev/day).
const GEO_MAX_REV_PER_DAY: f64 = 1.1;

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
}

/// A catalog being propagated, plus the objects that dropped out and why.
#[derive(Debug, Clone, Default)]
pub struct Population {
    /// The objects still propagating, in input order.
    pub objects: Vec<PopObject>,
    /// The objects that SGP4, the frame transform or the integrator rejected,
    /// with the reason, in the order they dropped out.
    pub rejected: Vec<(NoradId, String)>,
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
                    })
                };
                init().map_err(|err| (norad, err.to_string()))
            })
            .collect();
        let mut pop = Self::default();
        for result in results {
            match result {
                Ok(object) => pop.objects.push(object),
                Err(rejected) => pop.rejected.push(rejected),
            }
        }
        pop
    }
}

/// Whole milliseconds in `d`, rounded.
fn millis(d: Duration) -> i64 {
    // Windows and steps are far below 2^53 ms.
    #[allow(clippy::cast_possible_truncation)]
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

/// The step of `object` in milliseconds, if it is usable.
fn step_ms(object: &PopObject) -> Option<i64> {
    let ms = millis(Duration::from_seconds(object.step.0));
    (object.step.0.is_finite() && ms > 0).then_some(ms)
}

/// Advances every object of `pop` from `t0` to `t1` and counts the
/// (object, site, sample) triples where a site sees the object.
///
/// Each object is sampled on its own grid `t0, t0 + step, …` over the
/// half-open window `[t0, t1)`: the sample at `t1` belongs to the next
/// window, so consecutive windows chain without counting a boundary twice.
/// The grid restarts at each window's `t0`, so windows should be a whole
/// number of steps long (1 h is, for every default step).
///
/// The environment is sampled once for the window, one GCRF→ITRF rotation
/// is computed per distinct sample time, and the objects propagate in
/// parallel on the current rayon pool. Results are gathered in object order
/// before `pop` changes, so the outcome does not depend on the thread
/// count. Objects whose integration fails, or whose step is not a positive
/// number of milliseconds, move to `pop.rejected`.
///
/// # Errors
///
/// [`AstroError::Integration`] if `t1` is before `t0` or an object's state
/// is not at `t0`; [`AstroError::OutsideCoverage`] or [`AstroError::Anise`]
/// if the data do not cover the window. `pop` is unchanged on error.
// `prop` and `pop` are the names of the public signature.
#[allow(clippy::similar_names)]
pub fn step_window<I: Integrator>(
    env: &Environment,
    prop: &NumericalPropagator<I>,
    pop: &mut Population,
    t0: Epoch,
    t1: Epoch,
    sites: &[SiteGeometry],
) -> Result<WindowStats, AstroError> {
    if t1 < t0 {
        return Err(AstroError::Integration {
            message: format!("window end {t1} is before its start {t0}"),
        });
    }
    if let Some(object) = pop.objects.iter().find(|o| o.state.epoch != t0) {
        return Err(AstroError::Integration {
            message: format!(
                "NORAD {} is at {}, not at the window start {t0}",
                object.norad.0, object.state.epoch
            ),
        });
    }
    let window_ms = millis(t1 - t0);
    let table = EnvTable::sample(env, t0, t1)?;
    let mut dcms: BTreeMap<i64, Matrix3<f64>> = BTreeMap::new();
    for step in pop.objects.iter().filter_map(step_ms) {
        for ms in sample_offsets(step, window_ms) {
            if let Entry::Vacant(slot) = dcms.entry(ms) {
                slot.insert(env.gcrf_to_itrf_dcm(at(t0, ms))?);
            }
        }
    }

    let window = Window {
        prop,
        table: &table,
        dcms: &dcms,
        t0,
        t1,
        length_ms: window_ms,
        sites,
    };
    let results: Vec<Result<Advanced, String>> =
        pop.objects.par_iter().map(|o| window.advance(o)).collect();

    let mut totals = WindowStats::default();
    let mut kept = Vec::with_capacity(pop.objects.len());
    for (object, result) in pop.objects.iter().zip(results) {
        match result {
            Ok(advanced) => {
                totals.samples += advanced.samples;
                totals.visible += advanced.visible;
                kept.push(PopObject {
                    state: advanced.state,
                    ..*object
                });
            }
            Err(reason) => pop.rejected.push((object.norad, reason)),
        }
    }
    pop.objects = kept;
    Ok(totals)
}

/// `t0` plus `ms` milliseconds.
fn at(t0: Epoch, ms: i64) -> Epoch {
    // Offsets are far below 2^53 ms.
    #[allow(clippy::cast_precision_loss)]
    let ms = ms as f64;
    t0 + Duration::from_milliseconds(ms)
}

/// One object after a window.
struct Advanced {
    /// Its state at the window end.
    state: State<Gcrf>,
    /// The sample times evaluated.
    samples: u64,
    /// The (site, sample time) pairs with the object visible.
    visible: u64,
}

/// What every object of one window shares.
struct Window<'a, I: Integrator> {
    prop: &'a NumericalPropagator<I>,
    table: &'a EnvTable,
    /// GCRF→ITRF rotations keyed by milliseconds since `t0`.
    dcms: &'a BTreeMap<i64, Matrix3<f64>>,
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
        let step = step_ms(object).ok_or_else(|| {
            format!(
                "visibility step {} s is not a positive number of milliseconds",
                object.step.0
            )
        })?;
        let offsets: Vec<i64> = sample_offsets(step, self.length_ms).collect();
        let mut t_out: Vec<Epoch> = offsets.iter().map(|&ms| at(self.t0, ms)).collect();
        if self.t1 > self.t0 {
            t_out.push(self.t1);
        }
        let states = self
            .prop
            .propagate(self.table, &object.state, &object.body, &t_out)
            .map_err(|e| e.to_string())?;
        let mut visible = 0_u64;
        for (ms, state) in offsets.iter().zip(&states) {
            let dcm = self
                .dcms
                .get(ms)
                .ok_or_else(|| format!("no GCRF to ITRF rotation cached for offset {ms} ms"))?;
            let r_itrf = dcm * state.position_km;
            visible += self.sites.iter().filter(|site| site.sees(&r_itrf)).count() as u64;
        }
        Ok(Advanced {
            state: states.last().copied().unwrap_or(object.state),
            samples: offsets.len() as u64,
            visible,
        })
    }
}
