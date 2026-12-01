//! Coverage per orbit class and over the whole population.

use std::collections::BTreeMap;

use argus_core::run::RunData;
use serde::Serialize;

use crate::revisit::{Distribution, distribution, gaps};
use crate::{Period, share, total, union};

/// Coverage of a set of objects (one orbit class, or all of them).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClassMetrics {
    /// The number of objects, rejected ones included.
    pub objects: usize,
    /// Objects with at least one pass.
    pub seen: usize,
    /// `seen / objects` (0 when there are no objects).
    pub seen_share: f64,
    /// Objects with fewer than two passes after merging overlapping and
    /// touching passes across sensors.
    pub fewer_than_two: usize,
    /// `fewer_than_two / objects` (0 when there are no objects).
    pub fewer_than_two_share: f64,
    /// The mean over objects of the time some sensor sees the object (the
    /// union of its passes) divided by the run period.
    pub visible_time_share: f64,
    /// The interior gaps between merged passes, pooled over the objects;
    /// `None` when there are none.
    pub revisit: Option<Distribution>,
}

/// What one object contributes to its class.
#[derive(Default)]
struct Tally {
    objects: usize,
    seen: usize,
    fewer_than_two: usize,
    visible_ns: i128,
    gaps: Vec<i128>,
}

impl Tally {
    fn add(&mut self, merged: &[(i128, i128)]) {
        self.objects += 1;
        if !merged.is_empty() {
            self.seen += 1;
        }
        if merged.len() < 2 {
            self.fewer_than_two += 1;
        }
        self.visible_ns += total(merged);
        self.gaps.extend(gaps(merged));
    }

    fn finish(self, period: Period) -> ClassMetrics {
        let n = i128::try_from(self.objects).unwrap_or(i128::MAX);
        let count = |c: usize| i128::try_from(c).unwrap_or(i128::MAX);
        ClassMetrics {
            objects: self.objects,
            seen: self.seen,
            seen_share: share(count(self.seen), n),
            fewer_than_two: self.fewer_than_two,
            fewer_than_two_share: share(count(self.fewer_than_two), n),
            visible_time_share: share(self.visible_ns, n.saturating_mul(period.length())),
            revisit: distribution(self.gaps),
        }
    }
}

/// Coverage per class code and over all objects.
pub(crate) fn coverage(
    data: &RunData,
    period: Period,
) -> (BTreeMap<String, ClassMetrics>, ClassMetrics) {
    let mut intervals: BTreeMap<u64, Vec<(i128, i128)>> = BTreeMap::new();
    for p in &data.passes {
        if let Some(iv) = period.clip(p.start, p.end) {
            intervals.entry(p.norad.0).or_default().push(iv);
        }
    }
    let mut classes: BTreeMap<String, Tally> = BTreeMap::new();
    let mut all = Tally::default();
    for o in &data.objects {
        let merged = union(intervals.remove(&o.norad.0).unwrap_or_default());
        classes
            .entry(o.class.code().to_owned())
            .or_default()
            .add(&merged);
        all.add(&merged);
    }
    let by_class = classes
        .into_iter()
        .map(|(code, t)| (code, t.finish(period)))
        .collect();
    (by_class, all.finish(period))
}
