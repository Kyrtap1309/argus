//! From raw TOML tables to a checked, resolved [`Scenario`].

use std::io;
use std::ops::Range;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use argus_core::Epoch;
use argus_core::id::NoradId;
use argus_core::orbit_class::OrbitClass;
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km, Seconds};
use serde::de::DeserializeOwned;
use toml::Spanned;

use super::duration::{self, DurationError};
use super::error::{ScenarioError, ScenarioErrorKind as Kind, SourceFile};
use super::schema::{
    RawCatalog, RawEngine, RawNetwork, RawNetworkFile, RawPopulation, RawScenario, RawSensor,
    RawSensorKind, RawTruthModel, Version,
};
use super::{
    CatalogRef, DEFAULT_SUN_ELEVATION_MAX, EngineSettings, PopulationFilter, SCHEMA_VERSION,
    Scenario, SensorKind, SensorSpec, TruthModel, defaults, tai_ns,
};

/// The `snapshot` value that names the bundled sample catalog.
const SAMPLE: &str = "sample";

pub(super) fn resolve(
    source: &str,
    path: &Path,
    read: &dyn Fn(&Path) -> io::Result<String>,
) -> Result<Scenario, ScenarioError> {
    let main = SourceFile {
        path: path.to_path_buf(),
        text: source.to_owned(),
    };
    let raw: RawScenario = parse_file(&main)?;

    let start = start(&main, &raw.start)?;
    let duration = positive_duration(&main, &raw.duration, "duration")?;
    let catalog = catalog(&main, raw.catalog)?;
    let population = population(&main, raw.population)?;
    let truth = match raw.truth.model {
        RawTruthModel::Numerical => TruthModel::Numerical,
        RawTruthModel::Sgp4 => TruthModel::Sgp4,
    };
    let engine = engine(&main, raw.engine)?;
    let network_span = raw.network.as_ref().map(Spanned::span);
    let sensors = sensors(
        &main,
        raw.network.map(Spanned::into_inner),
        raw.sensor,
        read,
    )?;
    if sensors.is_empty() {
        let (span, label) = match network_span {
            Some(span) => (span, "every included sensor is excluded"),
            None => (0..0, "no [[sensor]] and no [network]"),
        };
        return Err(ScenarioError::at(
            Kind::NoSensors,
            "the scenario has no sensors",
            &main,
            Some(span),
            label,
        )
        .with_help("include a network file in [network] or add a [[sensor]] table"));
    }

    let mut scenario = Scenario {
        name: raw.name,
        seed: raw.seed,
        start,
        duration: Seconds(duration.as_secs_f64()),
        catalog,
        population,
        truth,
        engine,
        sensors,
        sha256: String::new(),
    };
    // `start` has been checked to fit a file time.
    scenario.sha256 = super::canonical_sha256(&scenario).map_err(|err| {
        ScenarioError::at(
            Kind::Start,
            err.to_string(),
            &main,
            Some(raw.start.span()),
            "out of range",
        )
    })?;
    Ok(scenario)
}

/// Deserialises `file` after checking its `schema_version`.
fn parse_file<T: DeserializeOwned>(file: &SourceFile) -> Result<T, ScenarioError> {
    let version: Version = toml::from_str(&file.text).map_err(|err| syntax(file, &err))?;
    let found = *version.schema_version.get_ref();
    if found != SCHEMA_VERSION {
        return Err(ScenarioError::at(
            Kind::SchemaVersion,
            format!("unsupported schema_version {found}"),
            file,
            Some(version.schema_version.span()),
            "unsupported version",
        )
        .with_help(format!(
            "this version of Argus reads schema_version = {SCHEMA_VERSION}"
        )));
    }
    toml::from_str(&file.text).map_err(|err| syntax(file, &err))
}

fn syntax(file: &SourceFile, err: &toml::de::Error) -> ScenarioError {
    ScenarioError::at(
        Kind::Syntax,
        format!(
            "invalid {}: {}",
            file.path.display(),
            err.message().trim_end()
        ),
        file,
        err.span(),
        "here",
    )
}

fn start(file: &SourceFile, raw: &Spanned<String>) -> Result<Epoch, ScenarioError> {
    let epoch = Epoch::from_str(raw.get_ref()).map_err(|err| {
        ScenarioError::at(
            Kind::Start,
            format!("invalid start `{}`: {err}", raw.get_ref()),
            file,
            Some(raw.span()),
            "not a time",
        )
        .with_help("write a UTC time such as \"2026-12-01T00:00:00 UTC\"")
    })?;
    tai_ns(epoch).map_err(|err| {
        ScenarioError::at(
            Kind::Start,
            err.to_string(),
            file,
            Some(raw.span()),
            "out of range",
        )
    })?;
    Ok(epoch)
}

/// A positive duration such as `"7d"` or `"20s"`; see [`duration::parse`].
fn positive_duration(
    file: &SourceFile,
    raw: &Spanned<String>,
    what: &str,
) -> Result<Duration, ScenarioError> {
    duration::parse(raw.get_ref()).map_err(|err| {
        let label = match err {
            DurationError::Zero => "zero",
            DurationError::Format | DurationError::Overflow => "not a duration",
        };
        ScenarioError::at(
            Kind::Duration,
            format!("invalid {what} `{}`: {err}", raw.get_ref()),
            file,
            Some(raw.span()),
            label,
        )
        .with_help("write a positive whole number and a unit (s, m, h or d), such as \"7d\", \"36h\" or \"20s\"")
    })
}

fn catalog(file: &SourceFile, raw: RawCatalog) -> Result<CatalogRef, ScenarioError> {
    let snapshot = raw.snapshot.get_ref();
    if snapshot == SAMPLE {
        if let Some(sha256) = raw.sha256 {
            return Err(ScenarioError::at(
                Kind::Catalog,
                "sha256 applies only to a snapshot file, not to the bundled sample",
                file,
                Some(sha256.span()),
                "not used with snapshot = \"sample\"",
            ));
        }
        return Ok(CatalogRef::Sample);
    }
    if snapshot.is_empty() || snapshot.contains(['/', '\\']) || snapshot == ".." {
        return Err(ScenarioError::at(
            Kind::Catalog,
            format!("snapshot `{snapshot}` is not a file name"),
            file,
            Some(raw.snapshot.span()),
            "not a file name",
        )
        .with_help("name a snapshot file in the data directory, or \"sample\""));
    }
    let sha256 = raw
        .sha256
        .map(|sha256| {
            let hex = sha256.get_ref();
            if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                Ok(hex.to_ascii_lowercase())
            } else {
                Err(ScenarioError::at(
                    Kind::Catalog,
                    "catalog sha256 is not 64 hexadecimal digits",
                    file,
                    Some(sha256.span()),
                    "not a SHA-256",
                ))
            }
        })
        .transpose()?;
    Ok(CatalogRef::Snapshot {
        file: snapshot.clone(),
        sha256,
    })
}

fn population(
    file: &SourceFile,
    raw: Option<RawPopulation>,
) -> Result<PopulationFilter, ScenarioError> {
    let Some(raw) = raw else {
        return Ok(PopulationFilter::default());
    };
    let classes = raw
        .classes
        .map(|codes| {
            codes
                .iter()
                .map(|code| {
                    OrbitClass::from_str(code.get_ref()).map_err(|err| {
                        let known: Vec<&str> =
                            OrbitClass::ALL.iter().map(|class| class.code()).collect();
                        ScenarioError::at(
                            Kind::OrbitClass,
                            err.to_string(),
                            file,
                            Some(code.span()),
                            "not an ESA orbit class",
                        )
                        .with_help(format!("known classes: {}", known.join(", ")))
                    })
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?
        .map(sorted);
    // A filter is a set: order and repetition carry no meaning.
    Ok(PopulationFilter {
        classes,
        norad: raw
            .norad
            .map(|ids| sorted(ids.into_iter().map(NoradId).collect())),
        limit: raw.limit,
    })
}

fn sorted<T: Ord>(mut items: Vec<T>) -> Vec<T> {
    items.sort_unstable();
    items.dedup();
    items
}

fn engine(file: &SourceFile, raw: Option<RawEngine>) -> Result<EngineSettings, ScenarioError> {
    let Some(raw) = raw else {
        return Ok(EngineSettings::default());
    };
    let given = |raw: Option<&Spanned<String>>, what: &str, default: Duration| {
        raw.map_or(Ok((default, None)), |raw| {
            positive_duration(file, raw, what).map(|d| (d, Some(raw.span())))
        })
    };
    let (window, window_span) = given(raw.window.as_ref(), "engine window", defaults::WINDOW)?;
    let steps = raw.step.as_ref();
    let bands = [
        (
            "LEO",
            steps.and_then(|s| s.leo.as_ref()),
            defaults::STEP_LEO,
        ),
        (
            "MEO",
            steps.and_then(|s| s.meo.as_ref()),
            defaults::STEP_MEO,
        ),
        (
            "GEO",
            steps.and_then(|s| s.geo.as_ref()),
            defaults::STEP_GEO,
        ),
    ];
    let mut parsed = [Duration::ZERO; 3];
    for ((band, raw_step, default), slot) in bands.into_iter().zip(&mut parsed) {
        let (step, step_span) = given(raw_step, &format!("{band} step"), default)?;
        if window.as_nanos() % step.as_nanos() != 0 {
            let message = format!(
                "the engine window {} is not a whole number of {band} steps of {}",
                duration::format(window),
                duration::format(step)
            );
            let (span, label) = match (window_span.clone(), step_span) {
                (Some(span), _) => (span, format!("not a multiple of the {band} step")),
                (None, step_span) => (
                    step_span.unwrap_or_default(),
                    format!(
                        "does not divide the default window of {}",
                        duration::format(defaults::WINDOW)
                    ),
                ),
            };
            return Err(
                ScenarioError::at(Kind::EngineWindow, message, file, Some(span), label)
                    .with_help("choose sample steps that divide the window"),
            );
        }
        *slot = step;
    }
    let [leo, meo, geo] = parsed;
    Ok(EngineSettings {
        window: Seconds(window.as_secs_f64()),
        step_leo: Seconds(leo.as_secs_f64()),
        step_meo: Seconds(meo.as_secs_f64()),
        step_geo: Seconds(geo.as_secs_f64()),
        peak_search: raw.peak_search.unwrap_or(defaults::PEAK_SEARCH),
    })
}

/// A sensor and where its id is written.
struct Placed {
    spec: SensorSpec,
    /// Index into the list of files.
    file: usize,
    span: Range<usize>,
}

/// Included sensors in include order, then `exclude`, then inline sensors;
/// sorted by id.
fn sensors(
    main: &SourceFile,
    network: Option<RawNetwork>,
    inline: Vec<RawSensor>,
    read: &dyn Fn(&Path) -> io::Result<String>,
) -> Result<Vec<SensorSpec>, ScenarioError> {
    let mut files = vec![main.clone()];
    let mut placed: Vec<Placed> = Vec::new();
    let (includes, excludes) = network.map_or((Vec::new(), Vec::new()), |network| {
        (
            network.include.map_or_else(Vec::new, Spanned::into_inner),
            network.exclude.map_or_else(Vec::new, Spanned::into_inner),
        )
    });

    let base = main.path.parent().unwrap_or_else(|| Path::new(""));
    for include in includes {
        let path = base.join(include.get_ref());
        let text = read(&path).map_err(|err| {
            ScenarioError::at(
                Kind::MissingInclude,
                format!("cannot read network file {}", path.display()),
                main,
                Some(include.span()),
                "included here",
            )
            .with_help("include paths are relative to the including file")
            .with_cause(err)
        })?;
        let file = SourceFile { path, text };
        let raw: RawNetworkFile = parse_file(&file)?;
        if let Some(nested) = raw.network {
            let span = nested
                .include
                .as_ref()
                .map(Spanned::span)
                .or_else(|| nested.exclude.as_ref().map(Spanned::span));
            return Err(ScenarioError::at(
                Kind::NestedInclude,
                format!(
                    "network file {} has a [network] table; nested includes are not allowed",
                    file.path.display()
                ),
                &file,
                span,
                "nested include",
            )
            .with_help("list every network file in the scenario's [network] include"));
        }
        let index = files.len();
        files.push(file);
        for raw in raw.sensor {
            let (spec, span) = sensor(&files[index], raw)?;
            add(&mut placed, &files, spec, index, span)?;
        }
    }

    for exclude in excludes {
        let id = exclude.get_ref();
        let Some(position) = placed.iter().position(|p| p.spec.id.0 == *id) else {
            return Err(ScenarioError::at(
                Kind::UnknownExclude,
                format!("exclude names `{id}`, which no included network defines"),
                main,
                Some(exclude.span()),
                "unknown sensor id",
            ));
        };
        placed.remove(position);
    }

    for raw in inline {
        let (spec, span) = sensor(main, raw)?;
        add(&mut placed, &files, spec, 0, span)?;
    }

    let mut sensors: Vec<SensorSpec> = placed.into_iter().map(|p| p.spec).collect();
    sensors.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(sensors)
}

/// Appends a sensor unless its id is taken.
fn add(
    placed: &mut Vec<Placed>,
    files: &[SourceFile],
    spec: SensorSpec,
    file: usize,
    span: Range<usize>,
) -> Result<(), ScenarioError> {
    if let Some(first) = placed.iter().find(|p| p.spec.id == spec.id) {
        let message = format!("duplicate sensor id `{}`", spec.id);
        let err = ScenarioError::at(
            Kind::DuplicateSensor,
            message,
            &files[file],
            Some(span),
            "defined again here",
        )
        .with_help("sensor ids must be unique; use exclude to drop an included sensor");
        return Err(if first.file == file {
            err.with_label(first.span.clone(), "first defined here")
        } else {
            err.with_related(
                format!("`{}` is first defined here", spec.id),
                &files[first.file],
                first.span.clone(),
                "first defined here",
            )
        });
    }
    placed.push(Placed { spec, file, span });
    Ok(())
}

/// Checks one sensor; returns it with the span of its id.
fn sensor(file: &SourceFile, raw: RawSensor) -> Result<(SensorSpec, Range<usize>), ScenarioError> {
    let id = raw.id.get_ref();
    // TOML allows nan and inf, which JSON (and so the hash) cannot carry.
    let numbers = [
        ("latitude_deg", Some(&raw.latitude_deg)),
        ("longitude_deg", Some(&raw.longitude_deg)),
        ("altitude_km", Some(&raw.altitude_km)),
        ("min_elevation_deg", Some(&raw.min_elevation_deg)),
        ("max_range_km", raw.max_range_km.as_ref()),
        ("sun_elevation_max_deg", raw.sun_elevation_max_deg.as_ref()),
    ]
    .into_iter()
    .chain(
        raw.azimuth_deg
            .iter()
            .flatten()
            .map(|value| ("azimuth_deg", Some(value))),
    )
    .chain(
        raw.elevation_deg
            .iter()
            .flatten()
            .map(|value| ("elevation_deg", Some(value))),
    );
    for (name, value) in numbers {
        if let Some(value) = value.filter(|value| !value.get_ref().is_finite()) {
            return Err(ScenarioError::at(
                Kind::NonFinite,
                format!(
                    "sensor `{id}`: {name} is {}, not a finite number",
                    value.get_ref()
                ),
                file,
                Some(value.span()),
                "not finite",
            ));
        }
    }
    let latitude = *raw.latitude_deg.get_ref();
    if !(-90.0..=90.0).contains(&latitude) {
        return Err(ScenarioError::at(
            Kind::Latitude,
            format!("sensor `{id}`: latitude {latitude}° is not within ±90°"),
            file,
            Some(raw.latitude_deg.span()),
            "out of range",
        ));
    }
    let longitude = *raw.longitude_deg.get_ref();
    if !(-180.0..=360.0).contains(&longitude) {
        return Err(ScenarioError::at(
            Kind::Longitude,
            format!("sensor `{id}`: longitude {longitude}° is not within -180° to 360°"),
            file,
            Some(raw.longitude_deg.span()),
            "out of range",
        ));
    }
    let (kind, sun_elevation_max) = match (raw.kind, raw.sun_elevation_max_deg) {
        (RawSensorKind::Radar, Some(sun)) => {
            return Err(ScenarioError::at(
                Kind::SunElevationOnRadar,
                format!("sensor `{id}`: sun_elevation_max_deg applies only to optical sensors"),
                file,
                Some(sun.span()),
                "set on a radar",
            )
            .with_help("remove it, or set kind = \"optical\""));
        }
        (RawSensorKind::Radar, None) => (SensorKind::Radar, None),
        (RawSensorKind::Optical, sun) => (
            SensorKind::Optical,
            Some(sun.map_or(DEFAULT_SUN_ELEVATION_MAX, |sun| Deg(*sun.get_ref()))),
        ),
    };
    let span = raw.id.span();
    let spec = SensorSpec {
        id: SensorId(raw.id.into_inner()),
        kind,
        latitude: Deg(latitude),
        longitude: Deg(longitude),
        altitude: Km(raw.altitude_km.into_inner()),
        min_elevation: Deg(raw.min_elevation_deg.into_inner()),
        max_range: raw.max_range_km.map(|range| Km(range.into_inner())),
        azimuth: raw
            .azimuth_deg
            .map(|[from, to]| (Deg(from.into_inner()), Deg(to.into_inner()))),
        elevation: raw
            .elevation_deg
            .map(|[low, high]| (Deg(low.into_inner()), Deg(high.into_inner()))),
        sun_elevation_max,
        source: raw.source,
    };
    Ok((spec, span))
}
