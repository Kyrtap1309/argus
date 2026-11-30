//! End-to-end tests of the `argus` binary.

#![expect(
    clippy::expect_used,
    reason = "a failed test setup should panic loudly"
)]

use assert_cmd::Command;
use assert_cmd::prelude::*;
use predicates::prelude::*;
use predicates::str::contains;
use std::path::{Path, PathBuf};

/// The binary with every environment variable that could make it touch real
/// data or credentials removed.
fn argus() -> Command {
    let mut cmd = Command::cargo_bin("argus").expect("argus binary is built");
    cmd.env_remove("ARGUS_DATA_DIR")
        .env_remove("SPACETRACK_IDENTITY")
        .env_remove("SPACETRACK_PASSWORD");
    cmd
}

fn empty_dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("temp dir")
}

#[test]
fn version_prints_name_and_version() {
    argus()
        .arg("--version")
        .assert()
        .success()
        .stdout(format!("argus {}\n", env!("CARGO_PKG_VERSION")));
}

#[test]
fn help_mentions_purpose() {
    argus()
        .arg("--help")
        .assert()
        .success()
        .stdout(contains("space surveillance network"));
}

#[test]
fn unknown_flag_is_usage_error() {
    argus()
        .arg("--bogus")
        .assert()
        .code(2)
        .stderr(contains("--bogus"));
}

#[test]
fn no_arguments_is_a_usage_error_listing_commands() {
    argus()
        .assert()
        .code(2)
        .stderr(contains("data"))
        .stderr(contains("propagate"));
}

#[test]
fn data_verify_on_empty_dir_lists_missing() {
    let dir = empty_dir();
    argus()
        .arg("--data-dir")
        .arg(dir.path())
        .args(["data", "verify"])
        .assert()
        .code(1)
        .stdout(contains("missing de440s.bsp"))
        .stdout(contains("missing pck11.pca"));
}

#[test]
fn spacetrack_without_credentials_is_explained() {
    let dir = empty_dir();
    argus()
        .arg("--data-dir")
        .arg(dir.path())
        .args(["data", "fetch", "catalog", "--source", "spacetrack"])
        .assert()
        .code(1)
        .stderr(contains("set SPACETRACK_IDENTITY and SPACETRACK_PASSWORD"));
    assert!(
        std::fs::read_dir(dir.path())
            .expect("readable")
            .next()
            .is_none(),
        "nothing is written without credentials"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn io_error_names_the_path_and_prints_the_cause_once() {
    // A data directory below a regular file: reading the fetch log fails
    // before any request is made.
    let dir = empty_dir();
    let file = dir.path().join("file");
    std::fs::write(&file, "").expect("writable temp dir");
    let out = argus()
        .arg("--data-dir")
        .arg(file.join("data"))
        .args(["data", "fetch", "earth-orientation"])
        .output()
        .expect("argus runs");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).expect("utf-8 output");
    assert!(stderr.contains("fetch-log.toml"), "{stderr}");
    assert_eq!(stderr.matches("Not a directory").count(), 1, "{stderr}");
}

#[cfg(target_os = "linux")]
#[test]
fn missing_catalog_prints_the_cause_once() {
    let dir = empty_dir();
    let out = argus()
        .arg("--data-dir")
        .arg(dir.path())
        .args(["propagate", "--norad", "25544", "--catalog"])
        .arg(dir.path().join("none.json"))
        .args([
            "--from",
            "2026-11-28T21:00:00Z",
            "--to",
            "2026-11-28T21:10:00Z",
        ])
        .output()
        .expect("argus runs");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).expect("utf-8 output");
    assert!(stderr.contains("cannot read catalog"), "{stderr}");
    assert_eq!(stderr.matches("No such file").count(), 1, "{stderr}");
}

#[cfg(target_os = "linux")]
#[test]
fn write_failure_is_a_one_line_error() {
    let full = std::fs::File::create("/dev/full").expect("/dev/full exists");
    let dir = empty_dir();
    std::process::Command::new(assert_cmd::cargo::cargo_bin("argus"))
        .env_remove("ARGUS_DATA_DIR")
        .arg("--data-dir")
        .arg(dir.path())
        .args(["data", "verify"])
        .stdout(full)
        .assert()
        .code(1)
        .stderr(contains("cannot write to stdout"))
        .stderr(contains("Os {").not())
        .stderr(contains("panicked").not());
}

/// The bundled sample catalog.
fn sample_catalog() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog/celestrak-sample.json")
}

/// The data directory (`ARGUS_DATA_DIR`, then the platform directory) if it
/// holds the data `propagate` needs. Pass it to the binary with `--data-dir`,
/// since [`argus`] removes `ARGUS_DATA_DIR` from the child.
///
/// Prints `skipping: <reason>` and returns `None` if the data is missing,
/// unless `ARGUS_REQUIRE_DATA=1`, in which case it panics.
fn data_dir() -> Option<PathBuf> {
    argus_io::test_support::data_files().map(|(dir, _)| dir)
}

/// The element epoch of `norad` in the sample catalog, as ISO 8601 UTC, and
/// the same epoch plus `minutes`.
fn sample_window(norad: u64, minutes: i64) -> (String, String) {
    let catalog = argus_io::catalog::load(&sample_catalog()).expect("sample catalog loads");
    let elements = catalog
        .elements
        .iter()
        .find(|e| e.norad_id == norad)
        .expect("object is in the sample");
    let from = elements.datetime;
    let to = from + std::time::Duration::from_secs(u64::try_from(minutes * 60).expect("positive"));
    let iso = |t: &dyn std::fmt::Display| format!("{t}Z").replacen(' ', "T", 1);
    (iso(&from), iso(&to))
}

/// The data rows (all lines after the header) of a `propagate` table.
fn data_rows(stdout: &[u8]) -> Vec<Vec<String>> {
    let text = String::from_utf8(stdout.to_vec()).expect("utf-8 output");
    text.lines()
        .skip(1)
        .map(|l| l.split_whitespace().map(str::to_owned).collect())
        .collect()
}

fn number(cell: &str) -> f64 {
    cell.parse().expect("numeric cell")
}

#[test]
fn propagate_iss_from_sample() {
    let Some(data) = data_dir() else {
        return;
    };
    let (from, to) = sample_window(25_544, 10);
    let out = argus()
        .arg("--data-dir")
        .arg(&data)
        .arg("propagate")
        .args(["--norad", "25544", "--catalog"])
        .arg(sample_catalog())
        .args(["--from", &from, "--to", &to, "--step", "300"])
        .output()
        .expect("argus runs");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("catalog "), "{stderr}");
    let header = String::from_utf8_lossy(&out.stdout);
    let header = header.lines().next().expect("a header");
    assert_eq!(
        header.split_whitespace().collect::<Vec<_>>(),
        ["time_utc", "x_km", "y_km", "z_km"]
    );
    let rows = data_rows(&out.stdout);
    assert_eq!(rows.len(), 3, "{rows:?}");
    for row in &rows {
        assert_eq!(row.len(), 4, "{row:?}");
        let r = row[1..]
            .iter()
            .map(|c| number(c).powi(2))
            .sum::<f64>()
            .sqrt();
        assert!((6600.0..6900.0).contains(&r), "|r| = {r} km in {row:?}");
    }
    assert!(rows[0][0].starts_with(&from[..19]), "{rows:?} vs {from}");
}

#[test]
fn propagate_with_site_adds_look_columns() {
    let Some(data) = data_dir() else {
        return;
    };
    let (from, to) = sample_window(25_544, 10);
    let out = argus()
        .arg("--data-dir")
        .arg(&data)
        .arg("propagate")
        .args(["--norad", "25544", "--catalog"])
        .arg(sample_catalog())
        .args(["--from", &from, "--to", &to, "--step", "300"])
        .args(["--site", "52.23,21.01,0.1"])
        .output()
        .expect("argus runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        text.lines()
            .next()
            .expect("a header")
            .split_whitespace()
            .collect::<Vec<_>>(),
        [
            "time_utc", "x_km", "y_km", "z_km", "az_deg", "el_deg", "range_km"
        ]
    );
    let rows = data_rows(&out.stdout);
    assert_eq!(rows.len(), 3, "{rows:?}");
    for row in &rows {
        assert_eq!(row.len(), 7, "{row:?}");
        let (az, el, range) = (number(&row[4]), number(&row[5]), number(&row[6]));
        assert!((0.0..360.0).contains(&az), "{row:?}");
        assert!((-90.0..=90.0).contains(&el), "{row:?}");
        // The ISS is at most about an Earth diameter plus its altitude away.
        assert!((300.0..14_000.0).contains(&range), "{row:?}");
    }
}

#[test]
fn propagate_truth_model_stays_near_sgp4() {
    let Some(data) = data_dir() else {
        return;
    };
    let (from, to) = sample_window(25_544, 10);
    let run = |model: &str| {
        let out = argus()
            .arg("--data-dir")
            .arg(&data)
            .arg("propagate")
            .args(["--norad", "25544", "--catalog"])
            .arg(sample_catalog())
            .args(["--from", &from, "--to", &to, "--step", "300"])
            .args(["--model", model])
            .output()
            .expect("argus runs");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        data_rows(&out.stdout)
    };
    let (sgp4, truth) = (run("sgp4"), run("truth"));
    assert_eq!(truth.len(), 3, "{truth:?}");
    for (a, b) in sgp4.iter().zip(&truth) {
        assert_eq!(a[0], b[0]);
        let d = (1..4)
            .map(|i| (number(&a[i]) - number(&b[i])).powi(2))
            .sum::<f64>()
            .sqrt();
        // Same start state; 10 minutes of different force models.
        assert!(d < 5.0, "SGP4 and truth differ by {d} km at {}", a[0]);
    }
    assert!(
        truth[0][1..] == sgp4[0][1..],
        "both start from the SGP4 state"
    );
}

#[test]
fn propagate_names_missing_data_and_fix() {
    let dir = empty_dir();
    let (from, to) = sample_window(25_544, 10);
    argus()
        .arg("--data-dir")
        .arg(dir.path())
        .arg("propagate")
        .args(["--norad", "25544", "--catalog"])
        .arg(sample_catalog())
        .args(["--from", &from, "--to", &to])
        .assert()
        .code(1)
        .stderr(contains("de440s.bsp"))
        .stderr(contains("argus data fetch pinned"));
}

#[test]
fn propagate_reports_rejected_object() {
    let dir = empty_dir();
    let catalog = dir.path().join("bad.json");
    std::fs::write(
        &catalog,
        r#"[{"OBJECT_NAME": "BAD", "OBJECT_ID": "2000-001A", "EPOCH": "2026-11-28T21:05:16.896192",
            "MEAN_MOTION": 15.49647047, "ECCENTRICITY": 0.99999, "INCLINATION": 51.6313,
            "RA_OF_ASC_NODE": 205.0615, "ARG_OF_PERICENTER": 75.453, "MEAN_ANOMALY": 284.7282,
            "EPHEMERIS_TYPE": 0, "CLASSIFICATION_TYPE": "U", "NORAD_CAT_ID": 99999,
            "ELEMENT_SET_NO": 999, "REV_AT_EPOCH": 59728, "BSTAR": 9.3977e-05,
            "MEAN_MOTION_DOT": 4.847e-05, "MEAN_MOTION_DDOT": 0}]"#,
    )
    .expect("writable temp dir");
    let out = argus()
        .arg("-q")
        .arg("--data-dir")
        .arg(dir.path())
        .arg("propagate")
        .args(["--norad", "99999", "--catalog"])
        .arg(&catalog)
        .args([
            "--from",
            "2026-11-28T21:05:16Z",
            "--to",
            "2026-11-28T21:15:16Z",
        ])
        .output()
        .expect("argus runs");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).expect("utf-8 output");
    assert!(stderr.contains("SGP4 failed for NORAD 99999: "), "{stderr}");
    assert_eq!(stderr.trim().lines().count(), 1, "{stderr}");
    assert!(out.stdout.is_empty(), "no table for a rejected object");
}

#[test]
fn unknown_norad_is_explained() {
    let dir = empty_dir();
    let catalog = sample_catalog();
    argus()
        .arg("--data-dir")
        .arg(dir.path())
        .arg("propagate")
        .args(["--norad", "1", "--catalog"])
        .arg(&catalog)
        .args([
            "--from",
            "2026-11-28T21:05:16Z",
            "--to",
            "2026-11-28T21:15:16Z",
        ])
        .assert()
        .code(1)
        .stderr(contains(format!("NORAD 1 is not in {}", catalog.display())));
}

#[test]
fn propagate_rejects_a_reversed_window() {
    argus()
        .arg("propagate")
        .args(["--norad", "25544", "--catalog"])
        .arg(sample_catalog())
        .args([
            "--from",
            "2026-11-28T22:00:00Z",
            "--to",
            "2026-11-28T21:00:00Z",
        ])
        .assert()
        .code(2)
        .stderr(contains("--to"));
}

#[test]
fn propagate_rejects_a_non_positive_step() {
    argus()
        .arg("propagate")
        .args(["--norad", "25544", "--catalog"])
        .arg(sample_catalog())
        .args([
            "--from",
            "2026-11-28T21:00:00Z",
            "--to",
            "2026-11-28T22:00:00Z",
        ])
        .args(["--step", "0"])
        .assert()
        .code(2)
        .stderr(contains("--step"));
}

#[test]
fn propagate_site_parse_error_names_the_format() {
    argus()
        .arg("propagate")
        .args(["--norad", "25544", "--from", "2026-11-28T21:00:00Z"])
        .args(["--to", "2026-11-28T22:00:00Z", "--site", "52.23,21.01"])
        .assert()
        .code(2)
        .stderr(contains("lat,lon,alt_km"));
}

#[test]
fn propagate_without_any_catalog_uses_the_bundled_sample() {
    let dir = empty_dir();
    argus()
        .current_dir(dir.path())
        .arg("--data-dir")
        .arg(dir.path())
        .arg("propagate")
        .args(["--norad", "25544", "--from", "2026-11-28T21:00:00Z"])
        .args(["--to", "2026-11-28T22:00:00Z"])
        .assert()
        // The sample is found; the kernels are not.
        .code(1)
        .stderr(contains("bundled 100-object sample"))
        .stderr(contains("argus data fetch catalog"))
        .stderr(contains("argus data fetch pinned"));
}

#[test]
fn propagate_far_from_the_epoch_warns() {
    let dir = empty_dir();
    let run = |extra: &[&str]| {
        let out = argus()
            .arg("--data-dir")
            .arg(dir.path())
            .args(["propagate", "--norad", "25544", "--catalog"])
            .arg(sample_catalog())
            .args([
                "--from",
                "2026-03-01T00:00:00Z",
                "--to",
                "2026-03-01T01:00:00Z",
            ])
            .args(extra)
            .output()
            .expect("argus runs");
        String::from_utf8(out.stderr).expect("utf-8 output")
    };
    let warning = "from the element epoch";
    assert!(run(&[]).contains(warning));
    assert!(!run(&["--allow-stale"]).contains(warning));
}

#[test]
fn propagate_into_the_earth_is_an_error() {
    let Some(data) = data_dir() else {
        return;
    };
    // Decades before the ISS elements' epoch, SGP4 puts it inside the Earth.
    argus()
        .arg("--data-dir")
        .arg(&data)
        .args(["propagate", "--norad", "25544", "--catalog"])
        .arg(sample_catalog())
        .args([
            "--from",
            "1990-01-01T00:00:00Z",
            "--to",
            "1990-01-01T00:00:00Z",
        ])
        .arg("--allow-stale")
        .assert()
        .code(1)
        .stderr(contains("re-entered"));
}

/// A data directory whose fetch log says Earth orientation was requested a
/// minute ago, so `fetch earth-orientation` makes no request.
fn earth_orientation_just_fetched(with_snapshot: bool) -> tempfile::TempDir {
    use argus_io::data::{EARTH_ORIENTATION_URL, FetchLog, SnapshotKind, save_snapshot};
    let dir = empty_dir();
    let now = argus_core::Epoch::now().expect("system clock");
    let mut log = FetchLog::default();
    log.record(
        EARTH_ORIENTATION_URL,
        now - argus_core::Duration::from_seconds(60.0),
    );
    log.save(dir.path()).expect("writable temp dir");
    if with_snapshot {
        save_snapshot(dir.path(), SnapshotKind::EarthOrientation, b"DAF/PCK ", now)
            .expect("writable temp dir");
    }
    dir
}

#[test]
fn too_soon_with_a_snapshot_is_up_to_date() {
    let dir = earth_orientation_just_fetched(true);
    argus()
        .arg("--data-dir")
        .arg(dir.path())
        .args(["data", "fetch", "earth-orientation"])
        .assert()
        .success()
        .stdout(contains("up to date ").and(contains("earth-orientation-")));
}

#[test]
fn too_soon_without_a_snapshot_says_when_to_retry() {
    let dir = earth_orientation_just_fetched(false);
    argus()
        .arg("--data-dir")
        .arg(dir.path())
        .args(["data", "fetch", "earth-orientation"])
        .assert()
        .code(1)
        .stderr(contains("was last requested at").and(contains("run the same command after")));
}

#[test]
fn propagate_writes_csv_and_json_with_velocity() {
    let Some(data) = data_dir() else {
        return;
    };
    let (from, to) = sample_window(25_544, 10);
    let run = |format: &str| {
        let out = argus()
            .arg("--data-dir")
            .arg(&data)
            .args(["-q", "propagate", "--norad", "25544", "--catalog"])
            .arg(sample_catalog())
            .args(["--from", &from, "--to", &to, "--step", "300"])
            .args(["--site", "52.23,21.01,0.1", "--format", format])
            .output()
            .expect("argus runs");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).expect("utf-8 output")
    };

    let csv = run("csv");
    let mut lines = csv.lines();
    assert_eq!(
        lines.next(),
        Some("time_utc,x_km,y_km,z_km,vx_km_s,vy_km_s,vz_km_s,az_deg,el_deg,range_km")
    );
    let first: Vec<&str> = lines.next().expect("a row").split(',').collect();
    assert_eq!(first.len(), 10, "{first:?}");
    let speed = first[4..7]
        .iter()
        .map(|c| number(c).powi(2))
        .sum::<f64>()
        .sqrt();
    assert!((7.0..8.0).contains(&speed), "|v| = {speed} km/s");

    let json = run("json");
    assert_eq!(json.lines().count(), 3, "{json}");
    let row = json.lines().next().expect("a row");
    assert!(
        row.starts_with(&format!("{{\"time_utc\":\"{}", &from[..19])),
        "{row}"
    );
    assert!(row.contains("\"vx_km_s\":") && row.ends_with('}'), "{row}");
}
