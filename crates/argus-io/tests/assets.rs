//! The bundled sensor networks and example scenarios under `assets/`.

use std::fs;
use std::path::{Path, PathBuf};

use argus_core::units::{Deg, Km};
use argus_io::scenario::{self, Scenario, SensorKind, SensorSpec};

fn assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

/// The TOML files of `assets/<dir>`, sorted.
fn toml_files(dir: &str) -> Vec<PathBuf> {
    let dir = assets().join(dir);
    let entries = fs::read_dir(&dir).unwrap_or_else(|err| panic!("{}: {err}", dir.display()));
    let mut files: Vec<PathBuf> = entries
        .map(|entry| entry.unwrap_or_else(|err| panic!("{err}")).path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    files.sort();
    files
}

/// Loads a network file through a scenario that includes only it. Network
/// files have no scenario keys, so `scenario::load` cannot read them alone.
fn load_network(path: &Path) -> Scenario {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_else(|| panic!("{} has no UTF-8 file name", path.display()));
    let source = format!(
        r#"schema_version = 1
name = "network-check"
seed = 1
start = "2026-12-01T00:00:00 UTC"
duration = "1d"

[catalog]
snapshot = "sample"

[truth]
model = "sgp4"

[network]
include = ["{name}"]
"#
    );
    let wrapper = path.with_file_name("network-check.toml");
    scenario::parse(&source, &wrapper, &|include: &Path| {
        fs::read_to_string(include)
    })
    .unwrap_or_else(|err| panic!("{}: {err:?}", path.display()))
}

fn load_scenario(name: &str) -> Scenario {
    let path = assets().join("scenarios").join(name);
    scenario::load(&path).unwrap_or_else(|err| panic!("{}: {err:?}", path.display()))
}

fn ids(scenario: &Scenario) -> Vec<&str> {
    scenario.sensors.iter().map(|s| s.id.0.as_str()).collect()
}

#[test]
fn bundled_networks_and_scenarios_load() {
    let networks = toml_files("networks");
    let scenarios = toml_files("scenarios");
    assert!(networks.len() >= 2, "{networks:?}");
    assert!(scenarios.len() >= 2, "{scenarios:?}");
    for path in &networks {
        assert!(!load_network(path).sensors.is_empty(), "{}", path.display());
    }
    for path in &scenarios {
        let scenario =
            scenario::load(path).unwrap_or_else(|err| panic!("{}: {err:?}", path.display()));
        assert!(!scenario.sensors.is_empty(), "{}", path.display());
    }
}

#[test]
fn every_public_sensor_has_a_source() {
    let public = load_network(&assets().join("networks/public.toml"));
    assert!(
        (10..=15).contains(&public.sensors.len()),
        "{} sensors",
        public.sensors.len()
    );
    for sensor in &public.sensors {
        let source = sensor.source.as_deref().unwrap_or_default();
        assert!(
            source.starts_with("https://") || source.starts_with("http://"),
            "{} has source {source:?}",
            sensor.id.0
        );
        // Coordinates are rounded to 0.01°.
        for value in [sensor.latitude.0, sensor.longitude.0] {
            let hundredths = value * 100.0;
            assert!(
                (hundredths - hundredths.round()).abs() < 1e-9,
                "{} has {value}",
                sensor.id.0
            );
        }
    }
}

/// A copy of `xtask/src/bench_gate.rs` `SITES`, `MIN_ELEVATION_DEG` and
/// `MAX_RANGE_KM`; io cannot depend on xtask. Change both together.
const GATE_SITES: [(f64, f64); 20] = [
    (35.0, -180.0),
    (-35.0, -162.0),
    (35.0, -144.0),
    (-35.0, -126.0),
    (35.0, -108.0),
    (-35.0, -90.0),
    (35.0, -72.0),
    (-35.0, -54.0),
    (35.0, -36.0),
    (-35.0, -18.0),
    (35.0, 0.0),
    (-35.0, 18.0),
    (35.0, 36.0),
    (-35.0, 54.0),
    (35.0, 72.0),
    (-35.0, 90.0),
    (35.0, 108.0),
    (-35.0, 126.0),
    (35.0, 144.0),
    (-35.0, 162.0),
];
const GATE_MIN_ELEVATION_DEG: f64 = 10.0;
const GATE_MAX_RANGE_KM: f64 = 6_000.0;

#[test]
fn test_network_matches_the_gate() {
    let test = load_network(&assets().join("networks/test.toml"));
    let expected: Vec<SensorSpec> = GATE_SITES
        .iter()
        .enumerate()
        .map(|(i, &(lat, lon))| SensorSpec {
            id: argus_core::sensor::SensorId(format!("test-{i:02}")),
            kind: SensorKind::Radar,
            latitude: Deg(lat),
            longitude: Deg(lon),
            altitude: Km(0.0),
            min_elevation: Deg(GATE_MIN_ELEVATION_DEG),
            max_range: Some(Km(GATE_MAX_RANGE_KM)),
            azimuth: None,
            elevation: None,
            sun_elevation_max: None,
            source: test.sensors[i].source.clone(),
        })
        .collect();
    assert_eq!(test.sensors, expected);
}

#[test]
fn plus_australia_is_baseline_plus_one() {
    let baseline = load_scenario("baseline.toml");
    let plus = load_scenario("plus-australia.toml");
    let mut expected = ids(&baseline);
    expected.push("exmouth-radar");
    expected.sort_unstable();
    assert_eq!(ids(&plus), expected);
    for sensor in &baseline.sensors {
        let other = plus.sensors.iter().find(|s| s.id == sensor.id).unwrap();
        assert_eq!(other, sensor);
    }
    let exmouth = plus
        .sensors
        .iter()
        .find(|s| s.id.0 == "exmouth-radar")
        .unwrap();
    assert_eq!(exmouth.kind, SensorKind::Radar);
    assert!(exmouth.source.is_some());
    // Everything but the network is the same.
    assert_eq!(baseline.seed, plus.seed);
    assert_eq!(baseline.start, plus.start);
    assert_eq!(baseline.duration, plus.duration);
    assert_eq!(baseline.catalog, plus.catalog);
    assert_eq!(baseline.population, plus.population);
    assert_eq!(baseline.truth, plus.truth);
    assert_eq!(baseline.engine, plus.engine);
}
