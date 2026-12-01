//! More observation never makes the gap metrics worse: adding a pass to
//! any object never increases the mean wait, the longest-gap percentiles
//! or the time spent in long gaps, in any class or overall.

use argus_core::Epoch;
use argus_core::id::NoradId;
use argus_core::orbit_class::OrbitClass;
use argus_core::pass::{Pass, SensorIndex};
use argus_core::run::{ObjectRecord, RunData, SensorRecord};
use argus_core::scenario::SensorKind;
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km};
use argus_metrics::{ClassMetrics, compute};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestRunner};

const PERIOD_S: f64 = 2.0 * 86_400.0;
const CLASSES: [OrbitClass; 3] = [OrbitClass::Leo, OrbitClass::Meo, OrbitClass::Geo];

fn t0() -> Epoch {
    Epoch::from_gregorian_utc_at_midnight(2026, 12, 1)
}

fn pass(norad: u64, start_s: f64, length_s: f64) -> Pass {
    Pass {
        norad: NoradId(norad),
        sensor: SensorIndex(0),
        start: t0() + start_s,
        end: t0() + start_s + length_s,
        max_elevation: Deg(45.0),
        t_max_elevation: t0() + start_s,
        min_range: Km(1000.0),
        start_truncated: false,
        end_truncated: false,
    }
}

fn data(classes: &[usize], passes: &[(usize, f64, f64)]) -> RunData {
    let mut passes: Vec<Pass> = passes
        .iter()
        .map(|&(o, s, l)| pass(o as u64 + 1, s, l))
        .collect();
    passes.sort_by_key(Pass::sort_key);
    RunData {
        start: t0(),
        end: t0() + PERIOD_S,
        objects: classes
            .iter()
            .enumerate()
            .map(|(i, &c)| ObjectRecord {
                norad: NoradId(i as u64 + 1),
                name: None,
                class: CLASSES[c],
                rejected: None,
            })
            .collect(),
        sensors: vec![SensorRecord {
            id: SensorId("A".to_owned()),
            kind: SensorKind::Radar,
            latitude: Deg(0.0),
            longitude: Deg(0.0),
            altitude: Km(0.0),
        }],
        passes,
    }
}

/// Every gap metric of `after` is at most that of `before`.
fn not_worse(before: &ClassMetrics, after: &ClassMetrics) -> Result<(), TestCaseError> {
    prop_assert!(after.mean_wait_s <= before.mean_wait_s);
    prop_assert!(after.max_gap_median_s <= before.max_gap_median_s);
    prop_assert!(after.max_gap_p95_s <= before.max_gap_p95_s);
    prop_assert!(after.gap_over_1h_share <= before.gap_over_1h_share);
    prop_assert!(after.gap_over_6h_share <= before.gap_over_6h_share);
    Ok(())
}

#[test]
fn adding_a_pass_never_increases_gap_metrics() {
    // Passes may start before the period and end after it (clipping), be
    // zero-length, overlap and touch.
    let span = -3_600.0..PERIOD_S + 3_600.0;
    let length = prop_oneof![Just(0.0), 0.0..1_200.0_f64, 0.0..40_000.0_f64];
    let strategy = (1usize..6)
        .prop_flat_map(move |n| {
            (
                proptest::collection::vec(0usize..CLASSES.len(), n),
                proptest::collection::vec((0..n, span.clone(), length.clone()), 0..12),
                (0..n, span.clone(), length.clone()),
            )
        })
        .boxed();
    let mut runner = TestRunner::new(Config {
        failure_persistence: None,
        // Fixed, so a CI failure can be replayed.
        rng_seed: RngSeed::Fixed(7),
        ..Config::with_cases(500)
    });
    runner
        .run(&strategy, |(classes, passes, extra)| {
            let before = compute(&data(&classes, &passes));
            let mut more = passes.clone();
            more.push(extra);
            let after = compute(&data(&classes, &more));
            not_worse(&before.all, &after.all)?;
            for (class, b) in &before.by_class {
                not_worse(b, &after.by_class[class])?;
            }
            Ok(())
        })
        .unwrap_or_else(|e| panic!("{e}"));
}
