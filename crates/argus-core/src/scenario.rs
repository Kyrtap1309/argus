//! The resolved scenario: what a run simulates (spec §3.3).
//!
//! These are plain data. Reading scenario files, resolving their includes,
//! reporting errors in them, the JSON form and the canonical hash all live
//! in `argus_io::scenario`, which re-exports these types; the engine takes
//! them from here, so it never depends on the file layer.

use std::time::Duration;

use hifitime::Epoch;

use crate::id::NoradId;
use crate::orbit_class::OrbitClass;
use crate::sensor::SensorId;
use crate::units::{Deg, Km, Seconds};

/// A resolved scenario: includes applied, defaults filled in, values checked.
#[derive(Debug, Clone, PartialEq)]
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
    /// hex (computed by `argus_io::scenario`).
    pub sha256: String,
}

/// The catalog a scenario draws its population from.
#[derive(Debug, Clone, PartialEq, Eq)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TruthModel {
    /// Numerical integration of the force model.
    Numerical,
    /// SGP4 from the catalog elements.
    Sgp4,
}

/// Engine tuning from the `[engine]` table (ADR 0013).
///
/// The defaults equal `argus_astro`'s `EngineConfig::default()`; core
/// cannot depend on astro, so the engine maps these and a test there pins
/// them equal.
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
pub mod defaults {
    use std::time::Duration;

    /// The window length.
    pub const WINDOW: Duration = Duration::from_secs(3600);
    /// The LEO sample step.
    pub const STEP_LEO: Duration = Duration::from_secs(20);
    /// The MEO sample step.
    pub const STEP_MEO: Duration = Duration::from_secs(120);
    /// The GEO sample step.
    pub const STEP_GEO: Duration = Duration::from_secs(600);
    /// Whether the peak search is on.
    pub const PEAK_SEARCH: bool = true;
}

impl Default for EngineSettings {
    fn default() -> Self {
        let seconds = |d: Duration| Seconds(d.as_secs_f64());
        Self {
            window: seconds(defaults::WINDOW),
            step_leo: seconds(defaults::STEP_LEO),
            step_meo: seconds(defaults::STEP_MEO),
            step_geo: seconds(defaults::STEP_GEO),
            peak_search: defaults::PEAK_SEARCH,
        }
    }
}

/// The kind of a sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorKind {
    /// A radar: sees day and night.
    Radar,
    /// An optical telescope: needs a dark site and a sunlit target.
    Optical,
}

impl SensorKind {
    /// The lower-case name used in files: `radar` or `optical`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Radar => "radar",
            Self::Optical => "optical",
        }
    }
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
