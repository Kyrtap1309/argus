//! Tests of the performance gate (`cargo xtask bench-gate`).

use std::path::PathBuf;

use assert_cmd::Command;

#[test]
fn quick_gate_writes_result() {
    // Prints `skipping: <reason>` if the data is missing, or panics if
    // `ARGUS_REQUIRE_DATA=1`.
    if argus_io::test_support::data_files().is_none() {
        return;
    }
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("bench-gate-quick.json");
    let _ = std::fs::remove_file(&out);
    Command::cargo_bin("xtask")
        .expect("xtask binary")
        .args(["bench-gate", "--quick", "--threads", "2", "--out"])
        .arg(&out)
        .assert()
        .success();
    let text = std::fs::read_to_string(&out).expect("result.json written");
    let result: serde_json::Value = serde_json::from_str(&text).expect("result.json is JSON");
    assert_eq!(result["objects"], 1000, "{result}");
    let runs = result["runs"].as_array().expect("runs array");
    assert_eq!(runs.len(), 1, "{result}");
    assert_eq!(runs[0]["threads"], 2, "{result}");
    assert!(
        runs[0]["samples"].as_u64().expect("samples") > 0,
        "{result}"
    );
}
