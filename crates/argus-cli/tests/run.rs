//! End-to-end tests of `argus scenario check`, `argus run` and
//! `argus report`.

#![expect(
    clippy::expect_used,
    reason = "a failed test setup should panic loudly"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use assert_cmd::Command;
use predicates::prelude::*;
use predicates::str::contains;

/// The binary with every environment variable that could make it touch real
/// data or credentials removed.
fn argus() -> Command {
    let mut cmd = Command::cargo_bin("argus").expect("argus binary is built");
    cmd.env_remove("ARGUS_DATA_DIR")
        .env_remove("SPACETRACK_IDENTITY")
        .env_remove("SPACETRACK_PASSWORD")
        .env("NO_COLOR", "1");
    cmd
}

fn temp() -> tempfile::TempDir {
    tempfile::tempdir().expect("temp dir")
}

/// The repository's `assets` directory.
fn assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

/// The data directory if it holds the data a run needs, else `None` after
/// printing why (or a panic with `ARGUS_REQUIRE_DATA=1`).
fn data_dir() -> Option<PathBuf> {
    argus_io::test_support::data_files().map(|(dir, _)| dir)
}

/// A copy of the example scenario `name` in `dir`, with its network include
/// made absolute and its duration set to `duration`.
fn scenario_copy(dir: &Path, name: &str, duration: &str) -> PathBuf {
    let source = fs::read_to_string(assets().join("scenarios").join(format!("{name}.toml")))
        .expect("example scenario");
    let network = assets().join("networks/public.toml");
    let network = network.to_str().expect("utf-8 path").replace('\\', "/");
    let text = source
        .replace("\"../networks/public.toml\"", &format!("\"{network}\""))
        .replace("duration = \"1d\"", &format!("duration = \"{duration}\""));
    assert!(text.contains(&format!("duration = \"{duration}\"")));
    let path = dir.join(format!("{name}.toml"));
    fs::write(&path, text).expect("writable temp dir");
    path
}

/// A minimal scenario with one radar and the given `[catalog]` table body.
fn tiny_scenario(dir: &Path, catalog: &str) -> PathBuf {
    let path = dir.join("tiny.toml");
    fs::write(
        &path,
        format!(
            "schema_version = 1\nname = \"tiny\"\nseed = 1\n\
             start = \"2026-11-30T00:00:00 UTC\"\nduration = \"10m\"\n\
             [truth]\nmodel = \"sgp4\"\n[catalog]\n{catalog}\n\
             [[sensor]]\nid = \"r\"\nkind = \"radar\"\nlatitude_deg = 0.0\n\
             longitude_deg = 0.0\naltitude_km = 0.0\nmin_elevation_deg = 10.0\n"
        ),
    )
    .expect("writable temp dir");
    path
}

/// Runs `argus run` and panics with its stderr on failure.
fn run_ok(data: &Path, scenario: &Path, out: &Path, extra: &[&str]) -> String {
    let output = argus()
        .arg("--data-dir")
        .arg(data)
        .arg("run")
        .arg(scenario)
        .arg("--out")
        .arg(out)
        .args(extra)
        .output()
        .expect("argus runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf-8 output")
}

/// The baseline scenario over 6 h, run once with `--threads 4` and shared by
/// the tests that need it. `None` without data.
fn baseline_run() -> Option<&'static Path> {
    // A fresh directory per test process, kept for the whole process (a
    // static is never dropped), so concurrent test processes never share it.
    static RUN: OnceLock<Option<(tempfile::TempDir, PathBuf)>> = OnceLock::new();
    RUN.get_or_init(|| {
        let data = data_dir()?;
        let root = tempfile::Builder::new()
            .prefix("argus-cli-run-tests-")
            .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
            .expect("target temp dir");
        let scenario = scenario_copy(root.path(), "baseline", "6h");
        let out = root.path().join("baseline-4");
        run_ok(&data, &scenario, &out, &["--threads", "4"]);
        Some((root, out))
    })
    .as_ref()
    .map(|(_, out)| out.as_path())
}

/// The files of a run directory by name, with their bytes.
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = fs::read_dir(dir)
        .expect("readable run dir")
        .map(|e| {
            let e = e.expect("dir entry");
            (
                e.file_name().to_string_lossy().into_owned(),
                fs::read(e.path()).expect("readable file"),
            )
        })
        .collect();
    out.sort();
    out
}

#[test]
fn scenario_check_accepts_bundled_examples() {
    for (name, sensors) in [("baseline", 12), ("plus-australia", 13)] {
        let path = assets().join("scenarios").join(format!("{name}.toml"));
        let expected = format!(
            "ok: {name}, {sensors} sensors, 2026-11-30T00:00:00Z to 2026-12-01T00:00:00Z\n"
        );
        // No data directory is needed.
        argus()
            .arg("--data-dir")
            .arg(temp().path().join("absent"))
            .args(["scenario", "check"])
            .arg(&path)
            .assert()
            .success()
            .stdout(expected);
    }
}

#[test]
fn scenario_check_says_one_sensor() {
    let dir = temp();
    let path = tiny_scenario(dir.path(), "snapshot = \"sample\"");
    argus()
        .args(["scenario", "check"])
        .arg(&path)
        .assert()
        .success()
        .stdout(contains("ok: tiny, 1 sensor, "));
}

#[test]
fn scenario_check_reports_located_error() {
    let dir = temp();
    let path = dir.path().join("broken-scenario.toml");
    fs::write(&path, "schema_version = 2\n").expect("writable temp dir");
    argus()
        .args(["scenario", "check"])
        .arg(&path)
        .assert()
        .code(1)
        .stderr(contains("broken-scenario.toml"))
        .stderr(contains("schema_version"));
}

#[test]
fn run_refuses_to_overwrite() {
    let dir = temp();
    let scenario = tiny_scenario(dir.path(), "snapshot = \"sample\"");
    let out = dir.path().join("existing");
    fs::create_dir(&out).expect("writable temp dir");
    fs::write(out.join("run.json"), "{}").expect("writable temp dir");
    fs::write(out.join("marker"), "keep").expect("writable temp dir");
    argus()
        .arg("--data-dir")
        .arg(dir.path().join("absent"))
        .arg("run")
        .arg(&scenario)
        .arg("--out")
        .arg(&out)
        .assert()
        .code(1)
        .stderr(contains(format!(
            "{} already exists; pass --force to replace it",
            out.display()
        )));
    assert_eq!(fs::read(out.join("marker")).expect("marker kept"), b"keep");
    assert_eq!(fs::read_dir(&out).expect("readable").count(), 2);

    // An empty directory is refused too.
    let empty = dir.path().join("empty");
    fs::create_dir(&empty).expect("writable temp dir");
    argus()
        .arg("run")
        .arg(&scenario)
        .arg("--out")
        .arg(&empty)
        .assert()
        .code(1)
        .stderr(contains("already exists; pass --force"));

    // A run directory is replaced with --force.
    let Some(data) = data_dir() else {
        return;
    };
    let stdout = run_ok(&data, &scenario, &out, &["--force"]);
    assert!(stdout.contains("objects"), "{stdout}");
    assert!(
        !out.join("marker").exists(),
        "the old directory was replaced"
    );
    assert!(out.join("report.html").exists());
}

#[test]
fn force_refuses_non_run_directory() {
    let dir = temp();
    let scenario = tiny_scenario(dir.path(), "snapshot = \"sample\"");
    let out = dir.path().join("precious");
    fs::create_dir(&out).expect("writable temp dir");
    fs::write(out.join("marker"), "keep").expect("writable temp dir");
    // With or without --force: suggesting --force would only lead here.
    for force in [&[][..], &["--force"]] {
        argus()
            .arg("run")
            .arg(&scenario)
            .arg("--out")
            .arg(&out)
            .args(force)
            .assert()
            .code(1)
            .stderr(contains(format!(
                "{} is not an Argus run directory; refusing to replace it",
                out.display()
            )))
            .stderr(contains("help: choose another `--out`"))
            .stderr(contains("pass --force").not());
    }
    assert_eq!(fs::read(out.join("marker")).expect("marker kept"), b"keep");
}

#[test]
fn run_refuses_a_file_as_out() {
    let dir = temp();
    let scenario = tiny_scenario(dir.path(), "snapshot = \"sample\"");
    let out = dir.path().join("out.txt");
    fs::write(&out, "keep").expect("writable temp dir");
    for force in [&[][..], &["--force"]] {
        argus()
            .arg("run")
            .arg(&scenario)
            .arg("--out")
            .arg(&out)
            .args(force)
            .assert()
            .code(1)
            .stderr(contains(format!(
                "{} is a file, not a run directory; refusing to replace it",
                out.display()
            )))
            .stderr(contains("help: choose another `--out`"))
            .stderr(contains("pass --force").not());
    }
    assert_eq!(fs::read(&out).expect("file kept"), b"keep");
}

#[test]
fn report_names_a_missing_or_non_run_directory() {
    let dir = temp();
    let missing = dir.path().join("nope");
    let plain = dir.path().join("plain");
    fs::create_dir(&plain).expect("writable temp dir");
    argus()
        .arg("report")
        .arg(&missing)
        .assert()
        .code(1)
        .stderr(contains(format!("`{}` does not exist", missing.display())))
        .stderr(contains("run.json").not());
    for args in [vec![&plain], vec![&plain, &missing]] {
        // The first problem is named: here the plain directory A.
        let mut cmd = argus();
        cmd.arg("report").arg(args[0]);
        if let Some(other) = args.get(1) {
            cmd.arg("--compare").arg(other);
        }
        cmd.assert()
            .code(1)
            .stderr(contains(format!(
                "`{}` is not an Argus run directory (no run.json)",
                plain.display()
            )))
            .stderr(contains("help: create one with `argus run`"));
    }
    let Some(baseline) = baseline_run() else {
        return;
    };
    argus()
        .arg("report")
        .arg(baseline)
        .arg("--compare")
        .arg(&missing)
        .assert()
        .code(1)
        .stderr(contains(format!("`{}` does not exist", missing.display())));
}

#[test]
fn run_outside_the_data_coverage_fails_before_simulating() {
    let Some(data) = data_dir() else {
        return;
    };
    let dir = temp();
    let scenario = tiny_scenario(dir.path(), "snapshot = \"sample\"");
    let text = fs::read_to_string(&scenario).expect("scenario");
    // Earth-orientation snapshots cover 2000 to a few months ahead; the
    // ephemeris 1849 to 2150.
    for (start, data_name, help) in [
        (
            "2100-01-01T00:00:00 UTC",
            "Earth-orientation data",
            "fetch newer Earth-orientation data with `argus data fetch earth-orientation`",
        ),
        (
            "1990-01-01T00:00:00 UTC",
            "Earth-orientation data",
            "move the scenario's `start`",
        ),
        // Newer Earth-orientation data would not help here.
        (
            "2160-01-01T00:00:00 UTC",
            "planetary ephemeris",
            "move the scenario's `start`",
        ),
    ] {
        fs::write(&scenario, text.replace("2026-11-30T00:00:00 UTC", start))
            .expect("writable temp dir");
        let out = dir.path().join("out");
        argus()
            .arg("--data-dir")
            .arg(&data)
            .arg("run")
            .arg(&scenario)
            .arg("--out")
            .arg(&out)
            .assert()
            .code(1)
            .stderr(contains(format!("is not covered by the {data_name} (")))
            .stderr(contains(format!("help: {help}")))
            .stderr(contains("window").not());
        assert!(!out.exists(), "nothing was written");
    }
}

#[test]
fn force_replaces_what_a_failed_run_left() {
    let Some(data) = data_dir() else {
        return;
    };
    let dir = temp();
    let scenario = tiny_scenario(dir.path(), "snapshot = \"sample\"");
    let out = dir.path().join("failed");
    fs::create_dir(&out).expect("writable temp dir");
    // A run that failed before writing run.json, with a temporary file of
    // the write in progress.
    for name in ["objects.parquet", ".passes.parquet.12345.tmp"] {
        fs::write(out.join(name), "partial").expect("writable temp dir");
    }
    run_ok(&data, &scenario, &out, &["--force"]);
    assert!(out.join("run.json").is_file());
    assert!(!out.join(".passes.parquet.12345.tmp").exists());

    // Anything else in it still makes it not a run directory.
    let other = dir.path().join("other");
    fs::create_dir(&other).expect("writable temp dir");
    fs::write(other.join("objects.parquet"), "partial").expect("writable temp dir");
    fs::write(other.join("notes.txt"), "keep").expect("writable temp dir");
    argus()
        .arg("run")
        .arg(&scenario)
        .arg("--out")
        .arg(&other)
        .arg("--force")
        .assert()
        .code(1)
        .stderr(contains("left over from a failed run, delete it"));
    assert!(other.join("notes.txt").is_file());
}

#[test]
fn run_rejects_snapshot_path_outside_the_data_dir() {
    let dir = temp();
    let scenario = tiny_scenario(dir.path(), "snapshot = \"../secret.json\"");
    let out = dir.path().join("out");
    argus()
        .arg("--data-dir")
        .arg(dir.path())
        .arg("run")
        .arg(&scenario)
        .arg("--out")
        .arg(&out)
        .assert()
        .code(1)
        .stderr(contains("is not a file name"));
    assert!(!out.exists());
}

#[test]
fn run_rejects_snapshot_with_wrong_sha256() {
    let dir = temp();
    let snapshots = dir.path().join("snapshots");
    fs::create_dir(&snapshots).expect("writable temp dir");
    fs::copy(
        assets().join("catalog/celestrak-sample.json"),
        snapshots.join("cat.json"),
    )
    .expect("copy sample");
    let actual = argus_io::data::sha256_file(&snapshots.join("cat.json")).expect("hash");
    let wrong = "0".repeat(64);
    let scenario = tiny_scenario(
        dir.path(),
        &format!("snapshot = \"cat.json\"\nsha256 = \"{wrong}\""),
    );
    let out = dir.path().join("out");
    argus()
        .arg("--data-dir")
        .arg(dir.path())
        .arg("run")
        .arg(&scenario)
        .arg("--out")
        .arg(&out)
        .assert()
        .code(1)
        .stderr(contains(wrong))
        .stderr(contains(actual));
    assert!(!out.exists());
}

#[test]
fn run_names_missing_snapshot_and_fix() {
    let dir = temp();
    let scenario = tiny_scenario(dir.path(), "snapshot = \"missing.json\"");
    argus()
        .arg("--data-dir")
        .arg(dir.path())
        .arg("run")
        .arg(&scenario)
        .arg("--out")
        .arg(dir.path().join("out"))
        .assert()
        .code(1)
        .stderr(contains("missing.json"))
        .stderr(contains("argus data fetch catalog"));
}

#[test]
fn run_names_missing_data_and_fix() {
    let dir = temp();
    let scenario = tiny_scenario(dir.path(), "snapshot = \"sample\"");
    argus()
        .arg("--data-dir")
        .arg(dir.path())
        .arg("run")
        .arg(&scenario)
        .arg("--out")
        .arg(dir.path().join("out"))
        .assert()
        .code(1)
        .stderr(contains("de440s.bsp"))
        .stderr(contains("argus data fetch pinned"));
    assert!(!dir.path().join("out").exists());
}

#[test]
fn run_rejects_zero_threads_as_usage() {
    argus()
        .args(["run", "x.toml", "--threads", "0"])
        .assert()
        .code(2)
        .stderr(contains("'--threads <N>': 0 is not in 1.."));
}

#[test]
fn report_out_requires_compare() {
    argus()
        .args(["report", "some-run", "--out", "x"])
        .assert()
        .code(2)
        .stderr(contains("required arguments were not provided"))
        .stderr(contains("--compare"));
}

#[test]
fn run_outputs_are_byte_identical_across_threads() {
    let Some(four) = baseline_run() else {
        return;
    };
    let data = data_dir().expect("data present");
    let dir = temp();
    let scenario = scenario_copy(dir.path(), "baseline", "6h");
    let one = dir.path().join("one");
    let stdout = run_ok(&data, &scenario, &one, &["--threads", "1"]);
    assert!(stdout.contains(&one.display().to_string()), "{stdout}");
    assert!(stdout.contains("objects: "), "{stdout}");
    assert!(stdout.contains("passes: "), "{stdout}");
    assert!(stdout.contains("seen: "), "{stdout}");

    let a = files(&one);
    let b = files(four);
    let names = |f: &[(String, Vec<u8>)]| f.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(
        names(&a),
        [
            "metrics.json",
            "objects.parquet",
            "passes.parquet",
            "report.html",
            "report.md",
            "run.json",
            "timings.json"
        ]
    );
    assert_eq!(names(&a), names(&b));
    for ((name, x), (_, y)) in a.iter().zip(&b) {
        if name != "timings.json" {
            assert!(x == y, "{name} differs between 1 and 4 threads");
        }
    }
    let timings: serde_json::Value =
        serde_json::from_slice(&fs::read(one.join("timings.json")).expect("timings"))
            .expect("json");
    assert_eq!(timings["threads"], 1);
    let run_json = String::from_utf8(fs::read(one.join("run.json")).expect("run.json"))
        .expect("utf-8 run.json");
    assert!(run_json.contains("\"celestrak-sample.json\""), "{run_json}");
    assert!(!run_json.contains("assets/"), "no paths in run.json");
    assert!(
        !run_json.contains(&data.display().to_string()),
        "no paths in run.json"
    );
}

#[test]
fn report_regenerates_identical_files() {
    let Some(source) = baseline_run() else {
        return;
    };
    let dir = temp();
    let copy = dir.path().join("run");
    fs::create_dir(&copy).expect("writable temp dir");
    for (name, bytes) in files(source) {
        fs::write(copy.join(name), bytes).expect("writable temp dir");
    }
    for name in ["metrics.json", "report.md", "report.html"] {
        fs::remove_file(copy.join(name)).expect("file exists");
    }
    argus().arg("report").arg(&copy).assert().success();
    assert!(files(&copy) == files(source), "regenerated files differ");
}

#[test]
fn compare_runs_end_to_end() {
    let Some(baseline) = baseline_run() else {
        return;
    };
    let data = data_dir().expect("data present");
    let dir = temp();
    let scenario = scenario_copy(dir.path(), "plus-australia", "6h");
    let plus = dir.path().join("plus-australia");
    run_ok(&data, &scenario, &plus, &[]);

    let out = dir.path().join("comparison");
    let assert = argus()
        .arg("report")
        .arg(baseline)
        .arg("--compare")
        .arg(&plus)
        .arg("--out")
        .arg(&out)
        .assert()
        .success()
        .stderr(contains("warning").not());
    let stdout = String::from_utf8(assert.get_output().stdout.clone()).expect("utf-8 stdout");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{stdout}");
    assert!(lines[0].starts_with("comparison written to "), "{stdout}");
    for (line, label) in lines[1..]
        .iter()
        .zip(["Mean wait", "Time in gaps > 1 h", "Seen"])
    {
        assert!(
            line.starts_with(&format!("{label} (all objects): A ")),
            "{stdout}"
        );
    }
    // One more radar can only shorten the wait.
    assert!(lines[1].ends_with(", better"), "{stdout}");
    let markdown = fs::read_to_string(out.join("report.md")).expect("report.md");
    assert!(markdown.contains("exmouth-radar"), "{markdown}");
    assert!(out.join("report.html").exists());
    assert!(out.join("comparison.json").exists());
    assert!(!out.join("metrics.json").exists());

    // One more radar only adds passes, so no gap metric gets worse.
    let metrics = |dir: &Path| {
        let (_, data) = argus_io::run::read_run(dir).expect("readable run");
        argus_metrics::compute(&data)
    };
    let (base, more) = (metrics(baseline), metrics(&plus));
    for (scope, b, p) in [
        ("all", &base.all, &more.all),
        ("LEO", &base.by_class["LEO"], &more.by_class["LEO"]),
    ] {
        assert!(p.mean_wait_s <= b.mean_wait_s, "{scope} mean wait");
        assert!(p.max_gap_median_s <= b.max_gap_median_s, "{scope} max gap");
        assert!(p.max_gap_p95_s <= b.max_gap_p95_s, "{scope} max gap p95");
        assert!(
            p.gap_over_1h_share <= b.gap_over_1h_share,
            "{scope} gaps > 1 h"
        );
        assert!(
            p.gap_over_6h_share <= b.gap_over_6h_share,
            "{scope} gaps > 6 h"
        );
    }
    assert!(
        more.all.mean_wait_s < base.all.mean_wait_s,
        "the radar helps"
    );

    // The default output directory is inside the first run.
    let default = plus.join("compare-baseline-4");
    argus()
        .arg("report")
        .arg(&plus)
        .arg("--compare")
        .arg(baseline)
        .assert()
        .success();
    assert!(default.join("report.md").exists());
}

#[test]
fn compare_prints_a_warning_for_mismatched_runs() {
    let Some(baseline) = baseline_run() else {
        return;
    };
    let dir = temp();
    let copy = dir.path().join("other-version");
    fs::create_dir(&copy).expect("writable temp dir");
    for (name, bytes) in files(baseline) {
        fs::write(copy.join(name), bytes).expect("writable temp dir");
    }
    let run_json = fs::read_to_string(copy.join("run.json")).expect("run.json");
    let version = format!("\"argus_version\": \"{}\"", env!("CARGO_PKG_VERSION"));
    assert!(run_json.contains(&version), "{run_json}");
    fs::write(
        copy.join("run.json"),
        run_json.replace(&version, "\"argus_version\": \"0.0.0-old\""),
    )
    .expect("writable temp dir");
    argus()
        .arg("report")
        .arg(baseline)
        .arg("--compare")
        .arg(&copy)
        .arg("--out")
        .arg(dir.path().join("comparison"))
        .assert()
        .success()
        .stderr(contains("warning: the Argus versions differ"));
}

#[test]
fn compare_refuses_to_write_into_a_run_directory() {
    let Some(baseline) = baseline_run() else {
        return;
    };
    let dir = temp();
    let copy = dir.path().join("run");
    fs::create_dir(&copy).expect("writable temp dir");
    for (name, bytes) in files(baseline) {
        fs::write(copy.join(name), bytes).expect("writable temp dir");
    }
    let before = files(&copy);
    argus()
        .arg("report")
        .arg(&copy)
        .arg("--compare")
        .arg(baseline)
        .arg("--out")
        .arg(&copy)
        .assert()
        .code(1)
        .stderr(contains(format!(
            "{} is a run directory; refusing to write a comparison into it",
            copy.display()
        )));
    assert!(files(&copy) == before, "the run directory was changed");
}

#[test]
fn force_refuses_to_replace_the_current_directory() {
    let dir = temp();
    let scenario = tiny_scenario(dir.path(), "snapshot = \"sample\"");
    let run = dir.path().join("run");
    let inner = run.join("sub");
    fs::create_dir_all(&inner).expect("writable temp dir");
    fs::write(run.join("run.json"), "{}").expect("writable temp dir");
    for (cwd, out) in [(&run, "."), (&inner, "..")] {
        argus()
            .current_dir(cwd)
            .arg("run")
            .arg(&scenario)
            .args(["--out", out, "--force"])
            .assert()
            .code(1)
            .stderr(contains(
                "is the current directory or contains it; refusing to replace it",
            ));
    }
    assert!(run.join("run.json").is_file(), "nothing was removed");
    assert!(inner.is_dir(), "nothing was removed");
}
