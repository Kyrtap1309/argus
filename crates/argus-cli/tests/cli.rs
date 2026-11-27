//! End-to-end tests of the `argus` binary.

use assert_cmd::Command;
use predicates::str::contains;

fn argus() -> Command {
    Command::cargo_bin("argus").expect("argus binary is built")
}

#[test]
fn version_prints_name_and_version() {
    argus()
        .arg("--version")
        .assert()
        .success()
        .stdout("argus 0.1.0\n");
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
        .stderr(contains("unexpected argument"));
}

#[test]
fn no_arguments_prints_help_and_succeeds() {
    argus().assert().code(0).stdout(contains("Usage: argus"));
}
