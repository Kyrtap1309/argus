//! `run.json` and `timings.json`.

use std::path::Path;

use argus_core::Epoch;
use argus_core::run::{RunData, SensorRecord};
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value};

use super::{RunFileError, RunInfo, Timings, tai_ns};
use crate::scenario::Scenario;
use crate::time::from_file_time as epoch;

/// `run.json` as written. Fields are written in this order.
#[derive(Serialize)]
struct RunJsonOut<'a> {
    argus_version: &'a str,
    scenario: ScenarioOut<'a>,
    catalog_file: &'a str,
    catalog_sha256: &'a str,
    data_files: Vec<DataFile>,
    start_tai_ns: i64,
    end_tai_ns: i64,
    sensors: Vec<Sensor>,
}

/// `run.json` as read. The scenario stays raw until its hash is checked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunJsonIn {
    argus_version: String,
    scenario: Map<String, Value>,
    catalog_file: String,
    catalog_sha256: String,
    data_files: Vec<DataFile>,
    start_tai_ns: i64,
    end_tai_ns: i64,
    sensors: Vec<Sensor>,
}

/// A data file used by the run.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DataFile {
    name: String,
    sha256: String,
}

/// A sensor in resolved form ([`SensorRecord`]).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sensor {
    id: String,
    kind: String,
    latitude_deg: f64,
    longitude_deg: f64,
    altitude_km: f64,
}

/// The scenario in its JSON form, which carries its canonical hash.
struct ScenarioOut<'a>(&'a Scenario);

impl Serialize for ScenarioOut<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        crate::scenario::serialize(self.0, serializer)
    }
}

/// `value` as pretty-printed JSON with a final newline.
pub(crate) fn pretty<T: Serialize>(path: &Path, value: &T) -> Result<Vec<u8>, RunFileError> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|source| RunFileError::Json {
        path: path.to_path_buf(),
        source,
    })?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// The bytes of `run.json` (written to `path`).
pub(super) fn run_json(
    path: &Path,
    info: &RunInfo,
    data: &RunData,
) -> Result<Vec<u8>, RunFileError> {
    let out = RunJsonOut {
        argus_version: &info.argus_version,
        scenario: ScenarioOut(&info.scenario),
        catalog_file: &info.catalog_file,
        catalog_sha256: &info.catalog_sha256,
        data_files: info
            .data_files
            .iter()
            .map(|(name, sha256)| DataFile {
                name: name.clone(),
                sha256: sha256.clone(),
            })
            .collect(),
        start_tai_ns: tai_ns(data.start)?,
        end_tai_ns: tai_ns(data.end)?,
        sensors: data
            .sensors
            .iter()
            .map(|s| Sensor {
                id: s.id.0.clone(),
                kind: s.kind.name().to_owned(),
                latitude_deg: s.latitude.0,
                longitude_deg: s.longitude.0,
                altitude_km: s.altitude.0,
            })
            .collect(),
    };
    pretty(path, &out)
}

/// The bytes of `timings.json` (written to `path`).
pub(super) fn timings_json(path: &Path, timings: &Timings) -> Result<Vec<u8>, RunFileError> {
    pretty(path, timings)
}

/// What `run.json` holds: the run description, the simulated period and
/// the sensors.
pub(super) type RunJson = (RunInfo, Epoch, Epoch, Vec<SensorRecord>);

/// Parses `bytes`, read from `path`, as `run.json`, checking the scenario
/// against its stored hash.
pub(super) fn read_run_json(path: &Path, bytes: &[u8]) -> Result<RunJson, RunFileError> {
    let json_error = |source| RunFileError::Json {
        path: path.to_path_buf(),
        source,
    };
    let mut run: RunJsonIn = serde_json::from_slice(bytes).map_err(json_error)?;
    let Some(Value::String(stored)) = run.scenario.remove("sha256") else {
        return Err(RunFileError::Invalid {
            path: path.to_path_buf(),
            message: "the scenario has no sha256".to_owned(),
        });
    };
    // Without its hash, the scenario deserialises with the hash of its
    // contents, which must equal the stored one.
    let scenario = crate::scenario::deserialize(Value::Object(run.scenario)).map_err(json_error)?;
    if scenario.sha256 != stored {
        return Err(RunFileError::ScenarioHash {
            path: path.to_path_buf(),
            stored,
            computed: scenario.sha256,
        });
    }
    let sensors = run
        .sensors
        .into_iter()
        .map(|s| {
            let kind = s.kind.parse().map_err(|e| RunFileError::Invalid {
                path: path.to_path_buf(),
                message: format!("sensor '{}': {e}", s.id),
            })?;
            Ok(SensorRecord {
                id: SensorId(s.id),
                kind,
                latitude: Deg(s.latitude_deg),
                longitude: Deg(s.longitude_deg),
                altitude: Km(s.altitude_km),
            })
        })
        .collect::<Result<_, RunFileError>>()?;
    let info = RunInfo {
        argus_version: run.argus_version,
        scenario,
        catalog_file: run.catalog_file,
        catalog_sha256: run.catalog_sha256,
        data_files: run
            .data_files
            .into_iter()
            .map(|f| (f.name, f.sha256))
            .collect(),
    };
    Ok((
        info,
        epoch(run.start_tai_ns),
        epoch(run.end_tai_ns),
        sensors,
    ))
}
