//! Coverage per orbit class and over the whole population.

use std::collections::BTreeMap;

use argus_core::run::RunData;
use serde::Serialize;

use crate::gaps::{self, GapLengths, LONG_GAP_S, NS_PER_S, nearest_rank};
use crate::{Period, seconds, share, total, union};

/// Coverage of a set of objects (one orbit class, or all of them).
///
/// The gap metrics use each object's unobserved stretches over the run
/// period, the stretches before its first pass and after its last one
/// included; an object never seen has one gap, the whole period. Passes of
/// different sensors that overlap or touch count as one.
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
    /// The mean wait, in seconds: from a random instant of the period and a
    /// random object, the time until some sensor next sees it, with an
    /// unseen stretch at the end of the period counted up to the end. It is
    /// `Σ g² / (2 · objects · period)` over every gap `g` of every object
    /// (0 when there are no objects or the period is empty).
    pub mean_wait_s: f64,
    /// The nearest-rank median over objects of each object's longest gap,
    /// in seconds (0 when there are no objects).
    pub max_gap_median_s: f64,
    /// The nearest-rank 95th percentile over objects of each object's
    /// longest gap, in seconds (0 when there are no objects).
    pub max_gap_p95_s: f64,
    /// The time spent in long gaps, as `(threshold_s, share)` for the
    /// thresholds 3 600 s and 21 600 s: the summed length of the gaps
    /// longer than the threshold divided by `objects · period` (0 when
    /// that is 0).
    pub gap_over_share: Vec<(f64, f64)>,
    /// The gap count by length: the interior gaps between merged passes,
    /// pooled over the objects; `None` when there are none.
    pub gap_lengths: Option<GapLengths>,
}

/// What one object contributes to its class.
#[derive(Default)]
struct Tally {
    objects: usize,
    seen: usize,
    fewer_than_two: usize,
    visible_ns: i128,
    /// The sum of squared gaps, in ns².
    squared_gaps: i128,
    /// Each object's longest gap.
    max_gaps: Vec<i128>,
    /// The summed length of gaps longer than each of [`LONG_GAP_S`].
    long_gaps: [i128; LONG_GAP_S.len()],
    interior: Vec<i128>,
}

impl Tally {
    fn add(&mut self, merged: &[(i128, i128)], period: Period) {
        self.objects += 1;
        if !merged.is_empty() {
            self.seen += 1;
        }
        if merged.len() < 2 {
            self.fewer_than_two += 1;
        }
        self.visible_ns += total(merged);
        let all = gaps::all(merged, period);
        for &g in &all {
            self.squared_gaps = self.squared_gaps.saturating_add(g.saturating_mul(g));
            for (sum, threshold) in self.long_gaps.iter_mut().zip(LONG_GAP_S) {
                if g > threshold * NS_PER_S {
                    *sum += g;
                }
            }
        }
        self.max_gaps.push(all.iter().copied().max().unwrap_or(0));
        self.interior.extend(gaps::interior(merged));
    }

    fn finish(mut self, period: Period) -> ClassMetrics {
        let n = i128::try_from(self.objects).unwrap_or(i128::MAX);
        let count = |c: usize| i128::try_from(c).unwrap_or(i128::MAX);
        let exposure = n.saturating_mul(period.length());
        self.max_gaps.sort_unstable();
        ClassMetrics {
            objects: self.objects,
            seen: self.seen,
            seen_share: share(count(self.seen), n),
            fewer_than_two: self.fewer_than_two,
            fewer_than_two_share: share(count(self.fewer_than_two), n),
            visible_time_share: share(self.visible_ns, exposure),
            // Σ g² / (2 N T) is in ns; `share` keeps it finite.
            mean_wait_s: share(self.squared_gaps, exposure.saturating_mul(2)) / 1e9,
            max_gap_median_s: seconds(nearest_rank(&self.max_gaps, 50)),
            max_gap_p95_s: seconds(nearest_rank(&self.max_gaps, 95)),
            gap_over_share: LONG_GAP_S
                .iter()
                .zip(self.long_gaps)
                .map(|(&t, sum)| (seconds(t * NS_PER_S), share(sum, exposure)))
                .collect(),
            gap_lengths: gaps::lengths(&self.interior),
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
            .add(&merged, period);
        all.add(&merged, period);
    }
    let by_class = classes
        .into_iter()
        .map(|(code, t)| (code, t.finish(period)))
        .collect();
    (by_class, all.finish(period))
}
