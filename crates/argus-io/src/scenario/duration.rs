//! Scenario durations: a positive whole number and one unit, no space, such
//! as `"40s"`, `"2m"`, `"36h"` or `"7d"`.

use std::fmt;
use std::time::Duration;

/// The units, largest first, with their length in seconds.
const UNITS: [(char, u64); 4] = [('d', 86_400), ('h', 3_600), ('m', 60), ('s', 1)];

/// Why a duration string was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DurationError {
    /// Not `<digits><unit>` with a unit of `s`, `m`, `h` or `d`.
    Format,
    /// Zero.
    Zero,
    /// Too long to represent.
    Overflow,
}

impl fmt::Display for DurationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Format => "expected a whole number followed by s, m, h or d, with no space",
            Self::Zero => "it must be positive",
            Self::Overflow => "it is too long",
        })
    }
}

/// Parses `<digits><unit>`.
pub(crate) fn parse(text: &str) -> Result<Duration, DurationError> {
    let mut chars = text.chars();
    let unit = chars.next_back().ok_or(DurationError::Format)?;
    let digits = chars.as_str();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DurationError::Format);
    }
    let (_, unit_s) = UNITS
        .iter()
        .find(|(name, _)| *name == unit)
        .ok_or(DurationError::Format)?;
    let count: u64 = digits.parse().map_err(|_| DurationError::Overflow)?;
    let seconds = count.checked_mul(*unit_s).ok_or(DurationError::Overflow)?;
    if seconds == 0 {
        return Err(DurationError::Zero);
    }
    Ok(Duration::from_secs(seconds))
}

/// `duration` in the largest unit that divides it, such as `"1h"`; whole
/// seconds only (every parsed duration is).
pub(crate) fn format(duration: Duration) -> String {
    let seconds = duration.as_secs();
    UNITS
        .iter()
        .find(|(_, unit_s)| seconds > 0 && seconds.is_multiple_of(*unit_s))
        .map_or_else(
            || format!("{seconds}s"),
            |(name, unit_s)| format!("{}{name}", seconds / unit_s),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_whole_numbers_with_a_unit() {
        let cases = [
            ("40s", 40),
            ("1s", 1),
            ("2m", 120),
            ("36h", 129_600),
            ("7d", 604_800),
            ("0600s", 600),
        ];
        for (text, seconds) in cases {
            assert_eq!(parse(text), Ok(Duration::from_secs(seconds)), "{text}");
        }
    }

    #[test]
    fn rejects_other_forms() {
        let malformed = [
            "", "s", "40", "40 s", " 40s", "40s ", "-3h", "+3h", "1.5h", "1h30m", "3w", "3H",
            "3ms", "1e3s", "４0s",
        ];
        for text in malformed {
            assert_eq!(parse(text), Err(DurationError::Format), "{text:?}");
        }
    }

    #[test]
    fn rejects_zero_and_overflow() {
        assert_eq!(parse("0s"), Err(DurationError::Zero));
        assert_eq!(parse("000d"), Err(DurationError::Zero));
        assert_eq!(parse("99999999999999999999s"), Err(DurationError::Overflow));
        assert_eq!(parse("18446744073709551615d"), Err(DurationError::Overflow));
    }

    #[test]
    fn formats_in_the_largest_dividing_unit() {
        assert_eq!(format(Duration::from_hours(1)), "1h");
        assert_eq!(format(Duration::from_mins(7)), "7m");
        assert_eq!(format(Duration::from_secs(90)), "90s");
        assert_eq!(format(Duration::from_hours(168)), "7d");
    }
}
