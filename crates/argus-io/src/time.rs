//! Times as files and reports write them.

use argus_core::{Duration, Epoch, HifitimeError, ParsingError};

/// `t` in UTC, ISO 8601 to the second (truncated): `2026-11-30T00:00:00Z`.
#[must_use]
pub fn utc(t: Epoch) -> String {
    let (year, month, day, hour, minute, second, _) = t.to_gregorian_utc();
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// `t` as a file time, `i64` TAI nanoseconds since J1900; `None` if it does
/// not fit.
pub(crate) fn file_time(t: Epoch) -> Option<i64> {
    i64::try_from(t.to_tai_duration().total_nanoseconds()).ok()
}

/// The time of the file time `ns`.
pub(crate) fn from_file_time(ns: i64) -> Epoch {
    Epoch::from_tai_duration(Duration::from_total_nanoseconds(i128::from(ns)))
}

/// Why hifitime could not parse a time, in words: `not a valid calendar
/// date`, `hour out of range`, `unknown time scale`.
pub(crate) fn parse_problem(err: &HifitimeError) -> String {
    match err {
        HifitimeError::InvalidGregorianDate => "not a valid calendar date".to_owned(),
        HifitimeError::Parse { source, details } => match source {
            ParsingError::NothingToParse => "empty".to_owned(),
            ParsingError::TimeSystem | ParsingError::UnsupportedTimeSystem => {
                "unknown time scale".to_owned()
            }
            ParsingError::ValueError => match details.strip_prefix("invalid ") {
                Some(field) => format!("{field} out of range"),
                None => "a value is out of range".to_owned(),
            },
            _ if *details == "less than 7 characters" => "too short to be a time".to_owned(),
            _ => "not a date and time".to_owned(),
        },
        HifitimeError::Duration { .. } => "out of the range of times".to_owned(),
        _ => "not a date and time".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    #[test]
    fn parse_problems_are_prose() {
        let problem = |text: &str| parse_problem(&Epoch::from_str(text).unwrap_err());
        assert_eq!(
            problem("2026-13-30T00:00:00 UTC"),
            "not a valid calendar date"
        );
        assert_eq!(
            problem("2026-02-30T00:00:00 UTC"),
            "not a valid calendar date"
        );
        assert_eq!(problem("2026-11-30T25:00:00 UTC"), "hour out of range");
        assert_eq!(problem("2026-11-30T00:00:00 XYZ"), "unknown time scale");
        assert_eq!(problem("garbage"), "not a date and time");
        assert_eq!(problem(""), "too short to be a time");
    }
}
