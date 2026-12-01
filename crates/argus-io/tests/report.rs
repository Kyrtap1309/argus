//! Run reports and run comparisons: `report.md`, `report.html` and
//! `metrics.json`.

use std::fs;
use std::path::Path;

use argus_core::Epoch;
use argus_core::id::NoradId;
use argus_core::orbit_class::OrbitClass;
use argus_core::pass::{Pass, SensorIndex};
use argus_core::run::{ObjectRecord, RunData, SensorRecord};
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km, Seconds};
use argus_io::report::{Report, render, render_compare, write_compare_report, write_report};
use argus_io::run::{RunInfo, Timings, write_run};
use argus_io::scenario::{self, Scenario, TruthModel};
use argus_metrics::{Metrics, compare, compute};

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
        data_files: vec![],
    }
}

fn pass(start: Epoch, offset_s: f64, length_s: f64, norad: u64, sensor: u16) -> Pass {
    let start = start + offset_s;
    Pass {
        norad: NoradId(norad),
        sensor: SensorIndex(sensor),
        start,
        end: start + length_s,
        max_elevation: Deg(47.25),
        t_max_elevation: start + length_s / 2.0,
        min_range: Km(812.375),
        start_truncated: false,
        end_truncated: false,
    }
}

fn object(norad: u64, class: OrbitClass) -> ObjectRecord {
    ObjectRecord {
        norad: NoradId(norad),
        name: None,
        class,
        rejected: None,
    }
}

/// LEO with gaps between passes, MEO seen once, HEO never seen.
fn data() -> RunData {
    let start = scenario().start;
    let mut passes = vec![
        pass(start, 0.0, 400.0, 25544, 0),
        pass(start, 3600.0, 400.0, 25544, 0),
        pass(start, 9000.0, 300.0, 25544, 0),
        pass(start, 600.0, 500.0, 43013, 0),
    ];
    passes.sort_by_key(Pass::sort_key);
    RunData {
        start,
        end: start + 36.0 * 3600.0,
        objects: vec![
            object(25544, OrbitClass::Leo),
            object(43013, OrbitClass::Meo),
            object(99999, OrbitClass::Heo),
        ],
        sensors: vec![SensorRecord {
            id: SensorId("solo".to_owned()),
            kind: "radar".to_owned(),
            latitude: Deg(10.0),
            longitude: Deg(20.0),
            altitude: Km(0.1),
        }],
        passes,
    }
}

fn metrics() -> Metrics {
    compute(&data())
}

#[test]
fn report_lists_every_class_present() {
    let m = metrics();
    assert_eq!(m.by_class.len(), 3);
    let report = render(&info(), &m);
    for class in m.by_class.keys() {
        assert!(
            report.markdown.contains(class.as_str()),
            "{class} not in md"
        );
        assert!(report.html.contains(class.as_str()), "{class} not in html");
    }
    assert!(report.markdown.contains("solo"));
    assert!(report.html.contains("solo"));
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
}

#[test]
fn report_shows_header_and_human_values() {
    let report = render(&info(), &metrics());
    for text in [&report.markdown, &report.html] {
        assert!(text.contains("minimal"));
        assert!(text.contains("2026-12-01T00:00:00Z"));
        assert!(text.contains("2026-12-02T12:00:00Z"));
        assert!(text.contains("sample.json"));
        assert!(text.contains(&"ab".repeat(32)));
        assert!(text.contains("0.1.0"));
        // LEO: gaps of 3200 s and 5000 s between passes, then 120 300 s
        // to the end; seen share 2 of 3 objects.
        assert!(text.contains("1 d 09 h 25 min 00 s"), "max gap missing");
        assert!(
            text.contains("1 h 23 min 20 s"),
            "longest gap between passes missing"
        );
        assert!(text.contains("66.7 %"), "seen share missing");
        assert!(!text.contains("NaN"));
    }
}

#[test]
fn html_is_self_contained() {
    let report = render(&info(), &metrics());
    let html = &report.html;
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(!html.contains("http"), "external reference in html");
    assert!(!html.contains("<script"));
    assert!(html.contains("<svg"));
    assert!(html.contains("role=\"img\""));
    assert!(html.contains("<html lang=\"en\">"));
    assert!(html.contains("prefers-color-scheme"));
    let compare = render_compare((&info(), &metrics()), (&info(), &metrics()));
    assert!(!compare.html.contains("http"));
    assert!(!compare.html.contains("<script"));
    assert!(compare.html.contains("<svg"));
}

#[test]
fn user_strings_are_escaped() {
    let mut info = info();
    info.scenario.name = "<b>x</b> | y".to_owned();
    for report in [
        render(&info, &metrics()),
        render_compare((&info, &metrics()), (&info, &metrics())),
    ] {
        assert!(!report.markdown.contains("<b>"), "raw tag in md");
        assert!(report.markdown.contains(r"\<b\>x\</b\> \| y"));
        assert!(!report.html.contains("<b>"), "raw tag in html");
        assert!(report.html.contains("&lt;b&gt;x&lt;/b&gt; | y"));
    }
}

#[test]
fn compare_warns_on_mismatched_inputs() {
    let mut a = info();
    a.catalog_file = "celestrak_active.json".to_owned();
    let mut b = a.clone();
    b.catalog_sha256 = "cd".repeat(32);
    b.scenario.duration = Seconds(24.0 * 3600.0);
    let m = metrics();
    let report = render_compare((&a, &m), (&b, &m));
    assert_eq!(report.warnings.len(), 2, "{:?}", report.warnings);
    for warning in &report.warnings {
        // Markdown escapes `_`; the text is otherwise verbatim.
        let md = warning.replace('_', r"\_");
        assert!(report.markdown.contains(&md), "{md} not in md");
        assert!(
            report.html.contains(warning.as_str()),
            "{warning} not in html"
        );
    }
    assert!(report.markdown.contains(r"celestrak\_active.json"));
    assert!(report.html.contains("celestrak_active.json"));
    let same = render_compare((&a, &m), (&a, &m));
    assert!(same.warnings.is_empty(), "{:?}", same.warnings);
}

#[test]
fn compare_shows_a_dash_for_a_class_missing_from_one_run() {
    let a = metrics();
    let mut b = metrics();
    b.by_class.remove("HEO");
    let report = render_compare((&info(), &a), (&info(), &b));
    // HEO in A: one object, never seen.
    assert!(
        report.markdown.contains("| Seen | 0.0 % | — | — | — |"),
        "{}",
        report.markdown
    );
    assert!(report.html.contains(
        "<th scope=\"row\">Seen</th><td class=\"num\">0.0 %</td>\
         <td class=\"num\">—</td><td class=\"num\">—</td><td class=\"num\">—</td>"
    ));
}

#[test]
fn compare_warns_on_start_and_engine_differences() {
    let a = info();
    let mut b = info();
    b.scenario.start = b.scenario.start + 60.0;
    b.scenario.engine.step_leo = Seconds(40.0);
    let m = metrics();
    let report = render_compare((&a, &m), (&b, &m));
    assert_eq!(report.warnings.len(), 2, "{:?}", report.warnings);
    assert!(report.warnings[0].starts_with("The start times differ"));
    assert!(report.warnings[1].starts_with("The engine settings differ"));
}

#[test]
fn compare_shows_deltas() {
    let a = metrics();
    let mut short = data();
    short.passes.pop();
    let b = compute(&short);
    let report = render_compare((&info(), &a), (&info(), &b));
    for text in [&report.markdown, &report.html] {
        assert!(text.contains("Δ %"));
        // all.seen_share: 2/3 -> 1/3 or the like; some delta in points.
        assert!(text.contains(" pp"));
        assert!(!text.contains("NaN"));
    }
}

#[test]
fn report_is_deterministic() {
    let m = metrics();
    assert_eq!(render(&info(), &m), render(&info(), &m));
    let mut b = info();
    b.catalog_sha256 = "cd".repeat(32);
    assert_eq!(
        render_compare((&info(), &m), (&b, &m)),
        render_compare((&info(), &m), (&b, &m))
    );
}

fn no_temp_files(dir: &Path) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir: {e}"));
    for entry in entries {
        let name = entry.unwrap_or_else(|e| panic!("entry: {e}")).file_name();
        let name = name.to_string_lossy();
        assert!(!name.starts_with('.'), "left behind {name}");
        assert!(!name.contains("tmp"), "left behind {name}");
    }
}

#[test]
fn write_report_writes_three_files() {
    let dir = tempfile::tempdir().unwrap();
    let m = metrics();
    let report: Report = render(&info(), &m);
    write_report(dir.path(), &m, &report).unwrap();
    let json = fs::read_to_string(dir.path().join("metrics.json")).unwrap();
    assert!(json.ends_with("}\n"));
    assert_eq!(json, serde_json::to_string_pretty(&m).unwrap() + "\n");
    assert_eq!(
        fs::read_to_string(dir.path().join("report.md")).unwrap(),
        report.markdown
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("report.html")).unwrap(),
        report.html
    );
    no_temp_files(dir.path());
}

#[test]
fn write_compare_report_writes_comparison_not_metrics() {
    let dir = tempfile::tempdir().unwrap();
    let m = metrics();
    let mut b = info();
    b.catalog_sha256 = "cd".repeat(32);
    let report = render_compare((&info(), &m), (&b, &m));
    let comparison = compare(&m, &m);
    fs::write(dir.path().join("report.md"), "old").unwrap();
    write_compare_report(dir.path(), &comparison, &report).unwrap();
    let json = fs::read_to_string(dir.path().join("comparison.json")).unwrap();
    assert_eq!(
        json,
        serde_json::to_string_pretty(&comparison).unwrap() + "\n"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("report.md")).unwrap(),
        report.markdown
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("report.html")).unwrap(),
        report.html
    );
    assert!(!dir.path().join("metrics.json").exists());
    no_temp_files(dir.path());
}

#[test]
fn write_run_removes_stale_reports() {
    let dir = tempfile::tempdir().unwrap();
    for file in ["metrics.json", "report.md", "report.html"] {
        fs::write(dir.path().join(file), "stale").unwrap();
    }
    let timings = Timings {
        wall_s: 1.0,
        threads: 1,
        cpu: None,
        os: "linux".to_owned(),
    };
    write_run(dir.path(), &info(), &data(), &timings).unwrap();
    for file in ["metrics.json", "report.md", "report.html"] {
        assert!(!dir.path().join(file).exists(), "stale {file} kept");
    }
    assert!(dir.path().join("run.json").is_file());
    no_temp_files(dir.path());
}

#[test]
fn compare_shows_null_and_a_dash_for_a_sensor_missing_from_one_run() {
    let a = metrics();
    let mut extra = data();
    extra.sensors.push(SensorRecord {
        id: SensorId("second".to_owned()),
        kind: "optical".to_owned(),
        latitude: Deg(-10.0),
        longitude: Deg(20.0),
        altitude: Km(0.1),
    });
    let b = compute(&extra);
    let comparison = compare(&a, &b);
    let json: serde_json::Value = serde_json::to_value(&comparison).unwrap();
    let row = json["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["metric"] == "sensor.second.passes")
        .unwrap();
    assert!(row["a"].is_null(), "{row}");
    assert_eq!(row["b"], 0.0);
    assert!(
        row["delta"].is_null() && row["delta_pct"].is_null(),
        "{row}"
    );
    let report = render_compare((&info(), &a), (&info(), &b));
    assert!(
        report.markdown.contains("| second | — | 0 | — | — |"),
        "{}",
        report.markdown
    );
    assert!(report.html.contains(
        "<th scope=\"row\">second</th><td class=\"num\">—</td>\
         <td class=\"num\">0</td><td class=\"num\">—</td><td class=\"num\">—</td>"
    ));
}

/// A change to run B's inputs.
type Change = fn(&mut RunInfo);

#[test]
fn compare_warns_on_truth_population_data_and_version() {
    let m = metrics();
    let a = info();
    let cases: [(&str, Change); 4] = [
        ("truth models differ", |b| {
            b.scenario.truth = match b.scenario.truth {
                TruthModel::Numerical => TruthModel::Sgp4,
                TruthModel::Sgp4 => TruthModel::Numerical,
            };
        }),
        ("population filters differ", |b| {
            b.scenario.population.limit = Some(10);
            b.scenario.population.classes = Some(vec![OrbitClass::Leo, OrbitClass::Geo]);
        }),
        ("data files differ", |b| {
            b.data_files = vec![("de440s.bsp".to_owned(), "ef".repeat(32))];
        }),
        ("Argus versions differ", |b| {
            b.argus_version = "0.2.0".to_owned();
        }),
    ];
    for (expected, change) in cases {
        let mut b = a.clone();
        change(&mut b);
        let report = render_compare((&a, &m), (&b, &m));
        assert_eq!(
            report.warnings.len(),
            1,
            "{expected}: {:?}",
            report.warnings
        );
        assert!(
            report.warnings[0].contains(expected),
            "{expected}: {:?}",
            report.warnings
        );
        assert!(report.html.contains(expected));
    }
    let mut b = a.clone();
    b.scenario.population.limit = Some(10);
    b.scenario.population.classes = Some(vec![OrbitClass::Leo, OrbitClass::Geo]);
    let report = render_compare((&a, &m), (&b, &m));
    assert!(
        report.warnings[0]
            .contains("A simulates every object, B simulates classes LEO, GEO; at most 10 objects"),
        "{:?}",
        report.warnings
    );
}
