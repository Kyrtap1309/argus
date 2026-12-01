//! Row-by-row comparison of two runs' metrics.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::{ClassMetrics, Metrics};

/// Two runs' metrics side by side.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Comparison {
    /// The rows, in the order described at [`compare`].
    pub rows: Vec<CompareRow>,
}

/// One metric in both runs. A value a run does not have (a class or sensor
/// absent from it) is `None`, serialized as `null`, never 0.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompareRow {
    /// A dotted name such as `all.seen_share`, `LEO.mean_wait_s` or
    /// `sensor.<id>.passes`.
    pub metric: String,
    /// The value in run a, if it has one.
    pub a: Option<f64>,
    /// The value in run b, if it has one.
    pub b: Option<f64>,
    /// `b - a`, when both are present.
    pub delta: Option<f64>,
    /// `100 * (b - a) / a`, in percent, when both are present and `a` is
    /// not 0.
    pub delta_pct: Option<f64>,
}

impl CompareRow {
    fn new(metric: String, a: Option<f64>, b: Option<f64>) -> Self {
        let both = a.zip(b);
        Self {
            metric,
            a,
            b,
            delta: both.map(|(a, b)| b - a),
            delta_pct: both
                .filter(|&(a, _)| a != 0.0)
                .map(|(a, b)| 100.0 * (b - a) / a),
        }
    }
}

/// Reads one compared value from a class's metrics.
type Getter = fn(&ClassMetrics) -> f64;

/// The time-in-long-gaps share for the threshold `s`, or 0 if it is not
/// reported (it always is).
fn over(c: &ClassMetrics, s: f64) -> f64 {
    c.gap_over_share
        .iter()
        .find(|&&(t, _)| t.to_bits() == s.to_bits())
        .map_or(0.0, |&(_, share)| share)
}

/// The per-class metrics compared, with their row-name suffixes.
const CLASS_ROWS: [(&str, Getter); 8] = [
    ("seen_share", |c| c.seen_share),
    ("fewer_than_two_share", |c| c.fewer_than_two_share),
    ("visible_time_share", |c| c.visible_time_share),
    ("mean_wait_s", |c| c.mean_wait_s),
    ("max_gap_median_s", |c| c.max_gap_median_s),
    ("max_gap_p95_s", |c| c.max_gap_p95_s),
    ("gap_over_1h_share", |c| over(c, 3_600.0)),
    ("gap_over_6h_share", |c| over(c, 21_600.0)),
];

/// Compares run `a` with run `b`.
///
/// Rows come in a fixed order: for `all`, then each class present in
/// either run (by class code), the seen share, fewer-than-two share,
/// visible time share, mean wait, median and 95th percentile of the
/// longest gap per object, and the shares of time in gaps over 1 h and
/// over 6 h; then, for each sensor id present in either run, its pass
/// count. A class or sensor missing from one run has no value there.
#[must_use]
pub fn compare(a: &Metrics, b: &Metrics) -> Comparison {
    let mut rows = Vec::new();
    let mut class_rows = |scope: &str, ca: Option<&ClassMetrics>, cb: Option<&ClassMetrics>| {
        for (name, get) in CLASS_ROWS {
            rows.push(CompareRow::new(
                format!("{scope}.{name}"),
                ca.map(get),
                cb.map(get),
            ));
        }
    };
    class_rows("all", Some(&a.all), Some(&b.all));
    let classes: BTreeSet<&String> = a.by_class.keys().chain(b.by_class.keys()).collect();
    for class in classes {
        class_rows(class, a.by_class.get(class), b.by_class.get(class));
    }
    let sensors: BTreeSet<&String> = a.sensors.keys().chain(b.sensors.keys()).collect();
    for id in sensors {
        let passes = |m: &Metrics| m.sensors.get(id).map(|s| count(s.passes));
        rows.push(CompareRow::new(
            format!("sensor.{id}.passes"),
            passes(a),
            passes(b),
        ));
    }
    Comparison { rows }
}

#[expect(clippy::cast_precision_loss, reason = "pass counts are far below 2^53")]
fn count(n: usize) -> f64 {
    n as f64
}
