//! Scenario format v1: parsing, include resolution, the canonical hash and
//! located diagnostics.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use argus_core::Epoch;
use argus_core::id::NoradId;
use argus_core::orbit_class::OrbitClass;
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km, Seconds};
use argus_io::scenario::{
    self, CatalogRef, EngineSettings, PopulationFilter, ScenarioError, ScenarioErrorKind,
    SensorKind, TruthModel,
};
use miette::{GraphicalReportHandler, GraphicalTheme};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/scenario")
        .join(name)
}

fn ids(scenario: &scenario::Scenario) -> Vec<&str> {
    scenario.sensors.iter().map(|s| s.id.0.as_str()).collect()
}

#[test]
fn minimal_scenario_parses() {
    let scenario = scenario::load(&fixture("minimal.toml")).unwrap();
    assert_eq!(scenario.name, "minimal");
    assert_eq!(scenario.seed, 7);
    assert_eq!(
        scenario.start,
        Epoch::from_str("2026-12-01T00:00:00 UTC").unwrap()
    );
    assert_eq!(scenario.duration, Seconds(36.0 * 3600.0));
    assert_eq!(scenario.catalog, CatalogRef::Sample);
    assert_eq!(scenario.population, PopulationFilter::default());
    assert_eq!(scenario.truth, TruthModel::Sgp4);
    assert_eq!(scenario.engine, EngineSettings::default());
    assert_eq!(
        scenario.engine,
        EngineSettings {
            window: Seconds(3600.0),
            step_leo: Seconds(20.0),
            step_meo: Seconds(120.0),
            step_geo: Seconds(600.0),
            peak_search: true,
        }
    );
    assert_eq!(ids(&scenario), ["solo"]);
    let solo = &scenario.sensors[0];
    assert_eq!(solo.kind, SensorKind::Radar);
    assert_eq!(solo.latitude, Deg(10.0));
    assert_eq!(solo.longitude, Deg(20.0));
    assert_eq!(solo.altitude, Km(0.1));
    assert_eq!(solo.min_elevation, Deg(5.0));
    assert_eq!(solo.max_range, None);
    assert_eq!(solo.azimuth, None);
    assert_eq!(solo.elevation, None);
    assert_eq!(solo.sun_elevation_max, None);
    assert_eq!(solo.source, None);
    assert_eq!(scenario.sha256.len(), 64);
    assert_eq!(
        scenario.sha256,
        scenario::canonical_sha256(&scenario).unwrap()
    );
}

#[test]
fn include_exclude_and_inline_resolve_in_order() {
    let scenario = scenario::load(&fixture("mixed.toml")).unwrap();
    // Sorted by id; the included `x-drop` is excluded and the inline one
    // with the same id takes its place.
    assert_eq!(
        ids(&scenario),
        ["a-optical", "b-radar", "c-radar", "d-inline", "x-drop"]
    );
    let by_id = |id: &str| {
        scenario
            .sensors
            .iter()
            .find(|s| s.id == SensorId(id.to_owned()))
            .unwrap()
    };
    let x = by_id("x-drop");
    assert_eq!(x.kind, SensorKind::Optical);
    assert_eq!(x.latitude, Deg(5.0));
    assert_eq!(x.sun_elevation_max, Some(Deg(-18.0)));
    // Optical sensors default to a Sun elevation of at most -12 degrees.
    let a = by_id("a-optical");
    assert_eq!(a.sun_elevation_max, Some(Deg(-12.0)));
    assert_eq!(a.elevation, Some((Deg(20.0), Deg(85.0))));
    let c = by_id("c-radar");
    assert_eq!(c.azimuth, Some((Deg(270.0), Deg(90.0))));
    assert_eq!(c.max_range, Some(Km(4000.0)));
    assert_eq!(c.source.as_deref(), Some("https://example.org/c-radar"));

    assert_eq!(
        scenario.catalog,
        CatalogRef::Snapshot {
            file: "spacetrack-2026-11-30.json".to_owned(),
            sha256: Some(
                "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff".to_owned()
            ),
        }
    );
    assert_eq!(
        scenario.population,
        PopulationFilter {
            classes: Some(vec![OrbitClass::Geo, OrbitClass::Leo]),
            norad: Some(vec![NoradId(20580), NoradId(25544)]),
            limit: Some(1000),
        }
    );
    assert_eq!(scenario.truth, TruthModel::Numerical);
    assert_eq!(
        scenario.engine,
        EngineSettings {
            window: Seconds(7200.0),
            step_leo: Seconds(30.0),
            step_meo: Seconds(120.0),
            step_geo: Seconds(600.0),
            peak_search: false,
        }
    );
    assert_eq!(scenario.duration, Seconds(7.0 * 86_400.0));
}

#[test]
fn hash_ignores_formatting() {
    let mixed = scenario::load(&fixture("mixed.toml")).unwrap();
    let reformatted = scenario::load(&fixture("mixed-reformatted.toml")).unwrap();
    let inlined = scenario::load(&fixture("mixed-inlined.toml")).unwrap();
    assert_eq!(mixed.sha256, reformatted.sha256);
    assert_eq!(mixed.sha256, inlined.sha256);

    let minimal = scenario::load(&fixture("minimal.toml")).unwrap();
    assert_ne!(mixed.sha256, minimal.sha256);

    // Any change of a value changes the hash.
    let mut changed = mixed.clone();
    changed.seed += 1;
    assert_ne!(scenario::canonical_sha256(&changed).unwrap(), mixed.sha256);
}

#[test]
fn hash_ignores_the_sign_of_zero() {
    let main = format!(
        "{HEAD}{}",
        sensor("s1", "radar", "azimuth_deg = [0.0, 90.0]\n")
    );
    let negative = main
        .replace("altitude_km = 0.0", "altitude_km = -0.0")
        .replace("[0.0, 90.0]", "[-0.0, 90.0]");
    let a = parse_with(&main, &[]).unwrap();
    let b = parse_with(&negative, &[]).unwrap();
    assert!(b.sensors[0].altitude.0.is_sign_negative());
    assert_eq!(a.sha256, b.sha256);
    let json = scenario::to_json(&b).unwrap();
    assert!(!json.contains("-0.0"), "{json}");
    assert_eq!(scenario::from_json(&json).unwrap().sha256, b.sha256);
}

#[test]
fn scenario_round_trips_through_json() {
    let mixed = scenario::load(&fixture("mixed.toml")).unwrap();
    let json = scenario::to_json(&mixed).unwrap();
    let back = scenario::from_json(&json).unwrap();
    assert_eq!(back, mixed);
}

// ---------------------------------------------------------------------------
// Diagnostics

const HEAD: &str = r#"schema_version = 1
name = "bad"
seed = 1
start = "2026-12-01T00:00:00 UTC"
duration = "1d"

[catalog]
snapshot = "sample"

[truth]
model = "sgp4"
"#;

fn sensor(id: &str, kind: &str, extra: &str) -> String {
    format!(
        "\n[[sensor]]\nid = \"{id}\"\nkind = \"{kind}\"\nlatitude_deg = 1.0\nlongitude_deg = 2.0\n\
         altitude_km = 0.0\nmin_elevation_deg = 5.0\n{extra}"
    )
}

/// The scenario at `main.toml` with `files` as the other files that exist.
fn parse_with(main: &str, files: &[(&str, &str)]) -> Result<scenario::Scenario, ScenarioError> {
    let files: BTreeMap<PathBuf, String> = files
        .iter()
        .map(|(name, text)| (Path::new("dir").join(name), (*text).to_owned()))
        .collect();
    let read = move |path: &Path| {
        files
            .get(path)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such file"))
    };
    scenario::parse(main, Path::new("dir/main.toml"), &read)
}

fn render(err: &ScenarioError) -> String {
    let mut out = String::new();
    let rendered = GraphicalReportHandler::new_themed(GraphicalTheme::unicode_nocolor())
        .with_width(200)
        .render_report(&mut out, err);
    assert!(rendered.is_ok(), "rendering failed");
    out
}

/// `file:line:column` (1-based) of `token`, searched for after the first
/// occurrence of `anchor` in `text`.
fn location(file: &str, text: &str, anchor: &str, token: &str) -> String {
    let start = text.find(anchor).unwrap_or_else(|| panic!("no {anchor:?}"));
    let offset = start
        + text[start..]
            .find(token)
            .unwrap_or_else(|| panic!("no {token:?}"));
    let before = &text[..offset];
    let line = before.matches('\n').count() + 1;
    let column = offset - before.rfind('\n').map_or(0, |i| i + 1) + 1;
    format!("{file}:{line}:{column}")
}

struct Case {
    name: &'static str,
    main: String,
    files: Vec<(&'static str, String)>,
    kind: ScenarioErrorKind,
    /// (file, anchor, token) of every location the report must show.
    at: Vec<(&'static str, &'static str, &'static str)>,
}

#[expect(clippy::too_many_lines, reason = "one table of cases")]
fn cases() -> Vec<Case> {
    let network = |body: &str| format!("schema_version = 1\n{body}");
    let include_net = format!("{HEAD}\n[network]\ninclude = [\"net.toml\"]\n");
    vec![
        Case {
            name: "unsupported schema version",
            main: HEAD.replace("schema_version = 1", "schema_version = 2"),
            files: vec![],
            kind: ScenarioErrorKind::SchemaVersion,
            at: vec![("main.toml", "schema_version = 2", "2")],
        },
        Case {
            name: "unsupported schema version in a network",
            main: include_net.clone(),
            files: vec![("net.toml", "schema_version = 3\n".to_owned())],
            kind: ScenarioErrorKind::SchemaVersion,
            at: vec![("net.toml", "schema_version = 3", "3")],
        },
        Case {
            name: "unknown field in the scenario",
            main: format!("{HEAD}\n[population]\nlimit = 3\nclasess = [\"LEO\"]\n"),
            files: vec![],
            kind: ScenarioErrorKind::Syntax,
            at: vec![("main.toml", "clasess", "clasess")],
        },
        Case {
            name: "unknown field in an included network",
            main: include_net.clone(),
            files: vec![(
                "net.toml",
                network(&sensor("n1", "radar", "colour = \"red\"\n")),
            )],
            kind: ScenarioErrorKind::Syntax,
            at: vec![("net.toml", "colour", "colour")],
        },
        Case {
            name: "invalid TOML in an included network",
            main: include_net.clone(),
            files: vec![("net.toml", network("[[sensor]\nid = 1\n"))],
            kind: ScenarioErrorKind::Syntax,
            // The parser stops at the end of the unclosed header.
            at: vec![("net.toml", "[[sensor]", "\n")],
        },
        Case {
            name: "duplicate id in one file",
            main: format!(
                "{HEAD}{}{}",
                sensor("twin", "radar", ""),
                sensor("twin", "optical", "")
            ),
            files: vec![],
            kind: ScenarioErrorKind::DuplicateSensor,
            at: vec![("main.toml", "\"twin\"\nkind = \"optical\"", "\"twin\"")],
        },
        Case {
            name: "duplicate id across two networks",
            main: format!("{HEAD}\n[network]\ninclude = [\"one.toml\", \"two.toml\"]\n"),
            files: vec![
                ("one.toml", network(&sensor("twin", "radar", ""))),
                ("two.toml", network(&sensor("twin", "radar", ""))),
            ],
            kind: ScenarioErrorKind::DuplicateSensor,
            at: vec![
                ("two.toml", "id = \"twin\"", "\"twin\""),
                ("one.toml", "id = \"twin\"", "\"twin\""),
            ],
        },
        Case {
            name: "exclude names an unknown id",
            main: format!(
                "{HEAD}\n[network]\ninclude = [\"net.toml\"]\nexclude = [\"n1\", \"ghost\"]\n"
            ),
            files: vec![("net.toml", network(&sensor("n1", "radar", "")))],
            kind: ScenarioErrorKind::UnknownExclude,
            at: vec![("main.toml", "exclude", "\"ghost\"")],
        },
        Case {
            name: "missing include file",
            main: format!("{HEAD}\n[network]\ninclude = [\"missing.toml\"]\n"),
            files: vec![],
            kind: ScenarioErrorKind::MissingInclude,
            at: vec![("main.toml", "include", "\"missing.toml\"")],
        },
        Case {
            name: "nested include",
            main: include_net.clone(),
            files: vec![(
                "net.toml",
                network("\n[network]\ninclude = [\"other.toml\"]\n"),
            )],
            kind: ScenarioErrorKind::NestedInclude,
            at: vec![("net.toml", "include", "[\"other.toml\"]")],
        },
        Case {
            name: "latitude out of range in a network",
            main: include_net.clone(),
            files: vec![(
                "net.toml",
                network(
                    &sensor("n1", "radar", "").replace("latitude_deg = 1.0", "latitude_deg = 95.5"),
                ),
            )],
            kind: ScenarioErrorKind::Latitude,
            at: vec![("net.toml", "latitude_deg", "95.5")],
        },
        Case {
            name: "longitude out of range",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "").replace("longitude_deg = 2.0", "longitude_deg = -181.0")
            ),
            files: vec![],
            kind: ScenarioErrorKind::Longitude,
            at: vec![("main.toml", "longitude_deg", "-181.0")],
        },
        Case {
            name: "nan altitude",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "").replace("altitude_km = 0.0", "altitude_km = nan")
            ),
            files: vec![],
            kind: ScenarioErrorKind::NonFinite,
            at: vec![("main.toml", "altitude_km", "nan")],
        },
        Case {
            name: "infinite range in a network",
            main: include_net.clone(),
            files: vec![(
                "net.toml",
                network(&sensor("n1", "radar", "max_range_km = inf\n")),
            )],
            kind: ScenarioErrorKind::NonFinite,
            at: vec![("net.toml", "max_range_km", "inf")],
        },
        Case {
            name: "infinite elevation band bound",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "optical", "elevation_deg = [5.0, -inf]\n")
            ),
            files: vec![],
            kind: ScenarioErrorKind::NonFinite,
            at: vec![("main.toml", "elevation_deg", "-inf")],
        },
        Case {
            name: "nan Sun elevation",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "optical", "sun_elevation_max_deg = nan\n")
            ),
            files: vec![],
            kind: ScenarioErrorKind::NonFinite,
            at: vec![("main.toml", "sun_elevation_max_deg", "nan")],
        },
        Case {
            name: "Sun elevation on a radar",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "sun_elevation_max_deg = -6.0\n")
            ),
            files: vec![],
            kind: ScenarioErrorKind::SunElevationOnRadar,
            at: vec![("main.toml", "sun_elevation_max_deg", "-6.0")],
        },
        Case {
            name: "nan latitude",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "").replace("latitude_deg = 1.0", "latitude_deg = nan")
            ),
            files: vec![],
            kind: ScenarioErrorKind::NonFinite,
            at: vec![("main.toml", "latitude_deg", "nan")],
        },
        Case {
            name: "infinite longitude",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "").replace("longitude_deg = 2.0", "longitude_deg = -inf")
            ),
            files: vec![],
            kind: ScenarioErrorKind::NonFinite,
            at: vec![("main.toml", "longitude_deg", "-inf")],
        },
        Case {
            name: "nan elevation mask",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "")
                    .replace("min_elevation_deg = 5.0", "min_elevation_deg = nan")
            ),
            files: vec![],
            kind: ScenarioErrorKind::NonFinite,
            at: vec![("main.toml", "min_elevation_deg", "nan")],
        },
        Case {
            name: "elevation mask below -5",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "")
                    .replace("min_elevation_deg = 5.0", "min_elevation_deg = -5.5")
            ),
            files: vec![],
            kind: ScenarioErrorKind::SensorParameter,
            at: vec![("main.toml", "min_elevation_deg", "-5.5")],
        },
        Case {
            name: "elevation mask above 90",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "optical", "")
                    .replace("min_elevation_deg = 5.0", "min_elevation_deg = 90.5")
            ),
            files: vec![],
            kind: ScenarioErrorKind::SensorParameter,
            at: vec![("main.toml", "min_elevation_deg", "90.5")],
        },
        Case {
            name: "zero range",
            main: format!("{HEAD}{}", sensor("s1", "radar", "max_range_km = 0.0\n")),
            files: vec![],
            kind: ScenarioErrorKind::SensorParameter,
            at: vec![("main.toml", "max_range_km", "0.0")],
        },
        Case {
            name: "negative range",
            main: format!("{HEAD}{}", sensor("s1", "radar", "max_range_km = -100.0\n")),
            files: vec![],
            kind: ScenarioErrorKind::SensorParameter,
            at: vec![("main.toml", "max_range_km", "-100.0")],
        },
        Case {
            name: "nan azimuth",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "azimuth_deg = [nan, 10.0]\n")
            ),
            files: vec![],
            kind: ScenarioErrorKind::NonFinite,
            at: vec![("main.toml", "azimuth_deg", "nan")],
        },
        Case {
            name: "azimuth out of range",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "azimuth_deg = [-10.0, 90.0]\n")
            ),
            files: vec![],
            kind: ScenarioErrorKind::SensorParameter,
            at: vec![("main.toml", "azimuth_deg", "-10.0")],
        },
        Case {
            name: "zero-width azimuth sector",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "azimuth_deg = [45.0, 45.0]\n")
            ),
            files: vec![],
            kind: ScenarioErrorKind::SensorParameter,
            at: vec![("main.toml", "azimuth_deg", "45.0")],
        },
        Case {
            name: "elevation band out of range",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "elevation_deg = [0.0, 95.0]\n")
            ),
            files: vec![],
            kind: ScenarioErrorKind::SensorParameter,
            at: vec![("main.toml", "elevation_deg", "0.0")],
        },
        Case {
            name: "inverted elevation band",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "elevation_deg = [40.0, 30.0]\n")
            ),
            files: vec![],
            kind: ScenarioErrorKind::SensorParameter,
            at: vec![("main.toml", "elevation_deg", "40.0")],
        },
        Case {
            name: "elevation mask empties the band",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "radar", "").replace(
                    "min_elevation_deg = 5.0",
                    "min_elevation_deg = 50.0\nelevation_deg = [0.0, 40.0]"
                )
            ),
            files: vec![],
            kind: ScenarioErrorKind::SensorParameter,
            at: vec![("main.toml", "elevation_deg = [", "0.0")],
        },
        Case {
            name: "Sun elevation above 90",
            main: format!(
                "{HEAD}{}",
                sensor("s1", "optical", "sun_elevation_max_deg = 95.0\n")
            ),
            files: vec![],
            kind: ScenarioErrorKind::SensorParameter,
            at: vec![("main.toml", "sun_elevation_max_deg", "95.0")],
        },
        Case {
            name: "no sensors and no network",
            main: HEAD.to_owned(),
            files: vec![],
            kind: ScenarioErrorKind::NoSensors,
            at: vec![("main.toml", "schema_version", "schema_version")],
        },
        Case {
            name: "every included sensor excluded",
            main: format!("{HEAD}\n[network]\ninclude = [\"net.toml\"]\nexclude = [\"n1\"]\n"),
            files: vec![("net.toml", network(&sensor("n1", "radar", "")))],
            kind: ScenarioErrorKind::NoSensors,
            at: vec![("main.toml", "[network]", "[network]")],
        },
        Case {
            name: "spaced duration",
            main: HEAD.replace("duration = \"1d\"", "duration = \"36 h\""),
            files: vec![],
            kind: ScenarioErrorKind::Duration,
            at: vec![("main.toml", "duration", "\"36 h\"")],
        },
        Case {
            name: "zero duration",
            main: HEAD.replace("duration = \"1d\"", "duration = \"0s\""),
            files: vec![],
            kind: ScenarioErrorKind::Duration,
            at: vec![("main.toml", "duration", "\"0s\"")],
        },
        Case {
            name: "unparsable duration",
            main: HEAD.replace("duration = \"1d\"", "duration = \"-3h\""),
            files: vec![],
            kind: ScenarioErrorKind::Duration,
            at: vec![("main.toml", "duration", "\"-3h\"")],
        },
        Case {
            name: "unparsable start",
            main: HEAD.replace("2026-12-01T00:00:00 UTC", "yesterday"),
            files: vec![],
            kind: ScenarioErrorKind::Start,
            at: vec![("main.toml", "start", "\"yesterday\"")],
        },
        Case {
            name: "unknown orbit class",
            main: format!("{HEAD}\n[population]\nclasses = [\"LEO\", \"XYZ\"]\n"),
            files: vec![],
            kind: ScenarioErrorKind::OrbitClass,
            at: vec![("main.toml", "classes", "\"XYZ\"")],
        },
        Case {
            name: "window not a multiple of a step",
            main: format!("{HEAD}\n[engine]\nwindow = \"1h\"\nstep = {{ leo = \"7s\" }}\n"),
            files: vec![],
            kind: ScenarioErrorKind::EngineWindow,
            at: vec![("main.toml", "window", "\"1h\"")],
        },
        Case {
            name: "default window not a multiple of a step",
            main: format!("{HEAD}\n[engine]\nstep = {{ geo = \"7m\" }}\n"),
            files: vec![],
            kind: ScenarioErrorKind::EngineWindow,
            at: vec![("main.toml", "geo", "\"7m\"")],
        },
        Case {
            name: "step longer than a day",
            main: format!("{HEAD}\n[engine]\nwindow = \"2d\"\nstep = {{ geo = \"2d\" }}\n"),
            files: vec![],
            kind: ScenarioErrorKind::EngineStep,
            at: vec![("main.toml", "geo", "\"2d\"")],
        },
        Case {
            name: "snapshot named `.`",
            main: HEAD.replace("snapshot = \"sample\"", "snapshot = \".\""),
            files: vec![],
            kind: ScenarioErrorKind::Catalog,
            at: vec![("main.toml", "snapshot", "\".\"")],
        },
        Case {
            name: "population limit of zero",
            main: format!("{HEAD}\n[population]\nlimit = 0\n"),
            files: vec![],
            kind: ScenarioErrorKind::EmptyPopulation,
            at: vec![("main.toml", "limit", "0")],
        },
        Case {
            name: "empty norad list",
            main: format!("{HEAD}\n[population]\nnorad = []\n"),
            files: vec![],
            kind: ScenarioErrorKind::EmptyPopulation,
            at: vec![("main.toml", "norad", "[]")],
        },
        Case {
            name: "empty classes list",
            main: format!("{HEAD}\n[population]\nclasses = []\n"),
            files: vec![],
            kind: ScenarioErrorKind::EmptyPopulation,
            at: vec![("main.toml", "classes", "[]")],
        },
        Case {
            name: "exclude names a sensor twice",
            main: format!(
                "{HEAD}\n[network]\ninclude = [\"net.toml\"]\nexclude = [\"n1\", \"n1\"]\n"
            ),
            files: vec![(
                "net.toml",
                network(&format!(
                    "{}{}",
                    sensor("n1", "radar", ""),
                    sensor("n2", "radar", "")
                )),
            )],
            kind: ScenarioErrorKind::DuplicateExclude,
            // The repeat, not the misleading "no included network defines".
            at: vec![("main.toml", "exclude = [\"n1\", ", "\"n1\"]")],
        },
    ]
}

#[test]
fn scenario_errors_point_to_the_offending_file_and_line() {
    for case in cases() {
        let files: Vec<(&str, &str)> = case
            .files
            .iter()
            .map(|(name, text)| (*name, text.as_str()))
            .collect();
        let Err(err) = parse_with(&case.main, &files) else {
            panic!("{}: parsed", case.name);
        };
        let text = render(&err);
        assert_eq!(err.kind(), case.kind, "{}:\n{text}", case.name);
        for (file, anchor, token) in &case.at {
            let source = if *file == "main.toml" {
                case.main.as_str()
            } else {
                files.iter().find(|(name, _)| name == file).unwrap().1
            };
            let path = Path::new("dir").join(file);
            let expected = location(&path.display().to_string(), source, anchor, token);
            assert!(
                text.contains(&expected),
                "{}: expected {expected} in:\n{text}",
                case.name
            );
        }
    }
}

#[test]
fn every_sensor_problem_is_labelled() {
    let main = format!(
        "{HEAD}{}",
        sensor(
            "s1",
            "radar",
            "max_range_km = -1.0\nazimuth_deg = [10.0, 10.0]\n"
        )
        .replace("latitude_deg = 1.0", "latitude_deg = 91.0")
    );
    let err = parse_with(&main, &[]).unwrap_err();
    assert_eq!(err.kind(), ScenarioErrorKind::Latitude);
    assert_eq!(
        err.to_string(),
        "sensor `s1`: latitude 91 deg is not within ±90; maximum range -1 km is not \
         positive; azimuth sector (10, 10) deg has zero width"
    );
    let labels: Vec<(String, usize)> = miette::Diagnostic::labels(&err)
        .unwrap()
        .map(|l| (l.label().unwrap_or_default().to_owned(), l.offset()))
        .collect();
    let at = |token: &str| main.find(token).unwrap();
    assert_eq!(
        labels,
        [
            ("out of range".to_owned(), at("91.0")),
            ("not positive".to_owned(), at("-1.0")),
            ("zero width".to_owned(), at("[10.0") + 1),
        ]
    );
}

#[test]
fn core_checks_keep_their_scenario_wording() {
    let help =
        |err: &ScenarioError| miette::Diagnostic::help(err).map_or_default(|h| h.to_string());
    let radar = format!(
        "{HEAD}{}",
        sensor("s1", "radar", "sun_elevation_max_deg = -6.0\n")
    );
    let err = parse_with(&radar, &[]).unwrap_err();
    assert_eq!(
        err.to_string(),
        "sensor `s1`: sun_elevation_max_deg applies only to optical sensors"
    );
    assert_eq!(
        help(&err),
        "remove sun_elevation_max_deg, or set kind = \"optical\""
    );

    let engine = format!(
        "{HEAD}{}\n[engine]\nwindow = \"2d\"\nstep = {{ leo = \"7s\", geo = \"2d\" }}\n",
        sensor("s1", "radar", "")
    );
    let err = parse_with(&engine, &[]).unwrap_err();
    assert_eq!(err.kind(), ScenarioErrorKind::EngineWindow);
    assert_eq!(
        err.to_string(),
        "the engine window 2d is not a whole multiple of the LEO step 7s; \
         the engine GEO step 2d is longer than a day"
    );
}

#[test]
fn diagnostics_name_the_problem_and_suggest_a_fix() {
    let net = format!(
        "schema_version = 1\n{}{}",
        sensor("eglin-fps85", "radar", ""),
        sensor("cavalier", "radar", "")
    );
    let include = format!("{HEAD}\n[network]\ninclude = [\"net.toml\"]\n");
    // (case, scenario, message, help)
    let rows = [
        (
            "misspelt key",
            HEAD.replace("duration =", "durration ="),
            "unknown field `durration`",
            "did you mean `duration`?",
        ),
        (
            "misspelt key in a table",
            format!("{HEAD}\n[population]\nlimt = 3\n"),
            "unknown field `limt`",
            "did you mean `limit`?",
        ),
        (
            "misspelt value",
            HEAD.replace("model = \"sgp4\"", "model = \"spg4\""),
            "unknown value `spg4`",
            "did you mean `sgp4`?",
        ),
        (
            "misspelt exclude",
            format!("{include}exclude = [\"eglin-fsp85\"]\n"),
            "exclude names `eglin-fsp85`, which no included network defines",
            "did you mean `eglin-fps85`?",
        ),
        (
            "unknown exclude",
            format!("{include}exclude = [\"ghost\"]\n"),
            "exclude names `ghost`, which no included network defines",
            "the included sensors are cavalier, eglin-fps85",
        ),
        (
            "misspelt orbit class",
            format!("{HEAD}\n[population]\nclasses = [\"leo\"]\n"),
            "unknown orbit class `leo`",
            "did you mean `LEO`?",
        ),
        (
            "unknown orbit class",
            format!("{HEAD}\n[population]\nclasses = [\"XYZ\"]\n"),
            "unknown orbit class `XYZ`",
            "known classes: GEO, IGO,",
        ),
        (
            "invalid date",
            HEAD.replace("2026-12-01T00:00", "2026-13-30T00:00"),
            "invalid start `2026-13-30T00:00:00 UTC`: not a valid calendar date",
            "write a UTC time",
        ),
        (
            "invalid hour",
            HEAD.replace("2026-12-01T00:00", "2026-12-01T25:00"),
            "invalid start `2026-12-01T25:00:00 UTC`: hour out of range",
            "write a UTC time",
        ),
        (
            "unknown time scale",
            HEAD.replace("00:00:00 UTC", "00:00:00 XYZ"),
            "invalid start `2026-12-01T00:00:00 XYZ`: unknown time scale",
            "write a UTC time",
        ),
    ];
    for (case, main, message, help) in rows {
        let err = parse_with(&main, &[("net.toml", &net)]).unwrap_err();
        assert_eq!(err.to_string(), message, "{case}");
        let text = render(&err);
        assert!(text.contains(help), "{case}: no {help:?} in:\n{text}");
        // The location header names the file; the message does not repeat it.
        assert!(!err.to_string().contains("main.toml"), "{case}");
    }
}

#[test]
fn duplicate_id_across_a_network_and_the_scenario_names_both_files() {
    let path = fixture("duplicate-across-files.toml");
    let err = scenario::load(&path).unwrap_err();
    assert_eq!(err.kind(), ScenarioErrorKind::DuplicateSensor);
    let text = render(&err);

    let main = std::fs::read_to_string(&path).unwrap();
    let network_path = fixture("networks/alpha.toml");
    let network = std::fs::read_to_string(&network_path).unwrap();
    let main_at = location(
        &path.display().to_string(),
        &main,
        "[[sensor]]",
        "\"c-radar\"",
    );
    let network_at = location(
        &network_path.display().to_string(),
        &network,
        "id = \"c-radar\"",
        "\"c-radar\"",
    );
    assert!(text.contains(&main_at), "expected {main_at} in:\n{text}");
    assert!(
        text.contains(&network_at),
        "expected {network_at} in:\n{text}"
    );
}

#[test]
fn missing_scenario_file_is_a_read_error() {
    let err = scenario::load(&fixture("does-not-exist.toml")).unwrap_err();
    assert_eq!(err.kind(), ScenarioErrorKind::Read);
    assert!(render(&err).contains("does-not-exist.toml"));
}

/// The first TOML code block of `doc` (relative to the repository root)
/// that holds a whole scenario.
fn documented_scenario(doc: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(doc);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{doc}: {e}"));
    text.split("```toml\n")
        .skip(1)
        .filter_map(|block| block.split("```").next())
        .find(|block| block.contains("schema_version = 1") && block.contains("[[sensor]]"))
        .unwrap_or_else(|| panic!("no scenario example in {doc}"))
        .to_owned()
}

#[test]
fn documented_scenario_examples_pass_the_check() {
    // As if the example were a file in assets/scenarios/, next to the
    // bundled examples, so its include finds the public network.
    let at = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/scenarios/example.toml");
    let read = |path: &Path| std::fs::read_to_string(path);
    for doc in ["docs/spec.md", "docs/usage/run.md"] {
        let example = documented_scenario(doc);
        let loaded = scenario::parse(&example, &at, &read)
            .unwrap_or_else(|err| panic!("{doc}:\n{}", render(&err)));
        assert!(
            loaded.sensors.iter().any(|s| s.id.0 == "exmouth-radar"),
            "{doc}"
        );
    }
    // The spec's exclude names a sensor of the public network.
    let spec = scenario::parse(&documented_scenario("docs/spec.md"), &at, &read).unwrap();
    assert!(!ids(&spec).contains(&"fylingdales-uewr"));
}
