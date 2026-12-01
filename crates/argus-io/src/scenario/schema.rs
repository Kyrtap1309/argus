//! The raw TOML tables of scenario format v1, as written.
//!
//! Every table rejects unknown fields. Values that are checked after
//! deserialisation are [`Spanned`], so an error can point at them.

use serde::Deserialize;
use toml::Spanned;

/// Only the version, read before anything else so that a file of another
/// version reports its version and not its unknown fields.
#[derive(Debug, Deserialize)]
pub(crate) struct Version {
    pub(crate) schema_version: Spanned<i64>,
}

/// A scenario file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawScenario {
    #[expect(dead_code, reason = "checked by the `Version` pass")]
    pub(crate) schema_version: i64,
    pub(crate) name: String,
    pub(crate) seed: u64,
    pub(crate) start: Spanned<String>,
    pub(crate) duration: Spanned<String>,
    pub(crate) catalog: RawCatalog,
    pub(crate) population: Option<RawPopulation>,
    pub(crate) truth: RawTruth,
    pub(crate) engine: Option<RawEngine>,
    pub(crate) network: Option<Spanned<RawNetwork>>,
    #[serde(default)]
    pub(crate) sensor: Vec<RawSensor>,
}

/// A network file: sensors only.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawNetworkFile {
    #[expect(dead_code, reason = "checked by the `Version` pass")]
    pub(crate) schema_version: i64,
    /// Accepted only to report a nested include clearly.
    pub(crate) network: Option<RawNetwork>,
    #[serde(default)]
    pub(crate) sensor: Vec<RawSensor>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawCatalog {
    pub(crate) snapshot: Spanned<String>,
    pub(crate) sha256: Option<Spanned<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawPopulation {
    pub(crate) classes: Option<Spanned<Vec<Spanned<String>>>>,
    pub(crate) norad: Option<Spanned<Vec<u64>>>,
    pub(crate) limit: Option<Spanned<usize>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawTruth {
    pub(crate) model: RawTruthModel,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RawTruthModel {
    Numerical,
    Sgp4,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawEngine {
    pub(crate) window: Option<Spanned<String>>,
    pub(crate) step: Option<RawSteps>,
    pub(crate) peak_search: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawSteps {
    pub(crate) leo: Option<Spanned<String>>,
    pub(crate) meo: Option<Spanned<String>>,
    pub(crate) geo: Option<Spanned<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawNetwork {
    pub(crate) include: Option<Spanned<Vec<Spanned<String>>>>,
    pub(crate) exclude: Option<Spanned<Vec<Spanned<String>>>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawSensor {
    pub(crate) id: Spanned<String>,
    pub(crate) kind: RawSensorKind,
    pub(crate) latitude_deg: Spanned<f64>,
    pub(crate) longitude_deg: Spanned<f64>,
    pub(crate) altitude_km: Spanned<f64>,
    pub(crate) min_elevation_deg: Spanned<f64>,
    pub(crate) max_range_km: Option<Spanned<f64>>,
    pub(crate) azimuth_deg: Option<[Spanned<f64>; 2]>,
    pub(crate) elevation_deg: Option<[Spanned<f64>; 2]>,
    pub(crate) sun_elevation_max_deg: Option<Spanned<f64>>,
    pub(crate) source: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RawSensorKind {
    Radar,
    Optical,
}
