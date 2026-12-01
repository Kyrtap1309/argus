//! The unobserved stretches of an object's run period, and what is made
//! of them: the mean wait, the longest gap and the time in long gaps
//! (spec §4), plus the histogram of interior gap lengths.

use serde::Serialize;

use crate::{Period, seconds};

/// Lower edges of the gap-length histogram bins, in seconds. The last bin
/// is open-ended. Fixed edges keep two runs comparable.
const BIN_EDGES_S: [i128; 10] = [0, 60, 300, 900, 1_800, 3_600, 7_200, 14_400, 28_800, 86_400];

/// The gap lengths, in seconds, above which the time spent in gaps is
/// reported (1 h and 6 h), in the order of
/// [`ClassMetrics::gap_over_1h_share`] and [`ClassMetrics::gap_over_6h_share`].
///
/// [`ClassMetrics::gap_over_1h_share`]: crate::ClassMetrics::gap_over_1h_share
/// [`ClassMetrics::gap_over_6h_share`]: crate::ClassMetrics::gap_over_6h_share
pub(crate) const LONG_GAP_S: [i128; 2] = [3_600, 21_600];

pub(crate) const NS_PER_S: i128 = 1_000_000_000;

/// The gap count by length: the interior gaps (between consecutive merged
/// passes of an object, run edges excluded), pooled over a set of objects.
///
/// It says how often gaps of a given length occur, not how long a random
/// instant waits for the next pass (a long gap is one count but most of
/// the waiting); for that see [`ClassMetrics::mean_wait_s`].
///
/// [`ClassMetrics::mean_wait_s`]: crate::ClassMetrics::mean_wait_s
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GapLengths {
    /// The number of interior gaps.
    pub count: usize,
    /// The longest interior gap, in seconds.
    pub max_s: f64,
    /// Gap counts per bin as `(lower_edge_s, count)`, always ten bins with
    /// lower edges 0, 60, 300, 900, 1 800, 3 600, 7 200, 14 400, 28 800 and
    /// 86 400 s; a gap falls in the bin with the largest lower edge not
    /// above it, and the last bin is open-ended.
    pub histogram: Vec<(f64, usize)>,
}

/// The interior gaps (in ns) between consecutive disjoint, sorted
/// intervals. The run edges never count.
pub(crate) fn interior(merged: &[(i128, i128)]) -> impl Iterator<Item = i128> + '_ {
    merged.windows(2).map(|w| w[1].0 - w[0].1)
}

/// Every unobserved stretch (in ns) of the period given the disjoint,
/// sorted, clipped intervals `merged`: from the start to the first pass,
/// between passes, and from the last pass to the end. Zero-length gaps are
/// dropped; an object with no passes has one gap, the whole period.
pub(crate) fn all(merged: &[(i128, i128)], period: Period) -> Vec<i128> {
    let mut out = Vec::with_capacity(merged.len() + 1);
    let mut from = period.start;
    for &(a, b) in merged {
        out.push(a - from);
        from = b;
    }
    out.push(period.end - from);
    out.retain(|&g| g > 0);
    out
}

/// The gap-length histogram of interior `gaps` (in ns), or `None` if there
/// are none.
pub(crate) fn lengths(gaps: &[i128]) -> Option<GapLengths> {
    let max = *gaps.iter().max()?;
    let mut histogram: Vec<(f64, usize)> = BIN_EDGES_S
        .iter()
        .map(|&e| (seconds(e * NS_PER_S), 0))
        .collect();
    for &g in gaps {
        let bin = BIN_EDGES_S
            .iter()
            .rposition(|&e| e * NS_PER_S <= g)
            .unwrap_or(0);
        histogram[bin].1 += 1;
    }
    Some(GapLengths {
        count: gaps.len(),
        max_s: seconds(max),
        histogram,
    })
}

/// The nearest-rank `percent`-th percentile of a sorted slice: the element
/// of rank `ceil(percent / 100 * n)` (at least 1); 0 for an empty slice.
pub(crate) fn nearest_rank(sorted: &[i128], percent: usize) -> i128 {
    if sorted.is_empty() {
        return 0;
    }
    let rank = (percent * sorted.len()).div_ceil(100).max(1);
    sorted[rank.min(sorted.len()) - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_examples() {
        let v: Vec<i128> = (1..=20).collect();
        assert_eq!(nearest_rank(&v, 50), 10);
        assert_eq!(nearest_rank(&v, 95), 19);
        assert_eq!(nearest_rank(&v, 100), 20);
        assert_eq!(nearest_rank(&[7], 50), 7);
        assert_eq!(nearest_rank(&[1, 2], 95), 2);
        assert_eq!(nearest_rank(&[], 50), 0);
    }

    #[test]
    fn no_gaps_no_histogram() {
        assert!(lengths(&[]).is_none());
        assert_eq!(interior(&[(0, 1)]).count(), 0);
    }

    #[test]
    fn gap_on_an_edge_falls_in_the_upper_bin() {
        let d = lengths(&[60 * NS_PER_S, 60 * NS_PER_S - 1]).expect("gaps");
        assert_eq!(d.histogram[0].1, 1);
        assert_eq!(d.histogram[1].1, 1);
    }

    #[test]
    fn all_gaps_include_the_edges_and_drop_empty_ones() {
        let p = Period { start: 0, end: 100 };
        assert_eq!(all(&[], p), [100]);
        assert_eq!(all(&[(10, 20), (50, 60)], p), [10, 30, 40]);
        assert_eq!(all(&[(0, 20), (50, 100)], p), [30]);
        assert_eq!(all(&[(0, 100)], p), Vec::<i128>::new());
        assert_eq!(all(&[], Period { start: 5, end: 5 }), Vec::<i128>::new());
    }
}
