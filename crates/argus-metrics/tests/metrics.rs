//! Metrics computed from hand-built run records.

use argus_core::Epoch;
use argus_core::id::NoradId;
use argus_core::orbit_class::OrbitClass;
use argus_core::pass::{Pass, SensorIndex};
use argus_core::run::{ObjectRecord, Rejection, RunData, SensorRecord};
use argus_core::scenario::SensorKind;
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km};
use argus_metrics::{Better, Kind, Metric, Metrics, Scope, compare, compute};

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
        kind: SensorKind::Radar,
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
    assert!(m.all.gap_lengths.is_none());
    assert_eq!(m.by_class.keys().collect::<Vec<_>>(), ["LEO"]);
    assert!((m.period_s - DAY_S).abs() < 1e-9);
}

#[test]
fn rejected_objects_count_in_denominators_and_their_passes_count() {
    let mut rejected = object(1, OrbitClass::Leo);
    rejected.rejected = Some(Rejection::Reentered { at: t0() + 600.0 });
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
fn gap_lengths_use_interior_gaps_only() {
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
    let r = m.all.gap_lengths.as_ref().expect("two gaps");
    assert_eq!(r.count, 2);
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
    assert_eq!(m.by_class["LEO"].gap_lengths, m.all.gap_lengths);
    // The trailing gap counts in the gap metrics, not in the histogram.
    assert!((m.all.max_gap_median_s - (DAY_S - 410.0)).abs() < 1e-9);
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
    let r = m.all.gap_lengths.as_ref().expect("one gap");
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
    assert!(m.all.gap_lengths.is_none());
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.0)
}

#[test]
fn one_pass_mid_run() {
    // Gaps of 400 s before and 500 s after the pass.
    let data = run(
        1000.0,
        vec![object(1, OrbitClass::Leo)],
        vec![sensor("A")],
        vec![pass(1, 0, 400.0, 500.0)],
    );
    let c = compute(&data).all;
    assert!(close(
        c.mean_wait_s,
        (400.0f64.powi(2) + 500.0f64.powi(2)) / 2000.0
    ));
    assert!(close(c.max_gap_median_s, 500.0));
    assert!(close(c.max_gap_p95_s, 500.0));
    assert_eq!(
        (c.gap_over_1h_share, c.gap_over_6h_share),
        (0.0, 0.0),
        "no gap is over 1 h"
    );
    assert!(c.gap_lengths.is_none(), "edge gaps are not interior");
}

#[test]
fn no_pass_waits_half_the_period() {
    let data = run(
        DAY_S,
        vec![object(1, OrbitClass::Leo)],
        vec![sensor("A")],
        Vec::new(),
    );
    let c = compute(&data).all;
    assert!(close(c.mean_wait_s, DAY_S / 2.0));
    assert!(close(c.max_gap_median_s, DAY_S));
    assert!(close(c.max_gap_p95_s, DAY_S));
    assert!(close(c.gap_over_1h_share, 1.0));
    assert!(close(c.gap_over_6h_share, 1.0));
}

#[test]
fn pass_touching_an_edge_leaves_one_gap() {
    for (from, to) in [(0.0, 100.0), (900.0, 1000.0)] {
        let data = run(
            1000.0,
            vec![object(1, OrbitClass::Leo)],
            vec![sensor("A")],
            vec![pass(1, 0, from, to)],
        );
        let c = compute(&data).all;
        assert!(close(c.mean_wait_s, 900.0 * 900.0 / 2000.0), "{from}");
        assert!(close(c.max_gap_median_s, 900.0), "{from}");
    }
    // A pass covering the whole period leaves nothing to wait for.
    let data = run(
        1000.0,
        vec![object(1, OrbitClass::Leo)],
        vec![sensor("A")],
        vec![pass(1, 0, -10.0, 1010.0)],
    );
    let c = compute(&data).all;
    assert!(c.mean_wait_s.abs() < f64::EPSILON);
    assert!(c.max_gap_median_s.abs() < f64::EPSILON);
}

#[test]
fn long_gap_share_and_max_gap_percentiles() {
    // Object 1: never seen (gap 1 d). Object 2: seen at 0-10 s and from
    // 7 h on (one 7 h gap less 10 s, then a tail). Object 3: seen at
    // 2 h for 10 s, so gaps of 2 h and 22 h less 10 s.
    let h = 3_600.0;
    let data = run(
        DAY_S,
        vec![
            object(1, OrbitClass::Leo),
            object(2, OrbitClass::Leo),
            object(3, OrbitClass::Geo),
        ],
        vec![sensor("A")],
        vec![
            pass(2, 0, 0.0, 10.0),
            pass(2, 0, 7.0 * h, DAY_S),
            pass(3, 0, 2.0 * h, 2.0 * h + 10.0),
        ],
    );
    let m = compute(&data);
    let all = &m.all;
    let exposure = 3.0 * DAY_S;
    let g2 = 7.0 * h - 10.0;
    let (g3a, g3b) = (2.0 * h, DAY_S - 2.0 * h - 10.0);
    assert!(close(
        all.gap_over_1h_share,
        (DAY_S + g2 + g3a + g3b) / exposure
    ));
    assert!(close(all.gap_over_6h_share, (DAY_S + g2 + g3b) / exposure));
    assert!(close(
        all.mean_wait_s,
        (DAY_S * DAY_S + g2 * g2 + g3a * g3a + g3b * g3b) / (2.0 * exposure)
    ));
    // Longest gaps sorted: g2, g3b, 1 d; nearest-rank median is the 2nd.
    assert!(close(all.max_gap_median_s, g3b));
    assert!(close(all.max_gap_p95_s, DAY_S));
    let leo = &m.by_class["LEO"];
    assert!(close(leo.max_gap_median_s, g2));
    assert!(close(leo.max_gap_p95_s, DAY_S));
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
    let r = compute(&data).all.gap_lengths.expect("one gap");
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
fn sensor_counts_only_passes_in_the_period() {
    // A pass wholly after the period counts neither as a pass nor as busy
    // time; one that straddles the end counts once, clipped.
    let data = run(
        1000.0,
        vec![object(1, OrbitClass::Leo)],
        vec![sensor("A")],
        vec![pass(1, 0, 900.0, 1100.0), pass(1, 0, 1200.0, 1300.0)],
    );
    let m = compute(&data);
    let a = &m.sensors["A"];
    assert_eq!(a.passes, 1);
    assert!((a.busy_s - 100.0).abs() < 1e-9);
}

#[test]
fn empty_run_has_no_nan() {
    let data = run(DAY_S, Vec::new(), Vec::new(), Vec::new());
    let m = compute(&data);
    assert_eq!(m.all.objects, 0);
    assert!(m.all.seen_share.abs() < f64::EPSILON);
    assert!(m.all.fewer_than_two_share.abs() < f64::EPSILON);
    assert!(m.all.visible_time_share.abs() < f64::EPSILON);
    assert!(m.all.mean_wait_s.abs() < f64::EPSILON);
    assert!(m.all.max_gap_median_s.abs() < f64::EPSILON);
    assert!(m.all.max_gap_p95_s.abs() < f64::EPSILON);
    assert!(m.all.gap_over_1h_share.abs() < f64::EPSILON);
    assert!(m.all.gap_over_6h_share.abs() < f64::EPSILON);
    assert!(m.by_class.is_empty());
    assert!(m.period_s.is_finite());
    let json = serde_json::to_string(&m).expect("serialize");
    // `gap_lengths` is the only field that may be null; a NaN would also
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
fn compare_rows_are_ordered_and_mark_absent_values() {
    let a = sample();
    // Run b: only LEO and MEO objects, an extra sensor, and no GEO.
    let b = compute(&run(
        DAY_S,
        vec![object(1, OrbitClass::Leo), object(4, OrbitClass::Meo)],
        vec![sensor("A"), sensor("Z")],
        vec![pass(1, 0, 0.0, 10.0), pass(4, 1, 0.0, 10.0)],
    ));
    let c = compare(&a, &b);
    let keys: Vec<(Scope, Metric)> = c.rows.iter().map(|r| (r.scope.clone(), r.metric)).collect();
    let mut expected = Vec::new();
    for scope in [
        Scope::All,
        Scope::Class("GEO".into()),
        Scope::Class("LEO".into()),
        Scope::Class("MEO".into()),
    ] {
        for m in Metric::CLASS {
            expected.push((scope.clone(), m));
        }
    }
    for s in ["A", "B", "Z"] {
        expected.push((Scope::Sensor(s.into()), Metric::Passes));
    }
    assert_eq!(keys, expected);
    assert_eq!(
        Metric::CLASS.map(Metric::name),
        [
            "seen_share",
            "fewer_than_two_share",
            "visible_time_share",
            "mean_wait_s",
            "max_gap_median_s",
            "max_gap_p95_s",
            "gap_over_1h_share",
            "gap_over_6h_share",
        ]
    );

    let class = |code: &str, m: Metric| {
        c.row(&Scope::Class(code.into()), m)
            .unwrap_or_else(|| panic!("{code} {m}"))
    };
    let sensor = |id: &str| {
        c.row(&Scope::Sensor(id.into()), Metric::Passes)
            .unwrap_or_else(|| panic!("{id}"))
    };
    // GEO present in a only: no value on the b side, so no difference.
    let geo = class("GEO", Metric::SeenShare);
    assert_eq!(geo.a, Some(1.0));
    assert_eq!(geo.b, None);
    assert_eq!(geo.delta, None);
    assert_eq!(geo.delta_pct, None);
    // MEO present in b only.
    let meo = class("MEO", Metric::MeanWait);
    assert_eq!(meo.a, None);
    assert!(meo.b.is_some());
    assert_eq!(meo.delta, None);
    // LEO in both: run a's object 2 is never seen, run b has no object 2.
    let leo = class("LEO", Metric::SeenShare);
    assert_eq!(leo.a, Some(0.5));
    assert_eq!(leo.b, Some(1.0));
    assert_eq!(leo.delta, Some(0.5));
    // A share has a difference in points but no relative one.
    assert_eq!(leo.delta_pct, None);
    // LEO mean wait: in a, object 1 has gaps of 90 s, 290 s and
    // DAY_S − 410 s and object 2 one of DAY_S; in b, object 1 has one of
    // DAY_S − 10 s.
    let wait = class("LEO", Metric::MeanWait);
    let wait_a =
        (90f64.powi(2) + 290f64.powi(2) + (DAY_S - 410.0).powi(2) + DAY_S.powi(2)) / (4.0 * DAY_S);
    let wait_b = (DAY_S - 10.0).powi(2) / (2.0 * DAY_S);
    assert!(close(wait.a.expect("a"), wait_a));
    assert!(close(wait.b.expect("b"), wait_b));
    assert!(close(wait.delta.expect("delta"), wait_b - wait_a));
    assert!(close(
        wait.delta_pct.expect("pct"),
        100.0 * (wait_b - wait_a) / wait_a
    ));
    let few = c.row(&Scope::All, Metric::GapOver6h).expect("row");
    assert!(few.a.is_some() && few.b.is_some() && few.delta.is_some());
    // Sensor missing on a side has no pass count there.
    let z = sensor("Z");
    assert_eq!(z.a, None);
    assert_eq!(z.b, Some(1.0));
    assert_eq!(z.delta, None);
    assert_eq!(z.delta_pct, None);
    let sa = sensor("A");
    assert_eq!(sa.a, Some(2.0));
    assert_eq!(sa.b, Some(1.0));
    assert_eq!(sa.delta, Some(-1.0));
    assert_eq!(sa.delta_pct, Some(-50.0));
    let sb = sensor("B");
    assert_eq!((sb.a, sb.b), (Some(2.0), None));
    for r in &c.rows {
        for v in [r.a, r.b, r.delta, r.delta_pct].into_iter().flatten() {
            assert!(v.is_finite(), "{:?} {}", r.scope, r.metric);
        }
        assert_eq!(r.delta.is_some(), r.a.is_some() && r.b.is_some());
    }
    let json = serde_json::to_value(&c).expect("serialize");
    let z = json["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["scope"]["sensor"] == "Z")
        .expect("row");
    assert_eq!(z["metric"], "passes");
    assert!(z["a"].is_null() && z["delta"].is_null() && z["delta_pct"].is_null());
    assert_eq!(z["b"], 1.0);
}

#[test]
fn compare_rows_serialize_scope_and_metric_by_name() {
    let c = compare(&sample(), &sample());
    let json = serde_json::to_value(&c).expect("serialize");
    let rows = json["rows"].as_array().expect("rows");
    assert_eq!(rows[0]["scope"], "all");
    assert_eq!(rows[0]["metric"], "seen_share");
    assert_eq!(rows[8]["scope"]["class"], "GEO");
    assert_eq!(rows[8]["metric"], "seen_share");
    let last = rows.last().expect("a sensor row");
    assert_eq!(last["scope"]["sensor"], "B");
    assert_eq!(last["metric"], "passes");
}

#[test]
fn metrics_know_their_kind_and_direction() {
    assert_eq!(Metric::SeenShare.kind(), Kind::Share);
    assert_eq!(Metric::MeanWait.kind(), Kind::Duration);
    assert_eq!(Metric::Passes.kind(), Kind::Count);
    assert_eq!(Metric::SeenShare.better(), Some(Better::Higher));
    assert_eq!(Metric::VisibleTimeShare.better(), Some(Better::Higher));
    assert_eq!(Metric::MeanWait.better(), Some(Better::Lower));
    assert_eq!(Metric::GapOver1h.better(), Some(Better::Lower));
    assert_eq!(Metric::FewerThanTwoShare.better(), Some(Better::Lower));
    assert_eq!(Metric::Passes.better(), None);
}

#[test]
fn compare_with_zero_has_no_percentage() {
    let a = compute(&run(
        DAY_S,
        vec![object(1, OrbitClass::Leo)],
        vec![sensor("A")],
        Vec::new(),
    ));
    let b = compute(&run(
        DAY_S,
        vec![object(1, OrbitClass::Leo)],
        vec![sensor("A")],
        vec![pass(1, 0, 0.0, 10.0)],
    ));
    let c = compare(&a, &b);
    let wait = c.row(&Scope::All, Metric::MeanWait).expect("row");
    assert_eq!(wait.a, Some(DAY_S / 2.0));
    let passes = c
        .row(&Scope::Sensor("A".into()), Metric::Passes)
        .expect("row");
    assert_eq!(
        (passes.a, passes.b, passes.delta),
        (Some(0.0), Some(1.0), Some(1.0))
    );
    assert_eq!(passes.delta_pct, None);
}

#[test]
fn compare_with_itself_has_zero_deltas() {
    let a = sample();
    let c = compare(&a, &a);
    assert!(c.rows.iter().all(|r| r.delta == Some(0.0)));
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
