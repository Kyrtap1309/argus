//! Tests of the performance gate (`cargo xtask bench-gate`).

use std::path::PathBuf;

use argus_io::data::{Manifest, locate, resolve_dir};
use assert_cmd::Command;

/// Whether the data the gate loads is present.
///
/// Prints `skipping: <reason>` and returns `false` if it is missing, unless
/// `ARGUS_REQUIRE_DATA=1`, in which case it panics.
fn data_present() -> bool {
    match resolve_dir(None).and_then(|dir| locate(&dir, &Manifest::bundled())) {
        Ok(_) => true,
        Err(e) if std::env::var_os("ARGUS_REQUIRE_DATA").is_some_and(|v| v == "1") => {
            panic!("ARGUS_REQUIRE_DATA=1 but data is missing: {e}")
        }
        Err(e) => {
            println!("skipping: {e}");
            false
        }
    }
}

#[test]
fn quick_gate_writes_result() {
    if !data_present() {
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
