//! Metrics over run records: coverage, gaps between passes and later
//! catalog quality.
//!
//! [`compute`] turns a finished run's [`RunData`] into [`Metrics`];
//! [`compare`] lines two of them up row by row. Times are handled as
//! integer TAI nanoseconds and converted to seconds only for output. Every
//! map is a `BTreeMap`, so the serialized form is byte-stable (ADR 0007),
//! and no value is NaN or infinite.

// Libraries report through return values; only the binaries print.
#![warn(clippy::print_stdout, clippy::print_stderr)]

mod compare;
mod coverage;
mod gaps;
mod sensors;

use std::collections::BTreeMap;

use argus_core::Epoch;
use argus_core::run::RunData;
use serde::Serialize;

pub use compare::{Better, CompareRow, Comparison, Kind, Metric, Scope, compare};
pub use coverage::ClassMetrics;
pub use gaps::GapLengths;
pub use sensors::SensorMetrics;

/// The metrics of one run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Metrics {
    /// The simulated period, end minus start, in seconds.
    pub period_s: f64,
    /// The number of objects in the population, rejected ones included.
    pub objects: usize,
    /// The number of objects that dropped out of the run.
    pub rejected: usize,
    /// Coverage per orbit class, keyed by the ESA class code. Only classes
    /// present in the population appear.
    pub by_class: BTreeMap<String, ClassMetrics>,
    /// Coverage over the whole population.
    pub all: ClassMetrics,
    /// Use of each sensor, keyed by sensor id. Every sensor of the run
    /// appears, with zeros if it saw nothing.
    pub sensors: BTreeMap<String, SensorMetrics>,
}

/// Computes the metrics of a finished run.
///
/// Rejected objects count in the population and in every share's
/// denominator; their passes before rejection count as observations.
/// Passes are clipped to the run period.
#[must_use]
pub fn compute(data: &RunData) -> Metrics {
    let start = ns(data.start);
    let end = ns(data.end).max(start);
    let period = Period { start, end };
    let (by_class, all) = coverage::coverage(data, period);
    Metrics {
        period_s: seconds(end - start),
        objects: data.objects.len(),
        rejected: data.objects.iter().filter(|o| o.rejected.is_some()).count(),
        by_class,
        all,
        sensors: sensors::sensor_use(data, period),
    }
}

/// The run period in TAI nanoseconds.
#[derive(Debug, Clone, Copy)]
struct Period {
    start: i128,
    end: i128,
}

impl Period {
    /// The length of the period in nanoseconds (never negative).
    fn length(self) -> i128 {
        self.end - self.start
    }

    /// The interval `[from, to]` clipped to the period, if anything is left.
    fn clip(self, from: Epoch, to: Epoch) -> Option<(i128, i128)> {
        let a = ns(from).max(self.start);
        let b = ns(to).min(self.end);
        (a <= b).then_some((a, b))
    }
}

/// TAI nanoseconds since the hifitime reference epoch.
fn ns(t: Epoch) -> i128 {
    t.to_tai_duration().total_nanoseconds()
}

/// Nanoseconds to seconds, for output.
#[expect(
    clippy::cast_precision_loss,
    reason = "output in seconds; run spans are far below 2^53 ns"
)]
fn seconds(ns: i128) -> f64 {
    ns as f64 / 1e9
}

/// `num / den`, or 0 when `den` is 0, so no share is ever NaN.
#[expect(
    clippy::cast_precision_loss,
    reason = "counts and spans far below 2^53"
)]
fn share(num: i128, den: i128) -> f64 {
    if den == 0 {
        0.0
    } else {
        num as f64 / den as f64
    }
}

/// Sorts intervals and merges those that overlap or touch.
fn union(mut intervals: Vec<(i128, i128)>) -> Vec<(i128, i128)> {
    intervals.sort_unstable();
    let mut merged: Vec<(i128, i128)> = Vec::with_capacity(intervals.len());
    for (a, b) in intervals {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

/// The total length of disjoint intervals.
fn total(intervals: &[(i128, i128)]) -> i128 {
    intervals.iter().map(|&(a, b)| b - a).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_merges_overlapping_and_touching() {
        let u = union(vec![(5, 6), (0, 2), (2, 3), (1, 1), (7, 9), (8, 8)]);
        assert_eq!(u, [(0, 3), (5, 6), (7, 9)]);
        assert_eq!(total(&u), 6);
    }

    #[test]
    fn share_of_nothing_is_zero() {
        assert!(share(0, 0).abs() < f64::EPSILON);
        assert!((share(1, 4) - 0.25).abs() < f64::EPSILON);
    }
}
