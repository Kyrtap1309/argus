//! OMM catalog loading.

use approx::assert_abs_diff_eq;
use std::fs;
use std::path::{Path, PathBuf};

use argus_io::catalog::{CatalogError, load};
use argus_io::data::sha256_file;

fn sample_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog/celestrak-sample.json")
}

/// One OMM object in CelesTrak style with the given NORAD id, epoch and mean anomaly.
fn omm(norad: &str, epoch: &str, mean_anomaly: &str) -> String {
    format!(
        r#"{{"OBJECT_NAME":"ISS (ZARYA)","OBJECT_ID":"1998-067A","EPOCH":"{epoch}",
"MEAN_MOTION":15.5,"ECCENTRICITY":0.0006,"INCLINATION":51.6,"RA_OF_ASC_NODE":100.0,
"ARG_OF_PERICENTER":90.0,"MEAN_ANOMALY":{mean_anomaly},"EPHEMERIS_TYPE":0,
"CLASSIFICATION_TYPE":"U","NORAD_CAT_ID":{norad},"ELEMENT_SET_NO":999,"REV_AT_EPOCH":1000,
"BSTAR":0.0001,"MEAN_MOTION_DOT":0.00001,"MEAN_MOTION_DDOT":0}}"#
    )
}

fn write_temp(json: &str) -> std::io::Result<(tempfile::TempDir, PathBuf)> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("catalog.json");
    fs::write(&path, json)?;
    Ok((dir, path))
}

#[test]
fn sample_catalog_loads_100_unique_objects() {
    let path = sample_path();
    let catalog = load(&path).unwrap();
    assert_eq!(catalog.elements.len(), 100);
    let ids: Vec<u64> = catalog.elements.iter().map(|e| e.norad_id).collect();
    assert!(
        ids.windows(2).all(|w| w[0] < w[1]),
        "not sorted and unique: {ids:?}"
    );
    assert!(ids.contains(&25544), "the ISS is missing from the sample");
    assert_eq!(catalog.sha256, sha256_file(&path).unwrap());
    assert_eq!(catalog.path, path);
}

#[test]
fn duplicates_keep_latest_epoch() {
    let json = format!(
        "[{},{},{},{}]",
        omm("25544", "2026-11-28T12:00:00.000000", "10.0"),
        omm("25544", "2026-11-29T12:00:00.000000", "20.0"),
        omm("5", "2026-11-01T00:00:00.000000", "1.0"),
        omm("25544", "2026-11-27T12:00:00.000000", "5.0"),
    );
    let (_dir, path) = write_temp(&json).unwrap();
    let catalog = load(&path).unwrap();
    let ids: Vec<u64> = catalog.elements.iter().map(|e| e.norad_id).collect();
    assert_eq!(ids, [5, 25544]);
    let iss = &catalog.elements[1];
    assert_eq!(iss.datetime.to_string(), "2026-11-29 12:00:00");
    assert_abs_diff_eq!(iss.mean_anomaly, 20.0);
}

#[test]
fn parse_error_has_line_and_column() {
    let full = format!(
        "[\n{}\n]",
        omm("25544", "2026-11-29T12:00:00.000000", "20.0")
    );
    let truncated = &full[..full.len() / 2];
    let (_dir, path) = write_temp(truncated).unwrap();
    let expected = serde_json::from_str::<Vec<sgp4::Elements>>(truncated).unwrap_err();
    assert!(
        expected.line() > 1,
        "the truncation should be past the first line"
    );
    match load(&path) {
        Err(CatalogError::Parse {
            path: p,
            line,
            column,
            message,
        }) => {
            assert_eq!(p, path);
            assert_eq!((line, column), (expected.line(), expected.column()));
            assert!(message.contains("EOF"), "{message}");
            assert!(!message.contains(" at line "), "{message}");
        }
        other => panic!("expected a parse error, got {other:?}"),
    }
}

#[test]
fn string_numbers_are_accepted() {
    let json = r#"[{"OBJECT_NAME":"ISS (ZARYA)","OBJECT_ID":"1998-067A",
"EPOCH":"2026-11-29T12:00:00.000000","MEAN_MOTION":"15.50000000",
"ECCENTRICITY":"0.00060000","INCLINATION":"51.6000","RA_OF_ASC_NODE":"100.0000",
"ARG_OF_PERICENTER":"90.0000","MEAN_ANOMALY":"20.0000","EPHEMERIS_TYPE":"0",
"CLASSIFICATION_TYPE":"U","NORAD_CAT_ID":"25544","ELEMENT_SET_NO":"999",
"REV_AT_EPOCH":"1000","BSTAR":"0.00010000","MEAN_MOTION_DOT":"0.00001000",
"MEAN_MOTION_DDOT":"0.0000000000000"}]"#;
    let (_dir, path) = write_temp(json).unwrap();
    let catalog = load(&path).unwrap();
    assert_eq!(catalog.elements.len(), 1);
    let iss = &catalog.elements[0];
    assert_eq!(iss.norad_id, 25544);
    assert_abs_diff_eq!(iss.mean_motion, 15.5, epsilon = 1e-12);
    assert_abs_diff_eq!(iss.inclination, 51.6, epsilon = 1e-12);
}

#[test]
fn missing_file_is_an_io_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("absent.json");
    match load(&path) {
        Err(CatalogError::Io { path: p, .. }) => assert_eq!(p, path),
        other => panic!("expected an I/O error, got {other:?}"),
    }
}

#[test]
fn bundled_sample_equals_the_file() {
    let bundled = argus_io::catalog::bundled_sample().unwrap();
    let file = load(&sample_path()).unwrap();
    assert_eq!(bundled.sha256, file.sha256);
    assert_eq!(bundled.elements.len(), file.elements.len());
    assert_eq!(
        bundled.path,
        Path::new("assets/catalog/celestrak-sample.json")
    );
}
