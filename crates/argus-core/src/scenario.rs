//! The resolved scenario: what a run simulates (spec §3.3).
//!
//! These are plain data. Reading scenario files, resolving their includes,
//! reporting errors in them, the JSON form and the canonical hash all live
//! in `argus_io::scenario`, which re-exports these types; the engine takes
//! them from here, so it never depends on the file layer.

use std::fmt;
use std::str::FromStr;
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

impl TruthModel {
    /// The lower-case name used in files: `numerical` or `sgp4`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Numerical => "numerical",
            Self::Sgp4 => "sgp4",
        }
    }
}

/// Engine tuning from the `[engine]` table (ADR 0013).
///
/// `argus_astro`'s `EngineConfig` takes its defaults from [`defaults`] and
/// its checks from [`EngineSettings::validate`], so a scenario that loads
/// also runs.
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

/// One of the durations of the `[engine]` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineField {
    /// `window`.
    Window,
    /// `step.leo`.
    StepLeo,
    /// `step.meo`.
    StepMeo,
    /// `step.geo`.
    StepGeo,
}

impl EngineField {
    /// The steps, in band order.
    pub const STEPS: [Self; 3] = [Self::StepLeo, Self::StepMeo, Self::StepGeo];

    /// The scenario key: `window`, `step.leo`, `step.meo` or `step.geo`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::StepLeo => "step.leo",
            Self::StepMeo => "step.meo",
            Self::StepGeo => "step.geo",
        }
    }

    /// The name used in messages, such as `LEO step`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::StepLeo => "LEO step",
            Self::StepMeo => "MEO step",
            Self::StepGeo => "GEO step",
        }
    }
}

/// The longest sample step, a day: windows are sampled on a millisecond
/// grid, and a coarser step would miss whole passes anyway.
pub const MAX_STEP_MS: i64 = 86_400_000;

/// One thing wrong with [`EngineSettings`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum EngineSettingsProblem {
    /// A duration is zero, negative, NaN or infinite.
    #[error("{} {value} s is not positive", field.name())]
    NotPositive {
        /// The duration.
        field: EngineField,
        /// Its value in seconds.
        value: f64,
    },
    /// A duration is not a whole number of milliseconds, the resolution of
    /// the sample grid.
    #[error("{} {value} s is not a whole number of milliseconds", field.name())]
    NotWholeMs {
        /// The duration.
        field: EngineField,
        /// Its value in seconds.
        value: f64,
    },
    /// A sample step is longer than a day.
    #[error("{} {value} s is longer than a day", field.name())]
    StepTooLong {
        /// The step.
        field: EngineField,
        /// Its value in seconds.
        value: f64,
    },
    /// The window is not a whole multiple of a step: the sample grid
    /// restarts at every window, so it would drift.
    #[error("window {window} s is not a whole multiple of the {} {step} s", field.name())]
    NotMultiple {
        /// The step.
        field: EngineField,
        /// The window in seconds.
        window: f64,
        /// The step in seconds.
        step: f64,
    },
}

impl EngineSettingsProblem {
    /// The duration the problem is about; the step for
    /// [`NotMultiple`](Self::NotMultiple).
    #[must_use]
    pub const fn field(&self) -> EngineField {
        match self {
            Self::NotPositive { field, .. }
            | Self::NotWholeMs { field, .. }
            | Self::StepTooLong { field, .. }
            | Self::NotMultiple { field, .. } => *field,
        }
    }
}

impl EngineSettings {
    /// The value of `field`.
    #[must_use]
    pub const fn get(&self, field: EngineField) -> Seconds {
        match field {
            EngineField::Window => self.window,
            EngineField::StepLeo => self.step_leo,
            EngineField::StepMeo => self.step_meo,
            EngineField::StepGeo => self.step_geo,
        }
    }

    /// Checks that the window and the steps are positive whole
    /// milliseconds, every step is at most a day, and the window is a whole
    /// multiple of each step.
    ///
    /// # Errors
    ///
    /// Every problem found: the window first, then each step.
    pub fn validate(&self) -> Result<(), Vec<EngineSettingsProblem>> {
        let mut problems = Vec::new();
        let ms = |problems: &mut Vec<_>, field| {
            let value = self.get(field).0;
            if !(value.is_finite() && value > 0.0) {
                problems.push(EngineSettingsProblem::NotPositive { field, value });
                return None;
            }
            let ms = whole_ms(value);
            if ms.is_none() {
                problems.push(EngineSettingsProblem::NotWholeMs { field, value });
            }
            ms
        };
        let window = ms(&mut problems, EngineField::Window);
        for field in EngineField::STEPS {
            let Some(step) = ms(&mut problems, field) else {
                continue;
            };
            let value = self.get(field).0;
            if step > MAX_STEP_MS {
                problems.push(EngineSettingsProblem::StepTooLong { field, value });
            } else if let Some(window) = window
                && window % step != 0
            {
                problems.push(EngineSettingsProblem::NotMultiple {
                    field,
                    window: self.window.0,
                    step: value,
                });
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }
}

/// `seconds` in milliseconds, if it is a whole number of them (to 1 ns)
/// small enough that `f64` holds every millisecond up to it.
fn whole_ms(seconds: f64) -> Option<i64> {
    let ms = seconds * 1000.0;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the range check bounds `ms`, and NaN fails it"
    )]
    ((ms - ms.round()).abs() < 1e-6 && ms.abs() < 9.0e15).then_some(ms.round() as i64)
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

impl fmt::Display for SensorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A sensor kind name that is neither `radar` nor `optical`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown sensor kind '{0}', expected radar or optical")]
pub struct UnknownSensorKind(pub String);

impl FromStr for SensorKind {
    type Err = UnknownSensorKind;

    /// The kind [`SensorKind::name`] names.
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "radar" => Ok(Self::Radar),
            "optical" => Ok(Self::Optical),
            _ => Err(UnknownSensorKind(name.to_owned())),
        }
    }
}

/// A sensor as the scenario describes it. [`SensorSpec::validate`] checks
/// its values; `argus_io::scenario` runs it on every sensor it loads, and
/// the `argus_sensors` constructors run the same checks
/// ([`SensorLimits::validate`]).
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

/// The Sun elevation limit of an optical sensor that does not give one:
/// the end of nautical twilight, the Sun 12° below the horizon.
pub const DEFAULT_SUN_ELEVATION_MAX: Deg = Deg(-12.0);

/// The lowest elevation mask a sensor may have, in degrees.
pub const MIN_ELEVATION_MASK_DEG: f64 = -5.0;

/// One thing wrong with a sensor's values. [`SensorSpecProblem::field`]
/// names the scenario key it is about.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SensorSpecProblem {
    /// A value is NaN or infinite.
    #[error("{field} is {value}, not a finite number")]
    NonFinite {
        /// The scenario key.
        field: &'static str,
        /// The value.
        value: f64,
    },
    /// The latitude is not within ±90°.
    #[error("latitude {0} deg is not within ±90")]
    Latitude(f64),
    /// The longitude is not within −180° to 360°.
    #[error("longitude {0} deg is not within -180 to 360")]
    Longitude(f64),
    /// The elevation mask is not within −5° to 90°.
    #[error("minimum elevation {0} deg is not within -5 to 90")]
    MinElevation(f64),
    /// The maximum range is not positive.
    #[error("maximum range {0} km is not positive")]
    MaxRange(f64),
    /// A bound of the elevation band is not within ±90°.
    #[error("elevation band ({0}, {1}) deg is not within ±90")]
    ElevationBand(f64, f64),
    /// A bound of the azimuth sector is not within 0° to 360°.
    #[error("azimuth sector ({0}, {1}) deg is not within 0 to 360")]
    AzimuthSector(f64, f64),
    /// The azimuth sector has zero width: its bounds are the same direction
    /// (and it is not `(0, 360)`, the full circle).
    #[error("azimuth sector ({0}, {1}) deg has zero width")]
    ZeroWidthSector(f64, f64),
    /// Nothing is visible: the higher of the elevation mask and the band's
    /// lower bound is above the band's upper bound.
    #[error(
        "the elevation band is empty: from {lower} to {upper} deg once the \
         minimum elevation {min_elevation} deg is applied"
    )]
    EmptyBand {
        /// The effective lower elevation limit (deg).
        lower: f64,
        /// The band's upper bound (deg).
        upper: f64,
        /// The elevation mask (deg).
        min_elevation: f64,
        /// Whether the sensor has an explicit elevation band.
        band: bool,
    },
    /// The optical darkness limit is not within ±90°.
    #[error("maximum Sun elevation {0} deg is not within ±90")]
    SunElevation(f64),
    /// A radar has a Sun elevation limit.
    #[error("sun_elevation_max_deg applies only to optical sensors")]
    SunElevationOnRadar,
}

impl SensorSpecProblem {
    /// The scenario key (in a `[[sensor]]` table) the problem is about.
    #[must_use]
    pub fn field(&self) -> &'static str {
        match self {
            Self::NonFinite { field, .. } => field,
            Self::Latitude(_) => "latitude_deg",
            Self::Longitude(_) => "longitude_deg",
            Self::MinElevation(_) | Self::EmptyBand { band: false, .. } => "min_elevation_deg",
            Self::MaxRange(_) => "max_range_km",
            Self::ElevationBand(..) | Self::EmptyBand { band: true, .. } => "elevation_deg",
            Self::AzimuthSector(..) | Self::ZeroWidthSector(..) => "azimuth_deg",
            Self::SunElevation(_) | Self::SunElevationOnRadar => "sun_elevation_max_deg",
        }
    }
}

/// The visibility limits of a sensor, as [`SensorSpec`] gives them: the
/// values the sensor constructors take apart from the site.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SensorLimits {
    /// The elevation mask.
    pub min_elevation: Deg,
    /// The maximum range; `None` for no limit.
    pub max_range: Option<Km>,
    /// An azimuth sector (from, to), clockwise from north, wrapping through
    /// north when `from` is greater; `None` and `(0, 360)` mean all
    /// azimuths.
    pub azimuth: Option<(Deg, Deg)>,
    /// An elevation band (low, high); `None` for the whole sky.
    pub elevation: Option<(Deg, Deg)>,
    /// The optical darkness limit; `None` for a radar.
    pub sun_elevation_max: Option<Deg>,
}

impl SensorLimits {
    /// Checks the limits: every value finite, the mask within −5° to 90°, a
    /// positive range, sector bounds within 0° to 360° and not of zero
    /// width, band bounds within ±90°, something left between the mask (or
    /// the band's lower bound) and the band's upper bound, and a Sun limit
    /// within ±90°.
    ///
    /// # Errors
    ///
    /// Every problem found, in the order of the fields above.
    pub fn validate(&self) -> Result<(), Vec<SensorSpecProblem>> {
        let mut problems = Vec::new();
        self.check(&mut problems);
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }

    fn check(&self, problems: &mut Vec<SensorSpecProblem>) {
        let finite = |problems: &mut Vec<SensorSpecProblem>, field, value: f64| {
            if !value.is_finite() {
                problems.push(SensorSpecProblem::NonFinite { field, value });
            }
            value.is_finite()
        };
        let min_elevation = self.min_elevation.0;
        let mask_ok = finite(problems, "min_elevation_deg", min_elevation)
            && (MIN_ELEVATION_MASK_DEG..=90.0).contains(&min_elevation);
        if min_elevation.is_finite() && !mask_ok {
            problems.push(SensorSpecProblem::MinElevation(min_elevation));
        }
        if let Some(Km(range)) = self.max_range
            && finite(problems, "max_range_km", range)
            && range <= 0.0
        {
            problems.push(SensorSpecProblem::MaxRange(range));
        }
        if let Some((Deg(from), Deg(to))) = self.azimuth {
            let both = finite(problems, "azimuth_deg", from) & finite(problems, "azimuth_deg", to);
            if both {
                let full = 0.0..=360.0;
                if !full.contains(&from) || !full.contains(&to) {
                    problems.push(SensorSpecProblem::AzimuthSector(from, to));
                } else if to - from < 360.0 && (to - from).rem_euclid(360.0) == 0.0 {
                    problems.push(SensorSpecProblem::ZeroWidthSector(from, to));
                }
            }
        }
        let mut band_ok = true;
        let (low, high) = match self.elevation {
            Some((Deg(low), Deg(high))) => {
                let both = finite(problems, "elevation_deg", low)
                    & finite(problems, "elevation_deg", high);
                if both && (!(-90.0..=90.0).contains(&low) || !(-90.0..=90.0).contains(&high)) {
                    problems.push(SensorSpecProblem::ElevationBand(low, high));
                    band_ok = false;
                }
                band_ok &= both;
                (low, high)
            }
            None => (-90.0, 90.0),
        };
        if mask_ok && band_ok {
            let lower = min_elevation.max(low);
            if lower > high {
                problems.push(SensorSpecProblem::EmptyBand {
                    lower,
                    upper: high,
                    min_elevation,
                    band: self.elevation.is_some(),
                });
            }
        }
        if let Some(Deg(sun)) = self.sun_elevation_max
            && finite(problems, "sun_elevation_max_deg", sun)
            && !(-90.0..=90.0).contains(&sun)
        {
            problems.push(SensorSpecProblem::SunElevation(sun));
        }
    }
}

impl SensorSpec {
    /// The visibility limits.
    #[must_use]
    pub fn limits(&self) -> SensorLimits {
        SensorLimits {
            min_elevation: self.min_elevation,
            max_range: self.max_range,
            azimuth: self.azimuth,
            elevation: self.elevation,
            sun_elevation_max: self.sun_elevation_max,
        }
    }

    /// Checks the sensor's values: a finite site within ±90° latitude and
    /// −180° to 360° longitude, the limits of [`SensorLimits::validate`],
    /// and no Sun limit on a radar.
    ///
    /// # Errors
    ///
    /// Every problem found, site first.
    pub fn validate(&self) -> Result<(), Vec<SensorSpecProblem>> {
        let mut problems = Vec::new();
        for (field, value, range, problem) in [
            (
                "latitude_deg",
                self.latitude.0,
                -90.0..=90.0,
                SensorSpecProblem::Latitude as fn(f64) -> SensorSpecProblem,
            ),
            (
                "longitude_deg",
                self.longitude.0,
                -180.0..=360.0,
                SensorSpecProblem::Longitude,
            ),
        ] {
            if !value.is_finite() {
                problems.push(SensorSpecProblem::NonFinite { field, value });
            } else if !range.contains(&value) {
                problems.push(problem(value));
            }
        }
        if !self.altitude.0.is_finite() {
            problems.push(SensorSpecProblem::NonFinite {
                field: "altitude_km",
                value: self.altitude.0,
            });
        }
        if self.kind == SensorKind::Radar && self.sun_elevation_max.is_some() {
            problems.push(SensorSpecProblem::SunElevationOnRadar);
        }
        self.limits().check(&mut problems);
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }
}
