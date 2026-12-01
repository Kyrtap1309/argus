//! The records of a finished run, shared by the engine that produces them,
//! the files that store them and the metrics computed from them.

use std::fmt;

use hifitime::Epoch;

use crate::id::NoradId;
use crate::orbit_class::OrbitClass;
use crate::pass::Pass;
use crate::scenario::SensorKind;
use crate::sensor::SensorId;
use crate::units::{Deg, Km};

/// The altitude below which an object has re-entered (km): the drag table
/// ends here and the dynamics no longer mean anything.
pub const REENTRY_ALTITUDE_KM: f64 = 100.0;

/// Why an object dropped out of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    /// It fell below [`REENTRY_ALTITUDE_KM`]; `at` is the first sample that
    /// found it there.
    Reentered {
        /// The sample time.
        at: Epoch,
    },
    /// SGP4 rejected its elements or failed to propagate them, or the state
    /// could not be brought to GCRF.
    Sgp4(String),
    /// The numerical integration failed.
    Integration(String),
    /// Anything else, including a reason read back from a run file, which
    /// does not record where it came from.
    Other(String),
}

impl Rejection {
    /// The prefix of [`Rejection::Reentered`]'s text, up to the time.
    fn reentry_prefix() -> String {
        format!("re-entered: below {REENTRY_ALTITUDE_KM} km altitude at ")
    }

    /// Reads back the text [`Rejection`]'s `Display` wrote: a re-entry
    /// whose time parses and prints the same, or else [`Rejection::Other`].
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        let reentry = text
            .strip_prefix(Self::reentry_prefix().as_str())
            .and_then(|t| Some((t, t.parse::<Epoch>().ok()?)))
            .filter(|(t, at)| at.to_string() == *t);
        match reentry {
            Some((_, at)) => Self::Reentered { at },
            None => Self::Other(text.to_owned()),
        }
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reentered { at } => write!(f, "{}{at}", Self::reentry_prefix()),
            Self::Sgp4(message) | Self::Integration(message) | Self::Other(message) => {
                f.write_str(message)
            }
        }
    }
}

/// One object of the run's population.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectRecord {
    /// The object.
    pub norad: NoradId,
    /// Its catalog name, if the catalog gives one.
    pub name: Option<String>,
    /// Its orbit class, from the catalog elements.
    pub class: OrbitClass,
    /// Why the object dropped out of the run (SGP4 rejected its elements,
    /// its integration failed or it re-entered), if it did.
    pub rejected: Option<Rejection>,
}

/// One sensor of the run, in resolved form.
#[derive(Debug, Clone, PartialEq)]
pub struct SensorRecord {
    /// The sensor id.
    pub id: SensorId,
    /// Radar or optical.
    pub kind: SensorKind,
    /// Geodetic latitude.
    pub latitude: Deg,
    /// Longitude east.
    pub longitude: Deg,
    /// Height above the ellipsoid.
    pub altitude: Km,
}

/// Everything a run produced.
#[derive(Debug, Clone, PartialEq)]
pub struct RunData {
    /// The start of the simulated period.
    pub start: Epoch,
    /// The end of the simulated period.
    pub end: Epoch,
    /// The population, sorted by NORAD id.
    pub objects: Vec<ObjectRecord>,
    /// The sensors; a pass's [`crate::pass::SensorIndex`] is a position
    /// here.
    pub sensors: Vec<SensorRecord>,
    /// Every pass, sorted by [`Pass::sort_key`].
    pub passes: Vec<Pass>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejection_text_reads_back() {
        let at = Epoch::from_gregorian_utc(2026, 12, 1, 3, 4, 5, 123_456_789);
        let reentry = Rejection::Reentered { at };
        let text = reentry.to_string();
        assert_eq!(
            text,
            "re-entered: below 100 km altitude at 2026-12-01T03:04:05.123456789 UTC"
        );
        assert_eq!(Rejection::from_text(&text), reentry);
        let whole = Rejection::Reentered {
            at: Epoch::from_gregorian_utc_at_midnight(2026, 12, 1),
        };
        assert_eq!(Rejection::from_text(&whole.to_string()), whole);
        for text in [
            "SGP4 rejected the elements: eccentricity",
            "re-entered: below 100 km altitude at noon",
            "re-entered: below 90 km altitude at 2026-12-01T00:00:00 UTC",
        ] {
            let read = Rejection::from_text(text);
            assert_eq!(read, Rejection::Other(text.to_owned()));
            assert_eq!(read.to_string(), text);
        }
        let sgp4 = Rejection::Sgp4("decayed".to_owned());
        assert_eq!(sgp4.to_string(), "decayed");
    }
}
