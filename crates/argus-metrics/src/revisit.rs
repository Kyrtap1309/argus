//! Revisit: the gaps between consecutive merged passes of an object.

use serde::Serialize;

use crate::seconds;

/// Lower edges of the gap histogram bins, in seconds. The last bin is
/// open-ended. Fixed edges keep two runs comparable.
const BIN_EDGES_S: [i128; 10] = [0, 60, 300, 900, 1_800, 3_600, 7_200, 14_400, 28_800, 86_400];

const NS_PER_S: i128 = 1_000_000_000;

/// The distribution of revisit gaps, pooled over a set of objects.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Distribution {
    /// The number of gaps.
    pub count: usize,
    /// The nearest-rank median gap, in seconds.
    pub median_s: f64,
    /// The nearest-rank 95th-percentile gap, in seconds.
    pub p95_s: f64,
    /// The longest gap, in seconds.
    pub max_s: f64,
    /// Gap counts per bin as `(lower_edge_s, count)`, always ten bins with
    /// lower edges 0, 60, 300, 900, 1 800, 3 600, 7 200, 14 400, 28 800 and
    /// 86 400 s; a gap falls in the bin with the largest lower edge not
    /// above it, and the last bin is open-ended.
    pub histogram: Vec<(f64, usize)>,
}

/// The interior gaps (in ns) between consecutive disjoint, sorted
/// intervals. The run edges never count.
pub(crate) fn gaps(merged: &[(i128, i128)]) -> impl Iterator<Item = i128> + '_ {
    merged.windows(2).map(|w| w[1].0 - w[0].1)
}

/// The distribution of `gaps` (in ns), or `None` if there are none.
pub(crate) fn distribution(mut gaps: Vec<i128>) -> Option<Distribution> {
    gaps.sort_unstable();
    let max = *gaps.last()?;
    let mut histogram: Vec<(f64, usize)> = BIN_EDGES_S
        .iter()
        .map(|&e| (seconds(e * NS_PER_S), 0))
        .collect();
    for &g in &gaps {
        let bin = BIN_EDGES_S
            .iter()
            .rposition(|&e| e * NS_PER_S <= g)
            .unwrap_or(0);
        histogram[bin].1 += 1;
    }
    Some(Distribution {
        count: gaps.len(),
        median_s: seconds(nearest_rank(&gaps, 50)),
        p95_s: seconds(nearest_rank(&gaps, 95)),
        max_s: seconds(max),
        histogram,
    })
}

/// The nearest-rank `percent`-th percentile of a sorted, non-empty slice:
/// the element of rank `ceil(percent / 100 * n)` (at least 1).
fn nearest_rank(sorted: &[i128], percent: usize) -> i128 {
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
    }

    #[test]
    fn no_gaps_no_distribution() {
        assert!(distribution(Vec::new()).is_none());
        assert_eq!(gaps(&[(0, 1)]).count(), 0);
    }

    #[test]
    fn gap_on_an_edge_falls_in_the_upper_bin() {
        let d = distribution(vec![60 * NS_PER_S, 60 * NS_PER_S - 1]).expect("gaps");
        assert_eq!(d.histogram[0].1, 1);
        assert_eq!(d.histogram[1].1, 1);
    }
}
