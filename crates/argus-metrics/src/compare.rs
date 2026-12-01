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

/// One metric in both runs.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompareRow {
    /// A dotted name such as `all.seen_share`, `LEO.revisit_median_s` or
    /// `sensor.<id>.passes`.
    pub metric: String,
    /// The value in run a.
    pub a: f64,
    /// The value in run b.
    pub b: f64,
    /// `b - a`.
    pub delta: f64,
    /// `100 * (b - a) / a`, in percent; `None` when `a` is 0.
    pub delta_pct: Option<f64>,
}

impl CompareRow {
    fn new(metric: String, a: f64, b: f64) -> Self {
        let delta = b - a;
        let delta_pct = if a == 0.0 {
            None
        } else {
            Some(100.0 * delta / a)
        };
        Self {
            metric,
            a,
            b,
            delta,
            delta_pct,
        }
    }
}

/// Reads one compared value from a class's metrics.
type Getter = fn(&ClassMetrics) -> f64;

/// The per-class metrics compared, with their row-name suffixes.
const CLASS_ROWS: [(&str, Getter); 5] = [
    ("seen_share", |c| c.seen_share),
    ("fewer_than_two_share", |c| c.fewer_than_two_share),
    ("visible_time_share", |c| c.visible_time_share),
    ("revisit_median_s", |c| {
        c.revisit.as_ref().map_or(0.0, |r| r.median_s)
    }),
    ("revisit_p95_s", |c| {
        c.revisit.as_ref().map_or(0.0, |r| r.p95_s)
    }),
];

/// Compares run `a` with run `b`.
///
/// Rows come in a fixed order: for `all`, then each class present in
/// either run (by class code), the seen share, fewer-than-two share,
/// visible time share, revisit median and revisit p95; then, for each
/// sensor id present in either run, its pass count. A class or sensor
/// missing from one run counts as zero there, and so does a revisit
/// median or p95 of a class with no gaps (where `revisit` is `None`).
#[must_use]
pub fn compare(a: &Metrics, b: &Metrics) -> Comparison {
    let mut rows = Vec::new();
    let mut class_rows = |scope: &str, ca: Option<&ClassMetrics>, cb: Option<&ClassMetrics>| {
        for (name, get) in CLASS_ROWS {
            rows.push(CompareRow::new(
                format!("{scope}.{name}"),
                ca.map_or(0.0, get),
                cb.map_or(0.0, get),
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
        let passes = |m: &Metrics| m.sensors.get(id).map_or(0.0, |s| count(s.passes));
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
