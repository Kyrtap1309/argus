//! End-to-end tests of the `argus` binary.

#![expect(
    clippy::expect_used,
    reason = "a failed test setup should panic loudly"
)]

use assert_cmd::Command;
use assert_cmd::prelude::*;
use predicates::prelude::*;
use predicates::str::contains;

fn argus() -> Command {
    Command::cargo_bin("argus").expect("argus binary is built")
}

fn stdout_of(args: &[&str]) -> String {
    let out = argus().args(args).output().expect("argus runs");
    String::from_utf8(out.stdout).expect("utf-8 output")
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
fn no_arguments_prints_the_help() {
    argus().assert().success();
    assert_eq!(stdout_of(&[]), stdout_of(&["--help"]));
}

#[cfg(target_os = "linux")]
#[test]
fn write_failure_is_a_one_line_error() {
    let full = std::fs::File::create("/dev/full").expect("/dev/full exists");
    std::process::Command::new(assert_cmd::cargo::cargo_bin("argus"))
        .stdout(full)
        .assert()
        .code(1)
        .stderr(predicates::str::starts_with("error: "))
        .stderr(contains("Os {").not());
}
