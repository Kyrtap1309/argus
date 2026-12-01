//! Sensor use: pass counts and busy time.

use std::collections::BTreeMap;

use argus_core::run::RunData;
use serde::Serialize;

use crate::{Period, seconds, share, total, union};

/// How much one sensor was used.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SensorMetrics {
    /// The number of the sensor's passes that overlap the run period.
    pub passes: usize,
    /// The union of the sensor's pass intervals, in seconds: time during
    /// which it saw at least one object.
    pub busy_s: f64,
    /// `busy_s` divided by the run period (0 for an empty period).
    pub busy_share: f64,
}

/// Use of every sensor of the run, keyed by sensor id.
pub(crate) fn sensor_use(data: &RunData, period: Period) -> BTreeMap<String, SensorMetrics> {
    let mut passes = vec![0usize; data.sensors.len()];
    let mut intervals: Vec<Vec<(i128, i128)>> = vec![Vec::new(); data.sensors.len()];
    for p in &data.passes {
        // A pass outside the period counts nowhere, as in coverage.
        let Some(iv) = period.clip(p.start, p.end) else {
            continue;
        };
        let i = usize::from(p.sensor.0);
        if let (Some(n), Some(list)) = (passes.get_mut(i), intervals.get_mut(i)) {
            *n += 1;
            list.push(iv);
        }
    }
    data.sensors
        .iter()
        .zip(passes)
        .zip(intervals)
        .map(|((s, passes), intervals)| {
            let busy = total(&union(intervals));
            (
                s.id.0.clone(),
                SensorMetrics {
                    passes,
                    busy_s: seconds(busy),
                    busy_share: share(busy, period.length()),
                },
            )
        })
        .collect()
}
