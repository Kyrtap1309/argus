//! "Did you mean" suggestions for misspelt keys, ids and codes.

/// The candidate closest to `typo`, if it is within a few edits: at most
/// one for names up to five characters, two for longer ones. Ties go to
/// the first candidate; case differences count as edits.
pub(crate) fn closest<'a>(
    typo: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let limit = if typo.chars().count() <= 5 { 1 } else { 2 };
    let mut best: Option<(usize, &str)> = None;
    for candidate in candidates {
        let d = distance(typo, candidate);
        if d <= limit && best.is_none_or(|(b, _)| d < b) {
            best = Some((d, candidate));
        }
    }
    best.map(|(_, candidate)| candidate)
}

/// The edit distance between `a` and `b` counting insertions, deletions,
/// substitutions and swaps of adjacent characters (optimal string
/// alignment).
pub(crate) fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    // Three rows of the dynamic-programming table: two back, one back, now.
    let mut two_back: Vec<usize> = vec![0; b.len() + 1];
    let mut one_back: Vec<usize> = (0..=b.len()).collect();
    let mut row: Vec<usize> = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        row[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut d = (one_back[j] + 1)
                .min(row[j - 1] + 1)
                .min(one_back[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(two_back[j - 2] + 1);
            }
            row[j] = d;
        }
        std::mem::swap(&mut two_back, &mut one_back);
        std::mem::swap(&mut one_back, &mut row);
    }
    one_back[b.len()]
}

/// The unknown name and the expected ones in a serde "unknown field" or
/// "unknown variant" message, such as ``unknown field `durration`,
/// expected one of `name`, `duration` ``.
pub(crate) fn unknown_name(message: &str) -> Option<(&str, Vec<&str>)> {
    let rest = message
        .strip_prefix("unknown field `")
        .or_else(|| message.strip_prefix("unknown variant `"))?;
    let (name, rest) = rest.split_once('`')?;
    let expected = rest
        .split_once("expected")
        .map_or_default(|(_, list)| list.split('`').skip(1).step_by(2).collect());
    Some((name, expected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_counts_edits_and_swaps() {
        assert_eq!(distance("", ""), 0);
        assert_eq!(distance("abc", ""), 3);
        assert_eq!(distance("", "abc"), 3);
        assert_eq!(distance("duration", "duration"), 0);
        assert_eq!(distance("durration", "duration"), 1);
        assert_eq!(distance("duraton", "duration"), 1);
        assert_eq!(distance("durxtion", "duration"), 1);
        assert_eq!(distance("nmae", "name"), 1, "a swap is one edit"); // spellchecker:disable-line
        assert_eq!(distance("LOE", "LEO"), 1);
        assert_eq!(distance("kitten", "sitting"), 3);
        assert_eq!(distance("żółw", "żołw"), 1, "characters, not bytes");
    }

    #[test]
    fn closest_picks_the_nearest_within_the_limit() {
        let keys = ["name", "seed", "start", "duration"];
        assert_eq!(closest("durration", keys), Some("duration"));
        assert_eq!(closest("strat", keys), Some("start")); // spellchecker:disable-line
        assert_eq!(closest("sed", keys), Some("seed"));
        assert_eq!(closest("dration", keys), Some("duration"));
        assert_eq!(closest("durxxxon", keys), None, "three edits");
        assert_eq!(closest("colour", keys), None);
        assert_eq!(
            closest("x", ["id", "kind"]),
            None,
            "short names allow one edit"
        );
        assert_eq!(
            closest("ab", ["ax", "ay"]),
            Some("ax"),
            "ties go to the first"
        );
        assert_eq!(closest("abcd", ["abxd", "abcd"]), Some("abcd"));
        assert_eq!(closest("a", std::iter::empty()), None);
    }

    #[test]
    fn unknown_name_reads_serde_messages() {
        assert_eq!(
            unknown_name("unknown field `durration`, expected one of `name`, `duration`"),
            Some(("durration", vec!["name", "duration"]))
        );
        assert_eq!(
            unknown_name("unknown variant `rader`, expected `radar` or `optical`"),
            Some(("rader", vec!["radar", "optical"]))
        );
        assert_eq!(
            unknown_name("unknown field `x`, expected `id`"),
            Some(("x", vec!["id"]))
        );
        assert_eq!(
            unknown_name("unknown field `x`, there are no fields"),
            Some(("x", vec![]))
        );
        assert_eq!(unknown_name("invalid type: string, expected u64"), None);
    }
}
