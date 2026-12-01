//! The window loop: propagate, find passes, release events in order.

use argus_astro::numerical::NumericalPropagator;
use argus_astro::{Environment, WindowOutput};
use argus_core::pass::Pass;
use argus_core::run::RunData;
use argus_core::scenario::TruthModel;

use crate::build::{EngineError, Prepared, mark_rejected, window_end};
use crate::event::{Event, EventQueue, EventSink};

/// Counts of a run that its [`RunData`] does not hold. Like the results,
/// they do not depend on the thread count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunStats {
    /// The (object, sample time) pairs evaluated, summed over the windows,
    /// by the objects that survived each window.
    pub samples: u64,
}

/// Runs `prepared` from its start to its end, window by window, and passes
/// every event to `sink` in [`Event::key`] order.
///
/// Each window pushes a `WindowStart`, advances the population (numerical
/// or SGP4 truth), pushes a `PassStart` for every pass that started and a
/// `PassEnd` for every pass that ended, and releases the events before the
/// window end. At the run end the passes still open close there with
/// `end_truncated`, and the queue drains. The last window is shorter if the
/// duration is not a whole number of windows. Objects that drop out during
/// the run get their [`argus_core::run::ObjectRecord::rejected`] reason.
///
/// # Errors
///
/// [`EngineError::Window`] if a window fails, for example when the data do
/// not cover it.
pub fn run(
    prepared: Prepared,
    env: &Environment,
    sink: &mut dyn EventSink,
) -> Result<RunData, EngineError> {
    run_with_stats(prepared, env, sink).map(|(data, _)| data)
}

/// [`run`], also returning the [`RunStats`].
///
/// # Errors
///
/// As for [`run`].
pub fn run_with_stats(
    prepared: Prepared,
    env: &Environment,
    sink: &mut dyn EventSink,
) -> Result<(RunData, RunStats), EngineError> {
    let Prepared {
        start,
        end,
        truth,
        config,
        mut population,
        sensors,
        mut objects,
        sensor_records,
    } = prepared;
    let propagator = NumericalPropagator::truth();
    let mut queue = EventQueue::new();
    let mut passes: Vec<Pass> = Vec::new();
    let mut stats = RunStats::default();
    let mut t0 = start;
    while t0 < end {
        let t1 = window_end(t0, config.window, end);
        queue.push(Event::WindowStart { t: t0 });
        let advanced = match truth {
            TruthModel::Numerical => population.advance(env, &propagator, t1, &sensors, &config),
            TruthModel::Sgp4 => population.advance_sgp4(env, t1, &sensors, &config),
        };
        let WindowOutput {
            stats: window,
            started,
            closed,
            rejected,
        } = advanced.map_err(|reason| EngineError::Window {
            start: t0,
            end: t1,
            reason,
        })?;
        stats.samples += window.samples;
        for (norad, sensor, t) in started {
            queue.push(Event::PassStart { t, norad, sensor });
        }
        for pass in closed {
            queue.push(Event::PassEnd { pass });
        }
        for (norad, reason) in &rejected {
            mark_rejected(&mut objects, *norad, reason);
        }
        release(queue.pop_until(t1), &mut passes, sink);
        t0 = t1;
    }
    for pass in population.finish(end) {
        queue.push(Event::PassEnd { pass });
    }
    release(queue.drain(), &mut passes, sink);
    passes.sort_by_key(Pass::sort_key);
    let data = RunData {
        start,
        end,
        objects,
        sensors: sensor_records,
        passes,
    };
    Ok((data, stats))
}

/// Hands `events` to `sink` and keeps the pass of every `PassEnd`.
fn release(events: impl Iterator<Item = Event>, passes: &mut Vec<Pass>, sink: &mut dyn EventSink) {
    for event in events {
        if let Event::PassEnd { pass } = &event {
            passes.push(*pass);
        }
        sink.on_event(&event);
    }
}
