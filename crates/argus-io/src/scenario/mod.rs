//! Scenario files, format v1 (spec §3.3, ADR 0009).
//!
//! A scenario is TOML with a mandatory `schema_version = 1`. It may include
//! network files (only `schema_version` and `[[sensor]]` entries), relative
//! to the including file. [`load`] reads a scenario and its includes,
//! checks them and returns the resolved [`Scenario`]; every error is a
//! [`ScenarioError`] that points at the offending token in the right file.
//!
//! The resolved scenario carries [`Scenario::sha256`], the SHA-256 of its
//! canonical JSON, so formatting and include layout do not change it.

mod duration;
mod error;
mod resolve;
mod schema;

use std::io;
use std::path::Path;

use argus_core::Epoch;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub(crate) use argus_core::scenario::defaults;
pub use argus_core::scenario::{
    CatalogRef, DEFAULT_SUN_ELEVATION_MAX, EngineSettings, PopulationFilter, Scenario, SensorKind,
    SensorSpec, SensorSpecProblem, TruthModel,
};
pub use error::{ScenarioError, ScenarioErrorKind};

/// The only supported `schema_version`.
pub const SCHEMA_VERSION: i64 = 1;

/// The SHA-256 of `scenario`'s canonical JSON (all fields but `sha256`,
/// sensors sorted by id), lowercase hex. A scenario built in code sets its
/// `sha256` to this.
///
/// Every `-0.0` in it is written as `0.0`, so the sign of a zero does not
/// change the hash.
///
/// # Errors
///
/// [`ScenarioHashError::Start`] if the start time is out of the range of a
/// file time (`i64` TAI nanoseconds since J1900, about 1608 to 2192).
pub fn canonical_sha256(scenario: &Scenario) -> Result<String, ScenarioHashError> {
    let wire = wire::Scenario::from_scenario(scenario, false)?;
    let bytes = serde_json::to_vec(&wire)?;
    Ok(crate::data::sha256_bytes(&bytes))
}

/// Why a scenario's canonical hash cannot be computed.
#[derive(Debug, thiserror::Error)]
pub enum ScenarioHashError {
    /// The start time does not fit a file time.
    #[error(transparent)]
    Start(#[from] StartOutOfRange),
    /// The canonical JSON could not be produced.
    #[error("the scenario cannot be written as JSON")]
    Json(#[from] serde_json::Error),
}

/// Serialises `scenario` in its JSON form: the canonical form its hash is
/// taken over, plus the hash. With [`deserialize`] it makes this module
/// usable as `#[serde(with = "argus_io::scenario")]` on a [`Scenario`]
/// field.
///
/// # Errors
///
/// If the start time is out of the range of a file time, or `serializer`
/// fails.
pub fn serialize<S: Serializer>(scenario: &Scenario, serializer: S) -> Result<S::Ok, S::Error> {
    wire::Scenario::from_scenario(scenario, true)
        .map_err(serde::ser::Error::custom)?
        .serialize(serializer)
}

/// Deserialises a scenario written by [`serialize`], checking its hash when
/// it has one.
///
/// # Errors
///
/// If the input is not a scenario's JSON form or the hash does not match
/// the contents.
pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Scenario, D::Error> {
    wire::Scenario::deserialize(deserializer)?
        .into_scenario()
        .map_err(serde::de::Error::custom)
}

/// `scenario` as pretty-printed JSON ([`serialize`]).
///
/// # Errors
///
/// If the start time is out of the range of a file time.
pub fn to_json(scenario: &Scenario) -> Result<String, serde_json::Error> {
    let mut out = Vec::new();
    serialize(
        scenario,
        &mut serde_json::Serializer::with_formatter(
            &mut out,
            serde_json::ser::PrettyFormatter::new(),
        ),
    )?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// The scenario in `json` ([`deserialize`]).
///
/// # Errors
///
/// If `json` is not a scenario's JSON form or its hash does not match.
pub fn from_json(json: &str) -> Result<Scenario, serde_json::Error> {
    deserialize(&mut serde_json::Deserializer::from_str(json))
}

/// A start time that does not fit a file time: `i64` TAI nanoseconds since
/// J1900.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
#[error("start {0} is out of the range of i64 TAI nanoseconds since J1900")]
pub struct StartOutOfRange(pub Epoch);

/// `epoch` as `i64` TAI nanoseconds since J1900, the time format of files.
pub(crate) fn tai_ns(epoch: Epoch) -> Result<i64, StartOutOfRange> {
    i64::try_from(epoch.to_tai_duration().total_nanoseconds()).map_err(|_| StartOutOfRange(epoch))
}

/// Reads the scenario at `path` and the network files it includes.
///
/// # Errors
///
/// [`ScenarioError`] if a file cannot be read or is invalid; see
/// [`ScenarioErrorKind`].
pub fn load(path: &Path) -> Result<Scenario, ScenarioError> {
    let source = std::fs::read_to_string(path).map_err(|err| ScenarioError::read(path, err))?;
    parse(&source, path, &|include: &Path| {
        std::fs::read_to_string(include)
    })
}

/// Parses the scenario `source`, read from `path`; `read` reads included
/// network files, whose paths are relative to `path`'s directory.
///
/// # Errors
///
/// As for [`load`].
pub fn parse(
    source: &str,
    path: &Path,
    read: &dyn Fn(&Path) -> io::Result<String>,
) -> Result<Scenario, ScenarioError> {
    resolve::resolve(source, path, read)
}

/// The JSON form of a scenario: plain numbers in the units of the field
/// names, times as TAI nanoseconds (spec §4).
mod wire {
    use std::str::FromStr;

    use argus_core::id::NoradId;
    use argus_core::orbit_class::OrbitClass;
    use argus_core::sensor::SensorId;
    use argus_core::units::{Deg, Km, Seconds};
    use argus_core::{Duration, Epoch};
    use serde::{Deserialize, Serialize};

    use super::{EngineSettings, PopulationFilter, StartOutOfRange, tai_ns};

    /// [`super::CatalogRef`] in JSON.
    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    enum CatalogRef {
        Sample,
        Snapshot {
            file: String,
            sha256: Option<String>,
        },
    }

    impl From<&super::CatalogRef> for CatalogRef {
        fn from(c: &super::CatalogRef) -> Self {
            match c {
                super::CatalogRef::Sample => Self::Sample,
                super::CatalogRef::Snapshot { file, sha256 } => Self::Snapshot {
                    file: file.clone(),
                    sha256: sha256.clone(),
                },
            }
        }
    }

    impl From<CatalogRef> for super::CatalogRef {
        fn from(c: CatalogRef) -> Self {
            match c {
                CatalogRef::Sample => Self::Sample,
                CatalogRef::Snapshot { file, sha256 } => Self::Snapshot { file, sha256 },
            }
        }
    }

    /// [`super::TruthModel`] in JSON.
    #[derive(Debug, Clone, Copy, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum TruthModel {
        Numerical,
        Sgp4,
    }

    impl From<super::TruthModel> for TruthModel {
        fn from(t: super::TruthModel) -> Self {
            match t {
                super::TruthModel::Numerical => Self::Numerical,
                super::TruthModel::Sgp4 => Self::Sgp4,
            }
        }
    }

    impl From<TruthModel> for super::TruthModel {
        fn from(t: TruthModel) -> Self {
            match t {
                TruthModel::Numerical => Self::Numerical,
                TruthModel::Sgp4 => Self::Sgp4,
            }
        }
    }

    /// [`super::SensorKind`] in JSON.
    #[derive(Debug, Clone, Copy, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum SensorKind {
        Radar,
        Optical,
    }

    impl From<super::SensorKind> for SensorKind {
        fn from(k: super::SensorKind) -> Self {
            match k {
                super::SensorKind::Radar => Self::Radar,
                super::SensorKind::Optical => Self::Optical,
            }
        }
    }

    impl From<SensorKind> for super::SensorKind {
        fn from(k: SensorKind) -> Self {
            match k {
                SensorKind::Radar => Self::Radar,
                SensorKind::Optical => Self::Optical,
            }
        }
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Scenario {
        name: String,
        seed: u64,
        start_tai_ns: i64,
        duration_s: f64,
        catalog: CatalogRef,
        population: Population,
        truth: TruthModel,
        engine: Engine,
        sensors: Vec<Sensor>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Population {
        classes: Option<Vec<String>>,
        norad: Option<Vec<u64>>,
        limit: Option<usize>,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Engine {
        window_s: f64,
        step_leo_s: f64,
        step_meo_s: f64,
        step_geo_s: f64,
        peak_search: bool,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Sensor {
        id: String,
        kind: SensorKind,
        latitude_deg: f64,
        longitude_deg: f64,
        altitude_km: f64,
        min_elevation_deg: f64,
        max_range_km: Option<f64>,
        azimuth_deg: Option<[f64; 2]>,
        elevation_deg: Option<[f64; 2]>,
        sun_elevation_max_deg: Option<f64>,
        source: Option<String>,
    }

    /// `x` with a negative zero made positive, so that `-0.0` and `0.0`
    /// (equal values) give the same JSON and the same hash.
    fn zero(x: f64) -> f64 {
        if x == 0.0 { 0.0 } else { x }
    }

    impl Scenario {
        /// The wire form of `s`, with its hash if `with_hash`. Sensors are
        /// sorted by id and the population lists sorted and deduplicated,
        /// so the form does not depend on how they were listed.
        pub(super) fn from_scenario(
            s: &super::Scenario,
            with_hash: bool,
        ) -> Result<Self, StartOutOfRange> {
            let mut sensors: Vec<Sensor> = s
                .sensors
                .iter()
                .map(|sensor| Sensor {
                    id: sensor.id.0.clone(),
                    kind: sensor.kind.into(),
                    latitude_deg: zero(sensor.latitude.0),
                    longitude_deg: zero(sensor.longitude.0),
                    altitude_km: zero(sensor.altitude.0),
                    min_elevation_deg: zero(sensor.min_elevation.0),
                    max_range_km: sensor.max_range.map(|r| zero(r.0)),
                    azimuth_deg: sensor.azimuth.map(|(a, b)| [zero(a.0), zero(b.0)]),
                    elevation_deg: sensor.elevation.map(|(a, b)| [zero(a.0), zero(b.0)]),
                    sun_elevation_max_deg: sensor.sun_elevation_max.map(|e| zero(e.0)),
                    source: sensor.source.clone(),
                })
                .collect();
            sensors.sort_by(|a, b| a.id.cmp(&b.id));
            Ok(Self {
                name: s.name.clone(),
                seed: s.seed,
                start_tai_ns: tai_ns(s.start)?,
                duration_s: zero(s.duration.0),
                catalog: (&s.catalog).into(),
                population: Population {
                    classes: s.population.classes.as_ref().map(|classes| {
                        let mut classes = classes.clone();
                        classes.sort_unstable();
                        classes.dedup();
                        classes.iter().map(|c| c.code().to_owned()).collect()
                    }),
                    norad: s.population.norad.as_ref().map(|ids| {
                        let mut ids: Vec<u64> = ids.iter().map(|id| id.0).collect();
                        ids.sort_unstable();
                        ids.dedup();
                        ids
                    }),
                    limit: s.population.limit,
                },
                truth: s.truth.into(),
                engine: Engine {
                    window_s: zero(s.engine.window.0),
                    step_leo_s: zero(s.engine.step_leo.0),
                    step_meo_s: zero(s.engine.step_meo.0),
                    step_geo_s: zero(s.engine.step_geo.0),
                    peak_search: s.engine.peak_search,
                },
                sensors,
                sha256: with_hash.then(|| s.sha256.clone()),
            })
        }
    }

    impl Scenario {
        /// The scenario `self` describes, with its hash checked if it has
        /// one.
        pub(super) fn into_scenario(self) -> Result<super::Scenario, String> {
            let w = self;
            let classes = w
                .population
                .classes
                .map(|codes| {
                    codes
                        .iter()
                        .map(|code| OrbitClass::from_str(code))
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()
                .map_err(|err| err.to_string())?;
            let sensors = w
                .sensors
                .into_iter()
                .map(|s| super::SensorSpec {
                    id: SensorId(s.id),
                    kind: s.kind.into(),
                    latitude: Deg(s.latitude_deg),
                    longitude: Deg(s.longitude_deg),
                    altitude: Km(s.altitude_km),
                    min_elevation: Deg(s.min_elevation_deg),
                    max_range: s.max_range_km.map(Km),
                    azimuth: s.azimuth_deg.map(|[a, b]| (Deg(a), Deg(b))),
                    elevation: s.elevation_deg.map(|[a, b]| (Deg(a), Deg(b))),
                    sun_elevation_max: s.sun_elevation_max_deg.map(Deg),
                    source: s.source,
                })
                .collect();
            let mut scenario = super::Scenario {
                name: w.name,
                seed: w.seed,
                start: Epoch::from_tai_duration(Duration::from_total_nanoseconds(i128::from(
                    w.start_tai_ns,
                ))),
                duration: Seconds(w.duration_s),
                catalog: w.catalog.into(),
                population: PopulationFilter {
                    classes,
                    norad: w
                        .population
                        .norad
                        .map(|ids| ids.into_iter().map(NoradId).collect()),
                    limit: w.population.limit,
                },
                truth: w.truth.into(),
                engine: EngineSettings {
                    window: Seconds(w.engine.window_s),
                    step_leo: Seconds(w.engine.step_leo_s),
                    step_meo: Seconds(w.engine.step_meo_s),
                    step_geo: Seconds(w.engine.step_geo_s),
                    peak_search: w.engine.peak_search,
                },
                sensors,
                sha256: String::new(),
            };
            scenario.sensors.sort_by(|a, b| a.id.cmp(&b.id));
            let computed = super::canonical_sha256(&scenario).map_err(|err| err.to_string())?;
            match w.sha256 {
                Some(stored) if stored != computed => Err(format!(
                    "scenario sha256 {stored} does not match its contents ({computed})"
                )),
                _ => {
                    scenario.sha256 = computed;
                    Ok(scenario)
                }
            }
        }
    }
}
