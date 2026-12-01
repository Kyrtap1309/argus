//! Run directories: `run.json`, `objects.parquet`, `passes.parquet` and
//! `timings.json`.

use std::fs;
use std::path::{Path, PathBuf};

use argus_core::Epoch;
use argus_core::id::NoradId;
use argus_core::orbit_class::OrbitClass;
use argus_core::pass::{Pass, SensorIndex};
use argus_core::run::{ObjectRecord, Rejection, RunData, SensorRecord};
use argus_core::scenario::SensorKind;
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km};
use argus_io::run::{RunFileError, RunInfo, Timings, is_run_file, read_run, write_run};
use argus_io::scenario::{self, Scenario};

fn scenario() -> Scenario {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenario/minimal.toml");
    scenario::load(&path).unwrap_or_else(|e| panic!("minimal scenario: {e}"))
}

fn info() -> RunInfo {
    RunInfo {
        argus_version: "0.1.0".to_owned(),
        scenario: scenario(),
        catalog_file: "sample.json".to_owned(),
        catalog_sha256: "ab".repeat(32),
        data_files: vec![
            ("de440s.bsp".to_owned(), "cd".repeat(32)),
            ("finals2000A.all".to_owned(), "ef".repeat(32)),
        ],
    }
}

fn timings(threads: usize) -> Timings {
    Timings {
        wall_s: 12.5,
        threads,
        cpu: Some("Test CPU".to_owned()),
        os: "linux".to_owned(),
    }
}

fn sensor(id: &str, kind: SensorKind, latitude: f64) -> SensorRecord {
    SensorRecord {
        id: SensorId(id.to_owned()),
        kind,
        latitude: Deg(latitude),
        longitude: Deg(20.0),
        altitude: Km(0.1),
    }
}

fn pass(start: Epoch, offset_s: f64, norad: u64, sensor: u16) -> Pass {
    let start = start + offset_s;
    Pass {
        norad: NoradId(norad),
        sensor: SensorIndex(sensor),
        start,
        end: start + 412.123_456_789,
        max_elevation: Deg(47.25),
        t_max_elevation: start + 200.5,
        min_range: Km(812.375),
        start_truncated: false,
        end_truncated: false,
    }
}

/// Three objects (one rejected) and four passes (one truncated) over two
/// sensors.
fn data() -> RunData {
    let start = scenario().start;
    let mut first = pass(start, 0.0, 25544, 1);
    first.start_truncated = true;
    let mut passes = vec![
        first,
        pass(start, 610.0, 43013, 0),
        pass(start, 610.0, 43013, 1),
        pass(start, 3600.25, 25544, 0),
    ];
    passes.sort_by_key(Pass::sort_key);
    RunData {
        start,
        end: start + 36.0 * 3600.0,
        objects: vec![
            ObjectRecord {
                norad: NoradId(25544),
                name: Some("ISS (ZARYA)".to_owned()),
                class: OrbitClass::Leo,
                rejected: None,
            },
            ObjectRecord {
                norad: NoradId(43013),
                name: None,
                class: OrbitClass::Meo,
                rejected: None,
            },
            ObjectRecord {
                norad: NoradId(99999),
                name: Some("DEBRIS".to_owned()),
                class: OrbitClass::Heo,
                rejected: Some(Rejection::Other(
                    "SGP4 rejected the elements: eccentricity".to_owned(),
                )),
            },
        ],
        sensors: vec![
            sensor("alpha", SensorKind::Radar, 10.0),
            sensor("beta", SensorKind::Optical, -33.5),
        ],
        passes,
    }
}

const FILES: [&str; 4] = [
    "run.json",
    "objects.parquet",
    "passes.parquet",
    "timings.json",
];

#[test]
fn run_files_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    write_run(dir.path(), &info(), &data(), &timings(4)).unwrap();
    for file in FILES {
        assert!(dir.path().join(file).is_file(), "{file} missing");
    }
    let (read_info, read_data) = read_run(dir.path()).unwrap();
    assert_eq!(read_info, info());
    assert_eq!(read_data, data());
}

#[test]
fn run_files_are_byte_identical_when_rewritten() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    write_run(a.path(), &info(), &data(), &timings(1)).unwrap();
    write_run(b.path(), &info(), &data(), &timings(16)).unwrap();
    for file in &FILES[..3] {
        let read = |dir: &Path| fs::read(dir.join(file)).unwrap();
        assert_eq!(read(a.path()), read(b.path()), "{file} differs");
    }
    assert_ne!(
        fs::read(a.path().join("timings.json")).unwrap(),
        fs::read(b.path().join("timings.json")).unwrap()
    );
}

#[test]
fn unknown_sensor_id_is_an_error() {
    // A run with only sensor `alpha`, given the passes of a run that also
    // had `beta`.
    let full = tempfile::tempdir().unwrap();
    write_run(full.path(), &info(), &data(), &timings(1)).unwrap();
    let mut partial = data();
    partial.sensors.truncate(1);
    partial.passes.retain(|p| p.sensor == SensorIndex(0));
    let dir = tempfile::tempdir().unwrap();
    write_run(dir.path(), &info(), &partial, &timings(1)).unwrap();
    fs::copy(
        full.path().join("passes.parquet"),
        dir.path().join("passes.parquet"),
    )
    .unwrap();

    let err = read_run(dir.path()).unwrap_err();
    assert!(
        matches!(&err, RunFileError::UnknownSensor { id, .. } if id == "beta"),
        "{err:?}"
    );
}

#[test]
fn rejection_reasons_keep_their_text() {
    let mut data = data();
    let at = data.start + 3600.25;
    let reasons = [
        Rejection::Reentered { at },
        Rejection::Sgp4("SGP4 rejected the elements: eccentricity".to_owned()),
        Rejection::Integration("step size underflow".to_owned()),
    ];
    for (object, reason) in data.objects.iter_mut().zip(&reasons) {
        object.rejected = Some(reason.clone());
    }
    let dir = tempfile::tempdir().unwrap();
    write_run(dir.path(), &info(), &data, &timings(1)).unwrap();
    let (_, read) = read_run(dir.path()).unwrap();
    let read: Vec<_> = read.objects.into_iter().map(|o| o.rejected).collect();
    // A re-entry reads back as one; the file does not say where other
    // reasons came from.
    assert_eq!(
        read,
        [
            Some(Rejection::Reentered { at }),
            Some(Rejection::Other(reasons[1].to_string())),
            Some(Rejection::Other(reasons[2].to_string())),
        ]
    );
    assert_eq!(
        reasons[0].to_string(),
        "re-entered: below 100 km altitude at 2026-12-01T01:00:00.250000000 UTC"
    );
}

#[test]
fn unknown_sensor_kind_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    write_run(dir.path(), &info(), &data(), &timings(1)).unwrap();
    let path = dir.path().join("run.json");
    let text = fs::read_to_string(&path).unwrap();
    let text = text.replacen("\"kind\": \"optical\"", "\"kind\": \"lidar\"", 1);
    fs::write(&path, text).unwrap();
    let err = read_run(dir.path()).unwrap_err();
    assert!(
        matches!(&err, RunFileError::Invalid { path: p, message }
            if *p == path && message.contains("beta") && message.contains("lidar")),
        "{err:?}"
    );
    assert!(err.to_string().contains("run.json"), "{err}");
}

#[test]
fn tampered_scenario_hash_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    write_run(dir.path(), &info(), &data(), &timings(1)).unwrap();
    let path: PathBuf = dir.path().join("run.json");
    let json = fs::read_to_string(&path).unwrap();
    assert!(json.contains("\"seed\": 7,"));
    fs::write(&path, json.replacen("\"seed\": 7,", "\"seed\": 8,", 1)).unwrap();

    let err = read_run(dir.path()).unwrap_err();
    assert!(
        matches!(&err, RunFileError::ScenarioHash { stored, .. } if *stored == info().scenario.sha256),
        "{err:?}"
    );
}

#[test]
fn pass_with_sensor_index_out_of_range_is_not_written() {
    let mut bad = data();
    bad.sensors.truncate(1);
    let dir = tempfile::tempdir().unwrap();
    let err = write_run(dir.path(), &info(), &bad, &timings(1)).unwrap_err();
    assert!(
        matches!(err, RunFileError::SensorIndex { index: 1, .. }),
        "{err:?}"
    );
}

#[test]
fn failed_write_leaves_no_run_json() {
    // A good run first, then a failed rewrite over it: the old run.json
    // must not survive to describe the new, partial files.
    let dir = tempfile::tempdir().unwrap();
    write_run(dir.path(), &info(), &data(), &timings(1)).unwrap();
    assert!(dir.path().join("run.json").is_file());
    let mut bad = data();
    bad.sensors.truncate(1);
    write_run(dir.path(), &info(), &bad, &timings(1)).unwrap_err();
    assert!(!dir.path().join("run.json").exists(), "stale run.json kept");
    assert!(read_run(dir.path()).is_err());
}

#[test]
fn run_json_is_written_last() {
    // The last file before run.json cannot be written (a directory is in
    // its way), so run.json must not be written either.
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("timings.json")).unwrap();
    write_run(dir.path(), &info(), &data(), &timings(1)).unwrap_err();
    assert!(dir.path().join("objects.parquet").is_file());
    assert!(!dir.path().join("run.json").exists());
}

#[test]
fn temporary_files_of_run_files_are_run_files() {
    assert!(is_run_file("objects.parquet"));
    assert!(is_run_file(".run.json.7.tmp"));
    for name in [
        ".objects.parquet.tmp",
        ".objects.parquet.12a.tmp",
        ".other.json.1.tmp",
        "objects.parquet.1.tmp",
        "notes.txt",
    ] {
        assert!(!is_run_file(name), "{name}");
    }
}

#[test]
fn missing_run_json_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let err = read_run(dir.path()).unwrap_err();
    assert!(matches!(err, RunFileError::Read { .. }), "{err:?}");
}

#[test]
fn seventeen_digit_floats_round_trip() {
    let mut info = info();
    info.scenario.sensors[0].longitude = Deg(-116.833_615_548_096_13);
    info.scenario.sensors[0].latitude = Deg(0.123_456_789_012_345_67);
    info.scenario.sha256 = scenario::canonical_sha256(&info.scenario).unwrap();
    let mut data = data();
    data.sensors[0].longitude = Deg(-116.833_615_548_096_13);
    data.sensors[1].latitude = Deg(-33.123_456_789_012_345);
    let dir = tempfile::tempdir().unwrap();
    write_run(dir.path(), &info, &data, &timings(1)).unwrap();
    let (read_info, read_data) = read_run(dir.path()).unwrap();
    assert_eq!(read_info, info);
    assert_eq!(read_data, data);
}

#[test]
fn duplicate_sensor_id_is_an_error() {
    let mut dup = data();
    dup.sensors[1].id = SensorId("alpha".to_owned());
    let dir = tempfile::tempdir().unwrap();
    // The writer maps indices to ids; the reader cannot map them back.
    let err = write_run(dir.path(), &info(), &dup, &timings(1))
        .and_then(|()| read_run(dir.path()).map(|_| ()))
        .unwrap_err();
    assert!(
        matches!(&err, RunFileError::Invalid { message, .. } if message.contains("alpha")),
        "{err:?}"
    );
}

#[test]
fn unsorted_passes_are_not_written() {
    let mut bad = data();
    bad.passes.swap(0, 1);
    let dir = tempfile::tempdir().unwrap();
    let err = write_run(dir.path(), &info(), &bad, &timings(1)).unwrap_err();
    assert!(matches!(err, RunFileError::Unsorted { .. }), "{err:?}");
}

#[test]
fn unsorted_objects_are_not_written() {
    let mut bad = data();
    bad.objects.swap(0, 2);
    let dir = tempfile::tempdir().unwrap();
    let err = write_run(dir.path(), &info(), &bad, &timings(1)).unwrap_err();
    assert!(matches!(err, RunFileError::Unsorted { .. }), "{err:?}");
}
