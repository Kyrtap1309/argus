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
use argus_core::id::NoradId;
use argus_core::orbit_class::OrbitClass;
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km, Seconds};
use serde::{Deserialize, Serialize};

pub use error::{ScenarioError, ScenarioErrorKind};

/// The only supported `schema_version`.
pub const SCHEMA_VERSION: i64 = 1;

/// A resolved scenario: includes applied, defaults filled in, values checked.
///
/// It serialises to JSON in the canonical form its hash is taken over, plus
/// the hash. Deserialising checks the hash.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "wire::Scenario")]
pub struct Scenario {
    /// The scenario name.
    pub name: String,
    /// The seed of every random choice in a run.
    pub seed: u64,
    /// The start of the simulated period.
    pub start: Epoch,
    /// The length of the simulated period, positive.
    pub duration: Seconds,
    /// The catalog the population comes from.
    pub catalog: CatalogRef,
    /// Which catalog objects are simulated.
    pub population: PopulationFilter,
    /// How the true orbits are propagated.
    pub truth: TruthModel,
    /// Tuning of the engine; it changes output bytes, so it is hashed.
    pub engine: EngineSettings,
    /// The sensors, sorted by id; a sensor's index is its position here.
    pub sensors: Vec<SensorSpec>,
    /// The SHA-256 of the canonical JSON of all the fields above, lowercase
    /// hex.
    pub sha256: String,
}

impl Scenario {
    /// The SHA-256 of this scenario's canonical JSON (all fields but
    /// `sha256`, sensors sorted by id), lowercase hex. A scenario built in
    /// code sets `sha256` to this.
    ///
    /// # Errors
    ///
    /// If the start time is out of the range of a file time (`i64` TAI
    /// nanoseconds since J1900, about 1608 to 2192).
    pub fn canonical_sha256(&self) -> Result<String, StartOutOfRange> {
        let wire = wire::Scenario::from_scenario(self, false)?;
        // Plain structs of numbers and strings always serialise.
        let bytes = serde_json::to_vec(&wire).unwrap_or_default();
        Ok(crate::data::sha256_bytes(&bytes))
    }
}

impl Serialize for Scenario {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        wire::Scenario::from_scenario(self, true)
            .map_err(serde::ser::Error::custom)?
            .serialize(serializer)
    }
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

/// The catalog a scenario draws its population from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CatalogRef {
    /// The bundled ~100-object sample (`snapshot = "sample"`).
    Sample,
    /// A snapshot file in the data directory.
    Snapshot {
        /// The file name.
        file: String,
        /// Its expected SHA-256, lowercase hex, verified when given.
        sha256: Option<String>,
    },
}

/// Which catalog objects a run simulates. `None` means no restriction.
///
/// A loaded scenario has its lists sorted and free of repeats.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PopulationFilter {
    /// Only objects of these orbit classes.
    pub classes: Option<Vec<OrbitClass>>,
    /// Only these objects.
    pub norad: Option<Vec<NoradId>>,
    /// At most this many objects, after the other filters.
    pub limit: Option<usize>,
}

/// How the true orbits are propagated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TruthModel {
    /// Numerical integration of the force model.
    Numerical,
    /// SGP4 from the catalog elements.
    Sgp4,
}

/// Engine tuning from the `[engine]` table (ADR 0013).
///
/// The defaults equal `argus_astro`'s `EngineConfig::default()`; io cannot
/// depend on astro, so the engine maps these and a test there pins them
/// equal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EngineSettings {
    /// The length of an engine window.
    pub window: Seconds,
    /// The sample step for objects above 11.25 rev/day.
    pub step_leo: Seconds,
    /// The sample step between the LEO and GEO bands.
    pub step_meo: Seconds,
    /// The sample step for objects at or below 1.1 rev/day.
    pub step_geo: Seconds,
    /// Whether passes get a peak search for the maximum elevation.
    pub peak_search: bool,
}

/// The defaults of [`EngineSettings`], as durations for exact arithmetic.
pub(crate) mod defaults {
    use std::time::Duration;

    pub(crate) const WINDOW: Duration = Duration::from_secs(3600);
    pub(crate) const STEP_LEO: Duration = Duration::from_secs(40);
    pub(crate) const STEP_MEO: Duration = Duration::from_secs(120);
    pub(crate) const STEP_GEO: Duration = Duration::from_secs(600);
    pub(crate) const PEAK_SEARCH: bool = true;
}

impl Default for EngineSettings {
    fn default() -> Self {
        Self {
            window: Seconds(defaults::WINDOW.as_secs_f64()),
            step_leo: Seconds(defaults::STEP_LEO.as_secs_f64()),
            step_meo: Seconds(defaults::STEP_MEO.as_secs_f64()),
            step_geo: Seconds(defaults::STEP_GEO.as_secs_f64()),
            peak_search: defaults::PEAK_SEARCH,
        }
    }
}

/// The kind of a sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SensorKind {
    /// A radar: sees day and night.
    Radar,
    /// An optical telescope: needs a dark site and a sunlit target.
    Optical,
}

/// A sensor as the scenario describes it. Physical limits beyond the
/// site coordinates are checked by the sensor constructors.
#[derive(Debug, Clone, PartialEq)]
pub struct SensorSpec {
    /// The unique id.
    pub id: SensorId,
    /// Radar or optical.
    pub kind: SensorKind,
    /// Geodetic latitude, within ±90°.
    pub latitude: Deg,
    /// Longitude east, within −180° to 360°.
    pub longitude: Deg,
    /// Height above the ellipsoid.
    pub altitude: Km,
    /// The elevation mask.
    pub min_elevation: Deg,
    /// The maximum range, if limited.
    pub max_range: Option<Km>,
    /// An azimuth sector (from, to), clockwise.
    pub azimuth: Option<(Deg, Deg)>,
    /// An elevation band (low, high).
    pub elevation: Option<(Deg, Deg)>,
    /// The highest Sun elevation at which an optical sensor observes; `Some`
    /// for every optical sensor (default −12°) and `None` for radars.
    pub sun_elevation_max: Option<Deg>,
    /// Attribution of the sensor's parameters.
    pub source: Option<String>,
}

/// The Sun elevation limit of an optical sensor that does not give one.
pub const DEFAULT_SUN_ELEVATION_MAX: Deg = Deg(-12.0);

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

    use super::{
        CatalogRef, EngineSettings, PopulationFilter, SensorKind, StartOutOfRange, TruthModel,
        tai_ns,
    };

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
                    kind: sensor.kind,
                    latitude_deg: sensor.latitude.0,
                    longitude_deg: sensor.longitude.0,
                    altitude_km: sensor.altitude.0,
                    min_elevation_deg: sensor.min_elevation.0,
                    max_range_km: sensor.max_range.map(|r| r.0),
                    azimuth_deg: sensor.azimuth.map(|(a, b)| [a.0, b.0]),
                    elevation_deg: sensor.elevation.map(|(a, b)| [a.0, b.0]),
                    sun_elevation_max_deg: sensor.sun_elevation_max.map(|e| e.0),
                    source: sensor.source.clone(),
                })
                .collect();
            sensors.sort_by(|a, b| a.id.cmp(&b.id));
            Ok(Self {
                name: s.name.clone(),
                seed: s.seed,
                start_tai_ns: tai_ns(s.start)?,
                duration_s: s.duration.0,
                catalog: s.catalog.clone(),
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
                truth: s.truth,
                engine: Engine {
                    window_s: s.engine.window.0,
                    step_leo_s: s.engine.step_leo.0,
                    step_meo_s: s.engine.step_meo.0,
                    step_geo_s: s.engine.step_geo.0,
                    peak_search: s.engine.peak_search,
                },
                sensors,
                sha256: with_hash.then(|| s.sha256.clone()),
            })
        }
    }

    impl TryFrom<Scenario> for super::Scenario {
        type Error = String;

        fn try_from(w: Scenario) -> Result<Self, Self::Error> {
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
                    kind: s.kind,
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
                catalog: w.catalog,
                population: PopulationFilter {
                    classes,
                    norad: w
                        .population
                        .norad
                        .map(|ids| ids.into_iter().map(NoradId).collect()),
                    limit: w.population.limit,
                },
                truth: w.truth,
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
            let computed = scenario.canonical_sha256().map_err(|err| err.to_string())?;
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
