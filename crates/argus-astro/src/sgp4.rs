//! SGP4 propagation of mean elements, in AFSPC compatibility mode (WGS-72).

use ::sgp4::chrono::{Datelike, NaiveDateTime, Timelike};
use ::sgp4::{Constants, Elements, MinutesSinceEpoch};
use argus_core::Epoch;
use argus_core::frame::Teme;
use argus_core::id::NoradId;
use argus_core::state::State;
use nalgebra::Vector3;

use crate::AstroError;

/// An SGP4 propagator for one object's mean elements.
///
/// It runs in AFSPC compatibility mode (WGS-72 constants, AFSPC sidereal
/// time), which reproduces the Vallado verification vectors. States come out
/// in TEME.
#[derive(Debug, Clone)]
pub struct Sgp4 {
    norad: NoradId,
    epoch: Epoch,
    constants: Constants,
}

impl Sgp4 {
    /// Initialises SGP4 from `elements`.
    ///
    /// # Errors
    ///
    /// [`AstroError::Sgp4`] if SGP4 rejects the elements (for example an
    /// out-of-range eccentricity) or their epoch is not a valid date.
    pub fn new(elements: &Elements) -> Result<Self, AstroError> {
        let norad = NoradId(elements.norad_id);
        let constants = Constants::from_elements_afspc_compatibility_mode(elements)
            .map_err(|e| sgp4_error(norad, &e))?;
        let epoch = utc_epoch(&elements.datetime).ok_or_else(|| AstroError::Sgp4 {
            norad,
            message: format!("element epoch {} is not a valid date", elements.datetime),
        })?;
        Ok(Self {
            norad,
            epoch,
            constants,
        })
    }

    /// The element epoch (UTC).
    #[must_use]
    pub fn epoch(&self) -> Epoch {
        self.epoch
    }

    /// The object's NORAD id.
    #[must_use]
    pub fn norad(&self) -> NoradId {
        self.norad
    }

    /// The TEME state at `t`.
    ///
    /// # Errors
    ///
    /// [`AstroError::Sgp4`] if propagation fails, for example when the orbit
    /// decays or its eccentricity diverges.
    pub fn state_at(&self, t: Epoch) -> Result<State<Teme>, AstroError> {
        let minutes = MinutesSinceEpoch((t - self.epoch).to_seconds() / 60.0);
        let prediction = self
            .constants
            .propagate_afspc_compatibility_mode(minutes)
            .map_err(|e| sgp4_error(self.norad, &e))?;
        Ok(State::new(
            t,
            Vector3::from(prediction.position),
            Vector3::from(prediction.velocity),
        ))
    }
}

/// Wraps an `sgp4` error for `norad`.
fn sgp4_error(norad: NoradId, err: &impl std::fmt::Display) -> AstroError {
    AstroError::Sgp4 {
        norad,
        message: err.to_string(),
    }
}

/// Converts a UTC date-time to an [`Epoch`], keeping nanoseconds; `None` if
/// hifitime rejects it (chrono's leap-second form `23:59:60.5` among others).
fn utc_epoch(datetime: &NaiveDateTime) -> Option<Epoch> {
    Epoch::maybe_from_gregorian_utc(
        datetime.year(),
        u8::try_from(datetime.month()).ok()?,
        u8::try_from(datetime.day()).ok()?,
        u8::try_from(datetime.hour()).ok()?,
        u8::try_from(datetime.minute()).ok()?,
        u8::try_from(datetime.second()).ok()?,
        datetime.nanosecond(),
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::sgp4::chrono::NaiveDate;

    #[test]
    fn epoch_keeps_nanoseconds() {
        let datetime = NaiveDate::from_ymd_opt(2024, 3, 1)
            .unwrap()
            .and_hms_nano_opt(12, 34, 56, 123_456_789)
            .unwrap();
        let epoch = utc_epoch(&datetime).unwrap();
        assert_eq!(
            epoch.to_gregorian_utc(),
            (2024, 3, 1, 12, 34, 56, 123_456_789)
        );
    }

    #[test]
    fn leap_second_is_rejected_not_a_panic() {
        // chrono stores 23:59:60.5 as second 59 with 1.5e9 ns.
        let datetime = NaiveDate::from_ymd_opt(2016, 12, 31)
            .unwrap()
            .and_hms_nano_opt(23, 59, 59, 1_500_000_000)
            .unwrap();
        assert_eq!(utc_epoch(&datetime), None);
    }
}
