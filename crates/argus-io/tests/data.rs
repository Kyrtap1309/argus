//! Data directory, pinned manifest, snapshots and verification.

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use argus_core::Epoch;
use argus_io::data::{
    DataError, FileStatus, Manifest, SnapshotKind, latest_snapshot, locate, resolve_dir_with,
    save_snapshot, sha256_file, verify,
};

fn epoch(y: i32, mo: u8, d: u8, h: u8, mi: u8) -> Epoch {
    Epoch::from_gregorian_utc_hms(y, mo, d, h, mi, 0)
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

#[test]
fn bundled_manifest_lists_pinned_files() {
    let manifest = Manifest::bundled();
    let names: Vec<&str> = manifest.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        ["de440s.bsp", "pck11.pca", "earth_000101_270224_261128.bpc"]
    );
    for file in &manifest.files {
        assert!(is_hex64(&file.sha256), "{}: {}", file.name, file.sha256);
        assert!(file.url.starts_with("https://"), "{}", file.url);
        assert!(file.size > 0);
    }
}

#[test]
fn manifest_parse_rejects_malformed_toml() {
    assert!(matches!(
        Manifest::parse("files = 3"),
        Err(DataError::Manifest(_))
    ));
}

#[test]
fn cli_dir_wins_over_env() {
    let dir = resolve_dir_with(
        Some(Path::new("/from/cli")),
        Some(OsString::from("/from/env")),
    )
    .unwrap();
    assert_eq!(dir, Path::new("/from/cli"));
}

#[test]
fn env_wins_over_platform() {
    let dir = resolve_dir_with(None, Some(OsString::from("/from/env"))).unwrap();
    assert_eq!(dir, Path::new("/from/env"));

    let platform = resolve_dir_with(None, None).unwrap();
    assert_ne!(platform, Path::new("/from/env"));
    assert!(platform.is_absolute(), "{}", platform.display());
}

#[test]
fn locate_names_the_missing_file() {
    let manifest = Manifest::bundled();
    let tmp = tempfile::tempdir().unwrap();

    match locate(tmp.path(), &manifest) {
        Err(DataError::MissingPinned { name, .. }) => assert_eq!(name, "de440s.bsp"),
        other => panic!("expected a missing file, got {other:?}"),
    }

    fs::write(tmp.path().join("de440s.bsp"), b"spk").unwrap();
    fs::write(tmp.path().join("pck11.pca"), b"pca").unwrap();
    match locate(tmp.path(), &manifest) {
        Err(DataError::MissingSnapshot { kind, .. }) => {
            assert_eq!(kind, SnapshotKind::EarthOrientation);
        }
        other => panic!("expected a missing file, got {other:?}"),
    }

    let snap = save_snapshot(
        tmp.path(),
        SnapshotKind::EarthOrientation,
        b"bpc",
        epoch(2026, 11, 29, 10, 5),
    )
    .unwrap();
    let files = locate(tmp.path(), &manifest).unwrap();
    assert_eq!(files.de440s, tmp.path().join("de440s.bsp"));
    assert_eq!(files.pck, tmp.path().join("pck11.pca"));
    assert_eq!(files.earth_orientation, snap.path);
}

#[test]
fn snapshot_name_and_sidecar() {
    let tmp = tempfile::tempdir().unwrap();
    let bytes = b"[{\"NORAD_CAT_ID\": 25544}]";
    let snap = save_snapshot(
        tmp.path(),
        SnapshotKind::CatalogCelestrak,
        bytes,
        epoch(2026, 11, 29, 10, 5),
    )
    .unwrap();

    let expected = tmp
        .path()
        .join("snapshots")
        .join("catalog-celestrak-20261129T1005Z.json");
    assert_eq!(snap.path, expected);
    assert_eq!(snap.stamp, "20261129T1005Z");
    assert_eq!(snap.kind, SnapshotKind::CatalogCelestrak);
    assert_eq!(fs::read(&snap.path).unwrap(), bytes);

    let hash = sha256_file(&snap.path).unwrap();
    assert!(is_hex64(&hash));
    assert_eq!(snap.sha256, hash);

    let sidecar = fs::read_to_string(
        tmp.path()
            .join("snapshots")
            .join("catalog-celestrak-20261129T1005Z.json.sha256"),
    )
    .unwrap();
    assert_eq!(sidecar.split_whitespace().next(), Some(hash.as_str()));
}

#[test]
fn sha256_file_matches_known_vector() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("abc");
    fs::write(&path, b"abc").unwrap();
    assert_eq!(
        sha256_file(&path).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    // Larger than the 8 KiB read buffer; reference from `sha256sum`.
    let big = tmp.path().join("big");
    let bytes: Vec<u8> = (0..20_000_u32).map(|i| (i % 251) as u8).collect();
    fs::write(&big, bytes).unwrap();
    assert_eq!(
        sha256_file(&big).unwrap(),
        "93a6015a3874a774dd59fdd5db19414b301525381eb5ddcc265cdcc68bb9d350"
    );
}

#[test]
fn latest_snapshot_picks_newest_stamp() {
    let tmp = tempfile::tempdir().unwrap();
    let kind = SnapshotKind::CatalogSpaceTrack;
    assert!(latest_snapshot(tmp.path(), kind).unwrap().is_none());

    // Saved out of order, across a month and a year boundary.
    for at in [
        epoch(2026, 11, 29, 10, 5),
        epoch(2027, 1, 2, 0, 0),
        epoch(2026, 12, 31, 23, 59),
    ] {
        save_snapshot(tmp.path(), kind, b"[]", at).unwrap();
    }
    // Another kind with a later stamp must not be picked.
    save_snapshot(
        tmp.path(),
        SnapshotKind::CatalogCelestrak,
        b"[]",
        epoch(2030, 1, 1, 0, 0),
    )
    .unwrap();

    let latest = latest_snapshot(tmp.path(), kind).unwrap().unwrap();
    assert_eq!(latest.stamp, "20270102T0000Z");
    assert_eq!(latest.kind, kind);
    assert_eq!(
        latest.path,
        tmp.path()
            .join("snapshots")
            .join("catalog-spacetrack-20270102T0000Z.json")
    );
}

#[test]
fn verify_reports_missing_and_corrupt() {
    let manifest = Manifest::bundled();
    let tmp = tempfile::tempdir().unwrap();

    let statuses = verify(tmp.path(), &manifest);
    assert_eq!(
        statuses,
        [
            FileStatus::Missing {
                name: "de440s.bsp".to_owned()
            },
            FileStatus::Missing {
                name: "pck11.pca".to_owned()
            },
            FileStatus::Missing {
                name: "earth_000101_270224_261128.bpc".to_owned()
            },
            FileStatus::NoSnapshot {
                kind: SnapshotKind::EarthOrientation
            },
        ]
    );

    save_snapshot(
        tmp.path(),
        SnapshotKind::EarthOrientation,
        b"bpc",
        epoch(2026, 11, 29, 10, 5),
    )
    .unwrap();
    let bad = save_snapshot(
        tmp.path(),
        SnapshotKind::CatalogCelestrak,
        b"original",
        epoch(2026, 11, 29, 10, 5),
    )
    .unwrap();
    fs::write(&bad.path, b"tampered").unwrap();
    let actual = sha256_file(&bad.path).unwrap();

    let statuses = verify(tmp.path(), &manifest);
    assert!(
        !statuses
            .iter()
            .any(|s| matches!(s, FileStatus::NoSnapshot { .. }))
    );
    assert!(statuses.contains(&FileStatus::Ok {
        name: "snapshots/earth-orientation-20261129T1005Z.bpc".to_owned()
    }));
    assert!(statuses.contains(&FileStatus::Corrupt {
        name: "snapshots/catalog-celestrak-20261129T1005Z.json".to_owned(),
        expected: bad.sha256.clone(),
        actual,
    }));

    // A pinned file with the wrong bytes is corrupt, not missing.
    fs::write(tmp.path().join("pck11.pca"), b"not the pinned kernel").unwrap();
    let statuses = verify(tmp.path(), &manifest);
    assert!(statuses.iter().any(|s| matches!(
        s,
        FileStatus::Corrupt { name, .. } if name == "pck11.pca"
    )));
}
