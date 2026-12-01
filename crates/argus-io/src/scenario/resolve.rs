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
use super::suggest;
use super::{
    CatalogRef, DEFAULT_SUN_ELEVATION_MAX, EngineField, EngineSettings, EngineSettingsProblem,
    PopulationFilter, SCHEMA_VERSION, Scenario, SensorKind, SensorSpec, SensorSpecProblem,
    TruthModel, defaults, tai_ns,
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

/// A TOML or schema error. The file is named in the message only when
/// there is no location, which would name it; a misspelt key or value gets
/// the closest expected one as help.
fn syntax(file: &SourceFile, err: &toml::de::Error) -> ScenarioError {
    let message = err.message().trim_end();
    let Some(span) = err.span() else {
        return ScenarioError::at(
            Kind::Syntax,
            format!("invalid {}: {message}", file.path.display()),
            file,
            None,
            "here",
        );
    };
    if let Some((name, expected)) = suggest::unknown_name(message)
        && let Some(close) = suggest::closest(name, expected.iter().copied())
    {
        let what = if message.starts_with("unknown field") {
            "field"
        } else {
            "value"
        };
        return ScenarioError::at(
            Kind::Syntax,
            format!("unknown {what} `{name}`"),
            file,
            Some(span),
            format!("unknown {what}"),
        )
        .with_help(format!("did you mean `{close}`?"));
    }
    ScenarioError::at(Kind::Syntax, message, file, Some(span), "here")
}

fn start(file: &SourceFile, raw: &Spanned<String>) -> Result<Epoch, ScenarioError> {
    let epoch = Epoch::from_str(raw.get_ref()).map_err(|err| {
        ScenarioError::at(
            Kind::Start,
            format!(
                "invalid start `{}`: {}",
                raw.get_ref(),
                crate::time::parse_problem(&err)
            ),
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
    if !crate::catalog::is_snapshot_name(snapshot) {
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
    // A filter that selects nothing is a mistake, not an empty run.
    let empty = |what: &str, span: Range<usize>, label: &str, help: &str| {
        ScenarioError::at(
            Kind::EmptyPopulation,
            format!("the population {what} selects no objects"),
            file,
            Some(span),
            label,
        )
        .with_help(help)
    };
    let omit = "omit the key to select every object";
    if let Some(classes) = &raw.classes
        && classes.get_ref().is_empty()
    {
        return Err(empty("classes list", classes.span(), "empty list", omit));
    }
    if let Some(norad) = &raw.norad
        && norad.get_ref().is_empty()
    {
        return Err(empty("norad list", norad.span(), "empty list", omit));
    }
    if let Some(limit) = &raw.limit
        && *limit.get_ref() == 0
    {
        return Err(empty(
            "limit 0",
            limit.span(),
            "zero",
            "set a positive limit, or omit it",
        ));
    }
    let classes = raw
        .classes
        .map(|codes| {
            codes
                .get_ref()
                .iter()
                .map(|code| {
                    OrbitClass::from_str(code.get_ref()).map_err(|err| {
                        let known: Vec<&str> =
                            OrbitClass::ALL.iter().map(|class| class.code()).collect();
                        // The codes are upper case; `leo` is as close as `LEO`.
                        let typo = code.get_ref().to_ascii_uppercase();
                        let help = match suggest::closest(&typo, known.iter().copied()) {
                            Some(close) => format!("did you mean `{close}`?"),
                            None => format!("known classes: {}", known.join(", ")),
                        };
                        ScenarioError::at(
                            Kind::OrbitClass,
                            err.to_string(),
                            file,
                            Some(code.span()),
                            "not an ESA orbit class",
                        )
                        .with_help(help)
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
            .map(|ids| sorted(ids.into_inner().into_iter().map(NoradId).collect())),
        limit: raw.limit.map(Spanned::into_inner),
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
    let steps = raw.step.as_ref();
    let given = [
        (EngineField::Window, raw.window.as_ref(), defaults::WINDOW),
        (
            EngineField::StepLeo,
            steps.and_then(|s| s.leo.as_ref()),
            defaults::STEP_LEO,
        ),
        (
            EngineField::StepMeo,
            steps.and_then(|s| s.meo.as_ref()),
            defaults::STEP_MEO,
        ),
        (
            EngineField::StepGeo,
            steps.and_then(|s| s.geo.as_ref()),
            defaults::STEP_GEO,
        ),
    ];
    let mut values = Vec::with_capacity(given.len());
    for (field, raw, default) in given {
        values.push(match raw {
            Some(raw) => EngineValue {
                field,
                duration: positive_duration(file, raw, &format!("engine {}", field.name()))?,
                span: Some(raw.span()),
            },
            None => EngineValue {
                field,
                duration: default,
                span: None,
            },
        });
    }
    let seconds = |field| Seconds(EngineValue::of(&values, field).duration.as_secs_f64());
    let settings = EngineSettings {
        window: seconds(EngineField::Window),
        step_leo: seconds(EngineField::StepLeo),
        step_meo: seconds(EngineField::StepMeo),
        step_geo: seconds(EngineField::StepGeo),
        peak_search: raw.peak_search.unwrap_or(defaults::PEAK_SEARCH),
    };
    // The same checks as the engine's, so a scenario that loads also runs.
    settings
        .validate()
        .map_err(|problems| engine_error(file, &problems, &values))?;
    Ok(settings)
}

/// An `[engine]` duration as given, or its default.
struct EngineValue {
    field: EngineField,
    duration: Duration,
    /// Where it is written; `None` for a default.
    span: Option<Range<usize>>,
}

impl EngineValue {
    /// The value of `field`; [`engine`] gives every field one.
    fn of(values: &[Self], field: EngineField) -> &Self {
        values
            .iter()
            .find(|v| v.field == field)
            .unwrap_or_else(|| unreachable!("every engine field has a value"))
    }
}

/// One error for every `[engine]` problem, located like [`sensor_error`].
/// Scenario durations are whole seconds, so they are written as in the
/// file, such as `1h`.
fn engine_error(
    file: &SourceFile,
    problems: &[EngineSettingsProblem],
    values: &[EngineValue],
) -> ScenarioError {
    let window = EngineValue::of(values, EngineField::Window);
    let window_text = duration::format(window.duration);
    let text = |problem: &EngineSettingsProblem| {
        let field = problem.field();
        let value = duration::format(EngineValue::of(values, field).duration);
        match problem {
            EngineSettingsProblem::NotMultiple { .. } => format!(
                "the engine window {window_text} is not a whole multiple of the {} {value}",
                field.name()
            ),
            EngineSettingsProblem::StepTooLong { .. } => {
                format!("the engine {} {value} is longer than a day", field.name())
            }
            _ => problem.to_string(),
        }
    };
    // The location and label of a problem: a misfit step is marked at the
    // window if the window is written, else at the step.
    let place = |problem: &EngineSettingsProblem| {
        let field = problem.field();
        let span = EngineValue::of(values, field).span.clone();
        match problem {
            EngineSettingsProblem::NotMultiple { .. } => match &window.span {
                Some(window) => (
                    Some(window.clone()),
                    format!("not a multiple of the {}", field.name()),
                ),
                None => (
                    span,
                    format!("does not divide the default window of {window_text}"),
                ),
            },
            EngineSettingsProblem::StepTooLong { .. } => (span, "longer than a day".to_owned()),
            EngineSettingsProblem::NotPositive { .. } => (span, "not positive".to_owned()),
            EngineSettingsProblem::NotWholeMs { .. } => (span, "not whole milliseconds".to_owned()),
        }
    };
    let message: Vec<String> = problems.iter().map(text).collect();
    let (kind, help) = match problems.first() {
        Some(EngineSettingsProblem::NotMultiple { .. }) => (
            Kind::EngineWindow,
            "choose sample steps that divide the window",
        ),
        Some(EngineSettingsProblem::StepTooLong { .. }) => {
            (Kind::EngineStep, "choose sample steps of at most \"1d\"")
        }
        _ => (Kind::Duration, "write a positive whole number and a unit"),
    };
    let mut problems = problems.iter();
    let (span, label) = problems.next().map_or((None, String::new()), &place);
    let mut err = ScenarioError::at(kind, message.join("; "), file, span, label).with_help(help);
    for problem in problems {
        if let (Some(span), label) = place(problem) {
            err = err.with_label(span, label);
        }
    }
    err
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

    for (i, exclude) in excludes.iter().enumerate() {
        let id = exclude.get_ref();
        if let Some(first) = excludes[..i].iter().find(|e| e.get_ref() == id) {
            return Err(ScenarioError::at(
                Kind::DuplicateExclude,
                format!("exclude names `{id}` twice"),
                main,
                Some(exclude.span()),
                "excluded again here",
            )
            .with_label(first.span(), "first excluded here")
            .with_help("list each sensor once"));
        }
        let Some(position) = placed.iter().position(|p| p.spec.id.0 == *id) else {
            let ids = placed.iter().map(|p| p.spec.id.0.as_str());
            let help = match suggest::closest(id, ids.clone()) {
                Some(close) => format!("did you mean `{close}`?"),
                None if placed.is_empty() => "the included networks define no sensors".to_owned(),
                None => {
                    let mut ids: Vec<&str> = ids.collect();
                    ids.sort_unstable();
                    format!("the included sensors are {}", ids.join(", "))
                }
            };
            return Err(ScenarioError::at(
                Kind::UnknownExclude,
                format!("exclude names `{id}`, which no included network defines"),
                main,
                Some(exclude.span()),
                "unknown sensor id",
            )
            .with_help(help));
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
    let id = raw.id.get_ref().clone();
    let spans = FieldSpans::of(&raw);
    let sun = raw.sun_elevation_max_deg.map(|sun| Deg(sun.into_inner()));
    // A radar keeps a given Sun limit so that the check below reports it.
    let (kind, sun_elevation_max) = match raw.kind {
        RawSensorKind::Radar => (SensorKind::Radar, sun),
        RawSensorKind::Optical => (
            SensorKind::Optical,
            Some(sun.unwrap_or(DEFAULT_SUN_ELEVATION_MAX)),
        ),
    };
    let span = raw.id.span();
    let spec = SensorSpec {
        id: SensorId(raw.id.into_inner()),
        kind,
        latitude: Deg(raw.latitude_deg.into_inner()),
        longitude: Deg(raw.longitude_deg.into_inner()),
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
    // The same checks as the sensor constructors, so a scenario that loads
    // also builds. TOML allows nan and inf, which JSON (and so the hash)
    // cannot carry; they are caught here too.
    spec.validate()
        .map_err(|problems| sensor_error(file, &id, &spans, &problems))?;
    Ok((spec, span))
}

/// Where each checked key of a `[[sensor]]` table is written.
struct FieldSpans {
    fields: Vec<(&'static str, Range<usize>)>,
    /// Each bound of `azimuth_deg` and `elevation_deg`, with its value.
    bounds: Vec<(&'static str, f64, Range<usize>)>,
}

impl FieldSpans {
    fn of(raw: &RawSensor) -> Self {
        let pair = |pair: &[Spanned<f64>; 2]| pair[0].span().start..pair[1].span().end;
        let mut fields = vec![
            ("latitude_deg", raw.latitude_deg.span()),
            ("longitude_deg", raw.longitude_deg.span()),
            ("altitude_km", raw.altitude_km.span()),
            ("min_elevation_deg", raw.min_elevation_deg.span()),
        ];
        fields.extend(
            raw.max_range_km
                .as_ref()
                .map(|v| ("max_range_km", v.span())),
        );
        fields.extend(raw.azimuth_deg.as_ref().map(|v| ("azimuth_deg", pair(v))));
        fields.extend(
            raw.elevation_deg
                .as_ref()
                .map(|v| ("elevation_deg", pair(v))),
        );
        fields.extend(
            raw.sun_elevation_max_deg
                .as_ref()
                .map(|v| ("sun_elevation_max_deg", v.span())),
        );
        let bounds = [
            ("azimuth_deg", &raw.azimuth_deg),
            ("elevation_deg", &raw.elevation_deg),
        ]
        .into_iter()
        .flat_map(|(name, pair)| {
            pair.iter()
                .flatten()
                .map(move |v| (name, *v.get_ref(), v.span()))
        })
        .collect();
        Self { fields, bounds }
    }

    /// The span of a problem: the offending bound for a non-finite bound of
    /// a pair, else the whole value.
    fn of_problem(&self, problem: &SensorSpecProblem) -> Option<Range<usize>> {
        if let SensorSpecProblem::NonFinite { field, value } = problem
            && let Some((_, _, span)) = self
                .bounds
                .iter()
                .find(|(name, v, _)| name == field && v.to_bits() == value.to_bits())
        {
            return Some(span.clone());
        }
        self.get(problem.field())
    }

    /// The span of `field`, or of the table's id if the key is absent.
    fn get(&self, field: &str) -> Option<Range<usize>> {
        self.fields
            .iter()
            .find(|(name, _)| *name == field)
            .map(|(_, span)| span.clone())
    }
}

/// One error for every problem of sensor `id`: the first labelled as the
/// primary location, the others as secondary labels.
fn sensor_error(
    file: &SourceFile,
    id: &str,
    spans: &FieldSpans,
    problems: &[SensorSpecProblem],
) -> ScenarioError {
    let label = |problem: &SensorSpecProblem| match problem {
        SensorSpecProblem::NonFinite { .. } => "not finite",
        SensorSpecProblem::ZeroWidthSector(..) => "zero width",
        SensorSpecProblem::EmptyBand { .. } => "nothing visible",
        SensorSpecProblem::MaxRange(_) => "not positive",
        SensorSpecProblem::SunElevationOnRadar => "set on a radar",
        _ => "out of range",
    };
    let kind = match problems.first() {
        Some(SensorSpecProblem::NonFinite { .. }) => Kind::NonFinite,
        Some(SensorSpecProblem::Latitude(_)) => Kind::Latitude,
        Some(SensorSpecProblem::Longitude(_)) => Kind::Longitude,
        Some(SensorSpecProblem::SunElevationOnRadar) => Kind::SunElevationOnRadar,
        _ => Kind::SensorParameter,
    };
    let text: Vec<String> = problems.iter().map(ToString::to_string).collect();
    let on_radar = problems.contains(&SensorSpecProblem::SunElevationOnRadar);
    let mut problems = problems.iter();
    let first = problems.next();
    let mut err = ScenarioError::at(
        kind,
        format!("sensor `{id}`: {}", text.join("; ")),
        file,
        first.and_then(|p| spans.of_problem(p)),
        first.map_or("here", label),
    );
    if let Some(SensorSpecProblem::EmptyBand { band: true, .. }) = first
        && let Some(span) = spans.get("min_elevation_deg")
    {
        err = err.with_label(span, "with this minimum elevation");
    }
    for problem in problems {
        if let Some(span) = spans.of_problem(problem) {
            err = err.with_label(span, label(problem));
        }
    }
    if on_radar {
        err = err.with_help("remove sun_elevation_max_deg, or set kind = \"optical\"");
    }
    err
}
