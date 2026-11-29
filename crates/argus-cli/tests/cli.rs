//! End-to-end tests of the `argus` binary.

#![expect(
    clippy::expect_used,
    reason = "a failed test setup should panic loudly"
)]

use assert_cmd::Command;
use assert_cmd::prelude::*;
use predicates::prelude::*;
use predicates::str::contains;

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
    // `propagate` joins this list when that subcommand exists (M1a Task 10).
    argus().assert().code(2).stderr(contains("data"));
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
