//! Row-by-row comparison of two runs' metrics.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Serialize, Serializer};

use crate::{ClassMetrics, Metrics};

/// Two runs' metrics side by side.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Comparison {
    /// The rows, in the order described at [`compare`].
    pub rows: Vec<CompareRow>,
}

impl Comparison {
    /// The row of `metric` for `scope`, if the comparison has one.
    #[must_use]
    pub fn row(&self, scope: &Scope, metric: Metric) -> Option<&CompareRow> {
        self.rows
            .iter()
            .find(|r| r.metric == metric && &r.scope == scope)
    }
}

/// What a row is about. Serialized as `"all"`, `{"class": "LEO"}` or
/// `{"sensor": "<id>"}`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// The whole population.
    All,
    /// One orbit class, by ESA code.
    Class(String),
    /// One sensor, by id.
    Sensor(String),
}

/// A compared metric. Serialized as its field name in `metrics.json`
/// (`seen_share`, `mean_wait_s`, …; `passes` for a sensor's pass count).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Metric {
    /// [`ClassMetrics::seen_share`].
    SeenShare,
    /// [`ClassMetrics::fewer_than_two_share`].
    FewerThanTwoShare,
    /// [`ClassMetrics::visible_time_share`].
    VisibleTimeShare,
    /// [`ClassMetrics::mean_wait_s`].
    MeanWait,
    /// [`ClassMetrics::max_gap_median_s`].
    MaxGapMedian,
    /// [`ClassMetrics::max_gap_p95_s`].
    MaxGapP95,
    /// [`ClassMetrics::gap_over_1h_share`].
    GapOver1h,
    /// [`ClassMetrics::gap_over_6h_share`].
    GapOver6h,
    /// A sensor's pass count, [`SensorMetrics::passes`].
    ///
    /// [`SensorMetrics::passes`]: crate::SensorMetrics::passes
    Passes,
}

/// What a metric's values are, which decides how they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A fraction in `[0, 1]`.
    Share,
    /// Seconds.
    Duration,
    /// A whole number.
    Count,
}

/// Which way a metric improves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Better {
    /// Smaller values are better (waits, gaps).
    Lower,
    /// Larger values are better (seen, visible).
    Higher,
}

impl Metric {
    /// The metrics compared for `all` and for each class, in row order.
    pub const CLASS: [Metric; 8] = [
        Metric::SeenShare,
        Metric::FewerThanTwoShare,
        Metric::VisibleTimeShare,
        Metric::MeanWait,
        Metric::MaxGapMedian,
        Metric::MaxGapP95,
        Metric::GapOver1h,
        Metric::GapOver6h,
    ];

    /// The field name in `metrics.json`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Metric::SeenShare => "seen_share",
            Metric::FewerThanTwoShare => "fewer_than_two_share",
            Metric::VisibleTimeShare => "visible_time_share",
            Metric::MeanWait => "mean_wait_s",
            Metric::MaxGapMedian => "max_gap_median_s",
            Metric::MaxGapP95 => "max_gap_p95_s",
            Metric::GapOver1h => "gap_over_1h_share",
            Metric::GapOver6h => "gap_over_6h_share",
            Metric::Passes => "passes",
        }
    }

    /// What the values are.
    #[must_use]
    pub fn kind(self) -> Kind {
        match self {
            Metric::SeenShare
            | Metric::FewerThanTwoShare
            | Metric::VisibleTimeShare
            | Metric::GapOver1h
            | Metric::GapOver6h => Kind::Share,
            Metric::MeanWait | Metric::MaxGapMedian | Metric::MaxGapP95 => Kind::Duration,
            Metric::Passes => Kind::Count,
        }
    }

    /// Which way the metric improves; `None` for pass counts, where more is
    /// neither better nor worse in itself.
    #[must_use]
    pub fn better(self) -> Option<Better> {
        match self {
            Metric::SeenShare | Metric::VisibleTimeShare => Some(Better::Higher),
            Metric::FewerThanTwoShare
            | Metric::MeanWait
            | Metric::MaxGapMedian
            | Metric::MaxGapP95
            | Metric::GapOver1h
            | Metric::GapOver6h => Some(Better::Lower),
            Metric::Passes => None,
        }
    }

    /// The value in a class's metrics; `None` for a sensor metric.
    fn of(self, c: &ClassMetrics) -> Option<f64> {
        Some(match self {
            Metric::SeenShare => c.seen_share,
            Metric::FewerThanTwoShare => c.fewer_than_two_share,
            Metric::VisibleTimeShare => c.visible_time_share,
            Metric::MeanWait => c.mean_wait_s,
            Metric::MaxGapMedian => c.max_gap_median_s,
            Metric::MaxGapP95 => c.max_gap_p95_s,
            Metric::GapOver1h => c.gap_over_1h_share,
            Metric::GapOver6h => c.gap_over_6h_share,
            Metric::Passes => return None,
        })
    }
}

impl fmt::Display for Metric {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl Serialize for Metric {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

/// One metric in both runs. A value a run does not have (a class or sensor
/// absent from it) is `None`, serialized as `null`, never 0.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompareRow {
    /// What the row is about.
    pub scope: Scope,
    /// The metric.
    pub metric: Metric,
    /// The value in run a, if it has one.
    pub a: Option<f64>,
    /// The value in run b, if it has one.
    pub b: Option<f64>,
    /// `b - a`, when both are present.
    pub delta: Option<f64>,
    /// `100 * (b - a) / a`, in percent, when both are present, `a` is not 0
    /// and the metric is not a share (a relative change of a percentage
    /// reads as something it is not).
    pub delta_pct: Option<f64>,
}

impl CompareRow {
    fn new(scope: Scope, metric: Metric, a: Option<f64>, b: Option<f64>) -> Self {
        let both = a.zip(b);
        Self {
            scope,
            metric,
            a,
            b,
            delta: both.map(|(a, b)| b - a),
            delta_pct: both
                .filter(|&(a, _)| a != 0.0 && metric.kind() != Kind::Share)
                .map(|(a, b)| 100.0 * (b - a) / a),
        }
    }
}

/// Compares run `a` with run `b`.
///
/// Rows come in a fixed order: for `all`, then each class present in
/// either run (by class code), the metrics of [`Metric::CLASS`]; then, for
/// each sensor id present in either run, its pass count. A class or sensor
/// missing from one run has no value there.
#[must_use]
pub fn compare(a: &Metrics, b: &Metrics) -> Comparison {
    let mut rows = Vec::new();
    let mut class_rows = |scope: Scope, ca: Option<&ClassMetrics>, cb: Option<&ClassMetrics>| {
        for metric in Metric::CLASS {
            rows.push(CompareRow::new(
                scope.clone(),
                metric,
                ca.and_then(|c| metric.of(c)),
                cb.and_then(|c| metric.of(c)),
            ));
        }
    };
    class_rows(Scope::All, Some(&a.all), Some(&b.all));
    let classes: BTreeSet<&String> = a.by_class.keys().chain(b.by_class.keys()).collect();
    for class in classes {
        class_rows(
            Scope::Class(class.clone()),
            a.by_class.get(class),
            b.by_class.get(class),
        );
    }
    let sensors: BTreeSet<&String> = a.sensors.keys().chain(b.sensors.keys()).collect();
    for id in sensors {
        let passes = |m: &Metrics| m.sensors.get(id).map(|s| count(s.passes));
        rows.push(CompareRow::new(
            Scope::Sensor(id.clone()),
            Metric::Passes,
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
