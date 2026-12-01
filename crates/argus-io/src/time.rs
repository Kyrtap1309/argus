//! Times as files and reports write them.

use argus_core::{Duration, Epoch};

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
