//! Metrics computed from hand-built run records.

use argus_core::Epoch;
use argus_core::id::NoradId;
use argus_core::orbit_class::OrbitClass;
use argus_core::pass::{Pass, SensorIndex};
use argus_core::run::{ObjectRecord, RunData, SensorRecord};
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km};
use argus_metrics::{Metrics, compare, compute};

const DAY_S: f64 = 86_400.0;

fn t0() -> Epoch {
    Epoch::from_gregorian_utc_at_midnight(2026, 12, 1)
}

fn object(norad: u64, class: OrbitClass) -> ObjectRecord {
    ObjectRecord {
        norad: NoradId(norad),
        name: None,
        class,
        rejected: None,
    }
}

fn sensor(id: &str) -> SensorRecord {
    SensorRecord {
        id: SensorId(id.to_owned()),
        kind: "radar".to_owned(),
        latitude: Deg(0.0),
        longitude: Deg(0.0),
        altitude: Km(0.0),
    }
}

fn pass(norad: u64, sensor: u16, start_s: f64, end_s: f64) -> Pass {
    Pass {
        norad: NoradId(norad),
        sensor: SensorIndex(sensor),
        start: t0() + start_s,
        end: t0() + end_s,
        max_elevation: Deg(45.0),
        t_max_elevation: t0() + start_s,
        min_range: Km(1000.0),
        start_truncated: false,
        end_truncated: false,
    }
}

fn run(
    period_s: f64,
    objects: Vec<ObjectRecord>,
    sensors: Vec<SensorRecord>,
    mut passes: Vec<Pass>,
) -> RunData {
    passes.sort_by_key(Pass::sort_key);
    RunData {
        start: t0(),
        end: t0() + period_s,
        objects,
        sensors,
        passes,
    }
}

#[test]
fn coverage_counts_unseen_objects() {
    let objects = (1..=4).map(|n| object(n, OrbitClass::Leo)).collect();
    let data = run(
        DAY_S,
        objects,
        vec![sensor("A")],
        vec![pass(2, 0, 0.0, 10.0)],
    );
    let m = compute(&data);
    assert_eq!(m.objects, 4);
    assert_eq!(m.all.objects, 4);
    assert_eq!(m.all.seen, 1);
    assert!((m.all.seen_share - 0.25).abs() < 1e-12);
    assert_eq!(m.all.fewer_than_two, 4);
    assert!((m.all.fewer_than_two_share - 1.0).abs() < 1e-12);
    assert!((m.all.visible_time_share - 10.0 / DAY_S / 4.0).abs() < 1e-15);
    assert!(m.all.revisit.is_none());
    assert_eq!(m.by_class.keys().collect::<Vec<_>>(), ["LEO"]);
    assert!((m.period_s - DAY_S).abs() < 1e-9);
}

#[test]
fn rejected_objects_count_in_denominators_and_their_passes_count() {
    let mut rejected = object(1, OrbitClass::Leo);
    rejected.rejected = Some("re-entered".to_owned());
    let data = run(
        DAY_S,
        vec![rejected, object(2, OrbitClass::Leo)],
        vec![sensor("A")],
        vec![pass(1, 0, 0.0, 10.0)],
    );
    let m = compute(&data);
    assert_eq!(m.objects, 2);
    assert_eq!(m.rejected, 1);
    assert_eq!(m.all.seen, 1);
    assert!((m.all.seen_share - 0.5).abs() < 1e-12);
}

#[test]
fn revisit_uses_interior_gaps_only() {
    let data = run(
        DAY_S,
        vec![object(1, OrbitClass::Leo)],
        vec![sensor("A")],
        vec![
            pass(1, 0, 0.0, 10.0),
            pass(1, 0, 100.0, 110.0),
            pass(1, 0, 400.0, 410.0),
        ],
    );
    let m = compute(&data);
    let r = m.all.revisit.as_ref().expect("two gaps");
    assert_eq!(r.count, 2);
    assert!((r.median_s - 90.0).abs() < 1e-9);
    assert!((r.p95_s - 290.0).abs() < 1e-9);
    assert!((r.max_s - 290.0).abs() < 1e-9);
    assert_eq!(r.histogram.len(), 10);
    let edges: Vec<f64> = r.histogram.iter().map(|&(e, _)| e).collect();
    assert_eq!(
        edges,
        [
            0.0, 60.0, 300.0, 900.0, 1800.0, 3600.0, 7200.0, 14400.0, 28800.0, 86400.0
        ]
    );
    let counts: Vec<usize> = r.histogram.iter().map(|&(_, c)| c).collect();
    assert_eq!(counts, [0, 2, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(m.all.fewer_than_two, 0);
    assert_eq!(m.by_class["LEO"].revisit, m.all.revisit);
}

#[test]
fn overlapping_passes_from_two_sensors_merge() {
    // Sensor A sees [0, 100], sensor B sees [50, 200] and [200, 260]
    // (touching), then A again at [1000, 1010]: one gap of 740 s.
    let data = run(
        DAY_S,
        vec![object(1, OrbitClass::Meo)],
        vec![sensor("A"), sensor("B")],
        vec![
            pass(1, 0, 0.0, 100.0),
            pass(1, 1, 50.0, 200.0),
            pass(1, 1, 200.0, 260.0),
            pass(1, 0, 1000.0, 1010.0),
        ],
    );
    let m = compute(&data);
    let r = m.all.revisit.as_ref().expect("one gap");
    assert_eq!(r.count, 1);
    assert!((r.max_s - 740.0).abs() < 1e-9);
    assert!((m.all.visible_time_share - 270.0 / DAY_S).abs() < 1e-15);
    assert_eq!(m.all.fewer_than_two, 0);
}

#[test]
fn one_merged_interval_counts_as_fewer_than_two() {
    let data = run(
        DAY_S,
        vec![object(1, OrbitClass::Leo)],
        vec![sensor("A"), sensor("B")],
        vec![pass(1, 0, 0.0, 100.0), pass(1, 1, 50.0, 200.0)],
    );
    let m = compute(&data);
    assert_eq!(m.all.seen, 1);
    assert_eq!(m.all.fewer_than_two, 1);
    assert!(m.all.revisit.is_none());
}

#[test]
fn percentiles_are_nearest_rank() {
    // Gaps of 10, 20, ..., 200 s (20 gaps), pooled over two objects.
    let mut passes = Vec::new();
    let mut t = 0.0;
    for k in 1..=10 {
        passes.push(pass(1, 0, t, t + 1.0));
        t += 1.0 + f64::from(k) * 10.0;
    }
    passes.push(pass(1, 0, t, t + 1.0));
    let mut t = 0.0;
    for k in 11..=20 {
        passes.push(pass(2, 0, t, t + 1.0));
        t += 1.0 + f64::from(k) * 10.0;
    }
    passes.push(pass(2, 0, t, t + 1.0));
    let data = run(
        DAY_S,
        vec![object(1, OrbitClass::Leo), object(2, OrbitClass::Geo)],
        vec![sensor("A")],
        passes,
    );
    let m = compute(&data);
    let r = m.all.revisit.as_ref().expect("gaps");
    assert_eq!(r.count, 20);
    // Nearest rank: ceil(0.5 * 20) = 10th -> 100 s; ceil(0.95 * 20) = 19th -> 190 s.
    assert!((r.median_s - 100.0).abs() < 1e-9);
    assert!((r.p95_s - 190.0).abs() < 1e-9);
    assert!((r.max_s - 200.0).abs() < 1e-9);
    let counts: Vec<usize> = r.histogram.iter().map(|&(_, c)| c).collect();
    assert_eq!(counts, [5, 15, 0, 0, 0, 0, 0, 0, 0, 0]);
    // Per class: LEO has 10..100, GEO 110..200.
    let leo = m.by_class["LEO"].revisit.as_ref().expect("LEO gaps");
    assert!((leo.median_s - 50.0).abs() < 1e-9);
    assert!((leo.p95_s - 100.0).abs() < 1e-9);
    let geo = m.by_class["GEO"].revisit.as_ref().expect("GEO gaps");
    assert!((geo.median_s - 150.0).abs() < 1e-9);
}

#[test]
fn histogram_last_bin_is_open_ended() {
    let data = run(
        3.0 * DAY_S,
        vec![object(1, OrbitClass::Geo)],
        vec![sensor("A")],
        vec![
            pass(1, 0, 0.0, 10.0),
            pass(1, 0, 2.0 * DAY_S, 2.0 * DAY_S + 10.0),
        ],
    );
    let r = compute(&data).all.revisit.expect("one gap");
    assert_eq!(r.histogram[9], (86_400.0, 1));
}

#[test]
fn sensor_busy_time_is_a_union() {
    // Sensor A tracks two objects at overlapping times: [0, 100] and
    // [50, 150] -> busy 150 s. Sensor C has no passes.
    let data = run(
        1000.0,
        vec![object(1, OrbitClass::Leo), object(2, OrbitClass::Leo)],
        vec![sensor("A"), sensor("B"), sensor("C")],
        vec![
            pass(1, 0, 0.0, 100.0),
            pass(2, 0, 50.0, 150.0),
            pass(2, 1, 500.0, 600.0),
        ],
    );
    let m = compute(&data);
    assert_eq!(m.sensors.keys().collect::<Vec<_>>(), ["A", "B", "C"]);
    let a = &m.sensors["A"];
    assert_eq!(a.passes, 2);
    assert!((a.busy_s - 150.0).abs() < 1e-9);
    assert!((a.busy_share - 0.15).abs() < 1e-12);
    let b = &m.sensors["B"];
    assert_eq!(b.passes, 1);
    assert!((b.busy_s - 100.0).abs() < 1e-9);
    let c = &m.sensors["C"];
    assert_eq!(c.passes, 0);
    assert!(c.busy_s.abs() < f64::EPSILON);
    assert!(c.busy_share.abs() < f64::EPSILON);
}

#[test]
fn empty_run_has_no_nan() {
    let data = run(DAY_S, Vec::new(), Vec::new(), Vec::new());
    let m = compute(&data);
    assert_eq!(m.all.objects, 0);
    assert!(m.all.seen_share.abs() < f64::EPSILON);
    assert!(m.all.fewer_than_two_share.abs() < f64::EPSILON);
    assert!(m.all.visible_time_share.abs() < f64::EPSILON);
    assert!(m.by_class.is_empty());
    assert!(m.period_s.is_finite());
    let json = serde_json::to_string(&m).expect("serialize");
    // `revisit` is the only field that may be null; a NaN would also
    // serialize as null.
    assert_eq!(json.matches("null").count(), 1);
}

fn sample() -> Metrics {
    compute(&run(
        DAY_S,
        vec![
            object(1, OrbitClass::Leo),
            object(2, OrbitClass::Leo),
            object(3, OrbitClass::Geo),
        ],
        vec![sensor("A"), sensor("B")],
        vec![
            pass(1, 0, 0.0, 10.0),
            pass(1, 1, 100.0, 110.0),
            pass(1, 0, 400.0, 410.0),
            pass(3, 1, 0.0, 600.0),
        ],
    ))
}

#[test]
fn compare_rows_are_ordered_and_handle_zero() {
    let a = sample();
    // Run b: only LEO and MEO objects, an extra sensor, and no GEO.
    let b = compute(&run(
        DAY_S,
        vec![object(1, OrbitClass::Leo), object(4, OrbitClass::Meo)],
        vec![sensor("A"), sensor("Z")],
        vec![pass(1, 0, 0.0, 10.0), pass(4, 1, 0.0, 10.0)],
    ));
    let c = compare(&a, &b);
    let names: Vec<&str> = c.rows.iter().map(|r| r.metric.as_str()).collect();
    let mut expected = Vec::new();
    for scope in ["all", "GEO", "LEO", "MEO"] {
        for m in [
            "seen_share",
            "fewer_than_two_share",
            "visible_time_share",
            "revisit_median_s",
            "revisit_p95_s",
        ] {
            expected.push(format!("{scope}.{m}"));
        }
    }
    for s in ["A", "B", "Z"] {
        expected.push(format!("sensor.{s}.passes"));
    }
    assert_eq!(names, expected);

    let row = |name: &str| c.rows.iter().find(|r| r.metric == name).expect(name);
    // GEO present in a only: b side is zero.
    let geo = row("GEO.seen_share");
    assert!((geo.a - 1.0).abs() < 1e-12);
    assert!(geo.b.abs() < f64::EPSILON);
    assert!((geo.delta + 1.0).abs() < 1e-12);
    assert_eq!(geo.delta_pct, Some(-100.0));
    // MEO present in b only: a == 0, so no percentage.
    let meo = row("MEO.seen_share");
    assert!(meo.a.abs() < f64::EPSILON);
    assert!((meo.b - 1.0).abs() < 1e-12);
    assert_eq!(meo.delta_pct, None);
    // Revisit missing on b counts as zero.
    let leo_med = row("LEO.revisit_median_s");
    assert!((leo_med.a - 90.0).abs() < 1e-9);
    assert!(leo_med.b.abs() < f64::EPSILON);
    // Sensor missing on a side counts as zero passes.
    let z = row("sensor.Z.passes");
    assert!(z.a.abs() < f64::EPSILON);
    assert!((z.b - 1.0).abs() < f64::EPSILON);
    assert_eq!(z.delta_pct, None);
    let sa = row("sensor.A.passes");
    assert!((sa.a - 2.0).abs() < f64::EPSILON);
    assert!((sa.b - 1.0).abs() < f64::EPSILON);
    assert_eq!(sa.delta_pct, Some(-50.0));
    for r in &c.rows {
        assert!(r.a.is_finite() && r.b.is_finite() && r.delta.is_finite());
        assert!(r.delta_pct.is_none_or(f64::is_finite));
    }
}

#[test]
fn compare_with_itself_has_zero_deltas() {
    let a = sample();
    let c = compare(&a, &a);
    assert!(c.rows.iter().all(|r| r.delta.abs() < f64::EPSILON));
}

#[test]
fn metrics_json_is_stable() {
    let m = sample();
    let first = serde_json::to_string(&m).expect("serialize");
    let second = serde_json::to_string(&compute(&run(
        DAY_S,
        vec![
            object(1, OrbitClass::Leo),
            object(2, OrbitClass::Leo),
            object(3, OrbitClass::Geo),
        ],
        vec![sensor("A"), sensor("B")],
        vec![
            pass(1, 0, 0.0, 10.0),
            pass(1, 1, 100.0, 110.0),
            pass(1, 0, 400.0, 410.0),
            pass(3, 1, 0.0, 600.0),
        ],
    )))
    .expect("serialize");
    assert_eq!(first, second);
    assert_eq!(first, serde_json::to_string(&m).expect("serialize"));
    assert!(first.find("\"GEO\"") < first.find("\"LEO\""));
    let c = serde_json::to_string(&compare(&m, &m)).expect("serialize");
    assert!(!c.contains("NaN") && !c.contains("inf"));
}
