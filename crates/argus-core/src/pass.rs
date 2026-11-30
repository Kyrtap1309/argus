//! Passes: the intervals during which a sensor sees an object.

use hifitime::Epoch;

use crate::id::NoradId;
use crate::units::{Deg, Km};

/// A sensor's position in the run's sensor list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SensorIndex(pub u16);

/// One geometric pass of an object over a sensor.
///
/// `start` and `end` are times at which the sensor sees the object, within
/// the boundary tolerance of the true start and end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pass {
    /// The object.
    pub norad: NoradId,
    /// The sensor.
    pub sensor: SensorIndex,
    /// The first time the sensor sees the object.
    pub start: Epoch,
    /// The last time the sensor sees the object.
    pub end: Epoch,
    /// The highest elevation during the pass.
    pub max_elevation: Deg,
    /// When the elevation is highest.
    pub t_max_elevation: Epoch,
    /// The shortest range during the pass.
    pub min_range: Km,
    /// The pass was already in progress at the run start, so `start` is the
    /// run start.
    pub start_truncated: bool,
    /// The pass was still in progress at the run end, or the object was
    /// rejected during it, so `end` is the run end or the object's last
    /// good sample.
    pub end_truncated: bool,
}

impl Pass {
    /// The output order of passes: start (TAI nanoseconds since the hifitime
    /// reference epoch), then NORAD id, then sensor index. The order is
    /// total for distinct (object, sensor, start).
    #[must_use]
    pub fn sort_key(&self) -> (i128, u64, u16) {
        (
            self.start.to_tai_duration().total_nanoseconds(),
            self.norad.0,
            self.sensor.0,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pass(start_s: f64, norad: u64, sensor: u16) -> Pass {
        let start = Epoch::from_gregorian_utc_at_midnight(2026, 12, 1) + start_s;
        Pass {
            norad: NoradId(norad),
            sensor: SensorIndex(sensor),
            start,
            end: start + 60.0,
            max_elevation: Deg(45.0),
            t_max_elevation: start + 30.0,
            min_range: Km(800.0),
            start_truncated: false,
            end_truncated: false,
        }
    }

    #[test]
    fn sort_key_orders_by_start_then_norad_then_sensor() {
        let mut passes = [
            pass(1.0, 1, 0),
            pass(0.0, 2, 1),
            pass(0.0, 2, 0),
            pass(0.0, 1, 5),
        ];
        passes.sort_by_key(Pass::sort_key);
        let keys: Vec<_> = passes.iter().map(|p| (p.norad.0, p.sensor.0)).collect();
        assert_eq!(keys, [(1, 5), (2, 0), (2, 1), (1, 0)]);
        let ns = |p: &Pass| p.sort_key().0;
        assert_eq!(ns(&passes[3]) - ns(&passes[0]), 1_000_000_000);
    }
}
