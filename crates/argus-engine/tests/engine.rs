//! The event queue, the scenario mapping and whole runs of the engine.

use std::collections::BTreeMap;
use std::path::Path;

use argus_astro::Environment;
use argus_core::id::NoradId;
use argus_core::orbit_class::OrbitClass;
use argus_core::pass::{Pass, SensorIndex};
use argus_core::run::{Rejection, RunData};
use argus_core::scenario::{PopulationFilter, Scenario, SensorKind, SensorSpec, TruthModel};
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km, Seconds};
use argus_core::{Duration, Epoch};
use argus_engine::{
    EngineError, Event, EventQueue, EventSink, RunStats, build, run, run_with_stats, select,
};

fn t0() -> Epoch {
    Epoch::from_gregorian_utc_at_midnight(2026, 11, 30)
}

fn pass(norad: u64, sensor: u16, start: Epoch, end: Epoch) -> Pass {
    Pass {
        norad: NoradId(norad),
        sensor: SensorIndex(sensor),
        start,
        end,
        max_elevation: Deg(30.0),
        t_max_elevation: start,
        min_range: Km(1000.0),
        start_truncated: false,
        end_truncated: false,
    }
}

/// A short description of an event, to compare orders.
fn describe(event: &Event) -> (&'static str, u64, u16) {
    match event {
        Event::WindowStart { .. } => ("window", 0, 0),
        Event::PassStart { norad, sensor, .. } => ("start", norad.0, sensor.0),
        Event::PassEnd { pass } => ("end", pass.norad.0, pass.sensor.0),
    }
}

#[test]
fn event_order_is_total() {
    let t = t0() + 600.0;
    let start = |norad, sensor| Event::PassStart {
        t,
        norad: NoradId(norad),
        sensor: SensorIndex(sensor),
    };
    let end = |norad, sensor| Event::PassEnd {
        pass: pass(norad, sensor, t - Duration::from_seconds(60.0), t),
    };
    let events = [
        start(5, 1),
        end(3, 0),
        Event::WindowStart { t: t0() + 1200.0 },
        start(5, 0),
        Event::WindowStart { t },
        start(2, 9),
        end(1, 4),
        Event::PassStart {
            t: t - Duration::from_seconds(1.0),
            norad: NoradId(9),
            sensor: SensorIndex(9),
        },
    ];
    let mut queue = EventQueue::new();
    for event in events {
        queue.push(event);
    }
    let order: Vec<_> = queue.pop_until(t0() + 1200.0).collect();
    let order: Vec<_> = order.iter().map(describe).collect();
    assert_eq!(
        order,
        [
            ("start", 9, 9),
            ("window", 0, 0),
            ("start", 2, 9),
            ("start", 5, 0),
            ("start", 5, 1),
            ("end", 1, 4),
            ("end", 3, 0),
        ]
    );
    // `pop_until` stops before its time; the rest drains.
    assert_eq!(queue.len(), 1);
    let rest: Vec<_> = queue.drain().collect();
    assert!(matches!(rest[..], [Event::WindowStart { .. }]));
    assert!(queue.is_empty());

    // Equal keys pop in push order.
    let mut queue = EventQueue::new();
    let first = pass(7, 1, t - Duration::from_seconds(10.0), t);
    let second = Pass {
        max_elevation: Deg(60.0),
        ..first
    };
    queue.push(Event::PassEnd { pass: first });
    queue.push(Event::PassEnd { pass: second });
    let popped: Vec<_> = queue.drain().collect();
    assert_eq!(
        popped,
        [
            Event::PassEnd { pass: first },
            Event::PassEnd { pass: second }
        ]
    );
}

#[test]
fn zero_length_pass_starts_before_it_ends() {
    // A grazing pass found as a single instant, at a window edge.
    let t = t0() + 3600.0;
    let grazing = pass(4, 2, t, t);
    let mut queue = EventQueue::new();
    queue.push(Event::PassEnd { pass: grazing });
    queue.push(Event::PassStart {
        t,
        norad: NoradId(4),
        sensor: SensorIndex(2),
    });
    queue.push(Event::WindowStart { t });
    let order: Vec<_> = queue.drain().collect();
    let order: Vec<_> = order.iter().map(describe).collect();
    assert_eq!(order, [("window", 0, 0), ("start", 4, 2), ("end", 4, 2)]);
}

/// An element set of the bundled sample with its NORAD id and mean motion
/// changed, near-circular and at 51.6°.
fn element(base: &sgp4::Elements, norad: u64, rev_per_day: f64) -> sgp4::Elements {
    let mut e = base.clone();
    e.norad_id = norad;
    e.mean_motion = rev_per_day;
    e.eccentricity = 0.001;
    e.inclination = 51.6;
    e
}

#[test]
fn filter_applies_classes_norad_and_limit() {
    let catalog = argus_io::catalog::bundled_sample().unwrap();
    let base = &catalog.elements[0];
    // LEO at about 15 rev/day, GEO at 1.0027 rev/day and 0.05°.
    let mut geo = element(base, 30, 1.002_7);
    geo.inclination = 0.05;
    let elements = vec![
        element(base, 50, 15.0),
        element(base, 10, 15.2),
        geo,
        element(base, 40, 15.1),
        element(base, 20, 14.9),
    ];
    let ids = |filter: &PopulationFilter| -> Vec<u64> {
        select(filter, &elements)
            .iter()
            .map(|(e, _)| e.norad_id)
            .collect()
    };
    // No filter: everything, by NORAD id.
    assert_eq!(ids(&PopulationFilter::default()), [10, 20, 30, 40, 50]);
    let classes = PopulationFilter {
        classes: Some(vec![OrbitClass::Leo]),
        ..PopulationFilter::default()
    };
    assert_eq!(ids(&classes), [10, 20, 40, 50]);
    let geo_only = PopulationFilter {
        classes: Some(vec![OrbitClass::Geo]),
        ..PopulationFilter::default()
    };
    assert_eq!(ids(&geo_only), [30]);
    // Classes, then NORAD ids, then the first N by NORAD id.
    let all = PopulationFilter {
        classes: Some(vec![OrbitClass::Leo]),
        norad: Some(vec![NoradId(20), NoradId(30), NoradId(40), NoradId(50)]),
        limit: Some(2),
    };
    assert_eq!(ids(&all), [20, 40]);
    let limit = PopulationFilter {
        limit: Some(3),
        ..PopulationFilter::default()
    };
    assert_eq!(ids(&limit), [10, 20, 30]);
    // The class is reported with each object.
    let classes: Vec<OrbitClass> = select(&PopulationFilter::default(), &elements)
        .iter()
        .map(|(_, class)| *class)
        .collect();
    assert_eq!(classes[2], OrbitClass::Geo);
    assert_eq!(classes[0], OrbitClass::Leo);
}

// ---------------------------------------------------------------------------
// Whole runs (data-dependent)

fn environment() -> Option<Environment> {
    let (_, files) = argus_io::test_support::data_files()?;
    match Environment::load(&files.de440s, &files.pck, &files.earth_orientation) {
        Ok(env) => Some(env),
        Err(e) => panic!("data files present but failed to load: {e}"),
    }
}

/// `assets/scenarios/baseline.toml` cut to `hours`, with `truth`.
fn baseline(hours: f64, truth: TruthModel) -> Scenario {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/scenarios/baseline.toml");
    let mut scenario =
        argus_io::scenario::load(&path).unwrap_or_else(|e| panic!("baseline scenario: {e}"));
    scenario.duration = Seconds(hours * 3600.0);
    scenario.truth = truth;
    scenario
}

/// Records every event it sees.
#[derive(Default)]
struct Recorder {
    events: Vec<Event>,
}

impl EventSink for Recorder {
    fn on_event(&mut self, event: &Event) {
        self.events.push(event.clone());
    }
}

fn run_scenario(env: &Environment, scenario: &Scenario) -> (RunData, Vec<Event>) {
    let catalog =
        argus_io::catalog::bundled_sample().unwrap_or_else(|e| panic!("bundled sample: {e}"));
    let prepared = build(scenario, &catalog.elements, env).unwrap_or_else(|e| panic!("build: {e}"));
    let windows = prepared.window_count();
    let mut recorder = Recorder::default();
    let data = run(prepared, env, &mut recorder).unwrap_or_else(|e| panic!("run: {e}"));
    let starts = recorder
        .events
        .iter()
        .filter(|e| matches!(e, Event::WindowStart { .. }))
        .count();
    assert_eq!(u64::try_from(starts).ok(), Some(windows), "window_count");
    (data, recorder.events)
}

/// The event time, for checking the stream's order.
fn time(event: &Event) -> Epoch {
    match event {
        Event::WindowStart { t } | Event::PassStart { t, .. } => *t,
        Event::PassEnd { pass } => pass.end,
    }
}

/// Checks the stream: times never decrease, and every pass that did not
/// start truncated ends after a matching `PassStart`.
fn check_stream(data: &RunData, events: &[Event]) {
    assert!(
        events.windows(2).all(|w| time(&w[0]) <= time(&w[1])),
        "event times decrease"
    );
    let mut started: BTreeMap<(NoradId, SensorIndex), Epoch> = BTreeMap::new();
    let mut ends = 0;
    for event in events {
        match event {
            Event::WindowStart { .. } => {}
            Event::PassStart { t, norad, sensor } => {
                assert!(
                    started.insert((*norad, *sensor), *t).is_none(),
                    "two open passes of {norad} over {}",
                    sensor.0
                );
            }
            Event::PassEnd { pass } => {
                ends += 1;
                let start = started.remove(&(pass.norad, pass.sensor));
                assert_eq!(start, Some(pass.start), "{pass:?}");
                assert!(pass.end >= pass.start);
            }
        }
    }
    assert!(started.is_empty(), "passes started but never ended");
    assert_eq!(ends, data.passes.len());
    assert!(
        data.passes
            .windows(2)
            .all(|w| w[0].sort_key() < w[1].sort_key())
    );
    assert!(data.objects.windows(2).all(|w| w[0].norad < w[1].norad));
}

#[test]
fn sample_scenario_runs() {
    let Some(env) = environment() else {
        return;
    };
    let scenario = baseline(6.0, TruthModel::Numerical);
    let (data, events) = run_scenario(&env, &scenario);
    println!(
        "numerical, 6 h: {} passes, {} events",
        data.passes.len(),
        events.len()
    );
    assert_ne!(data.passes.len(), 0);
    assert_eq!(data.start, scenario.start);
    assert_eq!(data.end, scenario.start + 6.0 * 3600.0);
    assert_eq!(data.objects.len(), 100);
    assert_eq!(data.sensors.len(), scenario.sensors.len());
    let windows = events
        .iter()
        .filter(|e| matches!(e, Event::WindowStart { .. }))
        .count();
    assert_eq!(windows, 6);
    check_stream(&data, &events);
}

/// Whether `a` and `b` are the same object over the same sensor and
/// overlap.
fn overlap(a: &Pass, b: &Pass) -> bool {
    a.norad == b.norad && a.sensor == b.sensor && a.start <= b.end && b.start <= a.end
}

#[test]
fn a_partial_last_window_counts() {
    let Some(env) = environment() else {
        return;
    };
    // 2.5 h in 1 h windows: two whole windows and a half one.
    let (_, events) = run_scenario(&env, &baseline(2.5, TruthModel::Sgp4));
    let windows = events
        .iter()
        .filter(|e| matches!(e, Event::WindowStart { .. }))
        .count();
    assert_eq!(windows, 3);
}

#[test]
fn sgp4_truth_runs() {
    let Some(env) = environment() else {
        return;
    };
    let (numerical, _) = run_scenario(&env, &baseline(6.0, TruthModel::Numerical));
    let (sgp4, events) = run_scenario(&env, &baseline(6.0, TruthModel::Sgp4));
    println!(
        "6 h: numerical {} passes, SGP4 {} passes",
        numerical.passes.len(),
        sgp4.passes.len()
    );
    check_stream(&sgp4, &events);
    // The truth differs, so the passes do too, if only slightly.
    assert_ne!(sgp4.passes, numerical.passes);
    #[expect(clippy::cast_precision_loss, reason = "small counts")]
    let (n, s) = (numerical.passes.len() as f64, sgp4.passes.len() as f64);
    assert!(n > 0.0 && (s - n).abs() <= 0.1 * n, "{s} vs {n}");
    for pass in sgp4.passes.iter().filter(|p| p.max_elevation.0 > 20.0) {
        assert!(
            numerical.passes.iter().any(|q| overlap(pass, q)),
            "SGP4 pass without a numerical counterpart: {pass:?}"
        );
    }
}

#[test]
fn run_is_deterministic_across_thread_counts() {
    let Some(env) = environment() else {
        return;
    };
    let scenario = baseline(2.0, TruthModel::Numerical);
    let on = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| run_scenario(&env, &scenario))
    };
    let (one, one_events) = on(1);
    let (four, four_events) = on(4);
    assert_eq!(one, four);
    assert_eq!(one_events, four_events);
}

#[test]
fn run_counts_samples_independent_of_threads() {
    let Some(env) = environment() else {
        return;
    };
    let scenario = baseline(2.0, TruthModel::Numerical);
    let catalog =
        argus_io::catalog::bundled_sample().unwrap_or_else(|e| panic!("bundled sample: {e}"));
    let on = |threads: usize| -> (RunData, RunStats) {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let prepared = build(&scenario, &catalog.elements, &env)
                    .unwrap_or_else(|e| panic!("build: {e}"));
                run_with_stats(prepared, &env, &mut |_: &Event| {})
                    .unwrap_or_else(|e| panic!("run: {e}"))
            })
    };
    let (one, one_stats) = on(1);
    let (four, four_stats) = on(4);
    assert_eq!(one, four);
    assert_eq!(one_stats, four_stats);
    // 100 objects over 2 h: LEO objects alone sample every 20 s.
    assert!(one_stats.samples > 1000, "{one_stats:?}");
    let (plain, _) = run_scenario(&env, &scenario);
    assert_eq!(plain, one);
}

#[test]
fn rejected_elements_become_records() {
    let Some(env) = environment() else {
        return;
    };
    let catalog = argus_io::catalog::bundled_sample().unwrap();
    let mut broken = catalog.elements[1].clone();
    broken.eccentricity = 1.5;
    let elements = vec![catalog.elements[0].clone(), broken];
    let scenario = baseline(1.0, TruthModel::Numerical);
    let prepared = build(&scenario, &elements, &env).unwrap();
    let records = &prepared.objects;
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].rejected, None);
    assert!(
        matches!(records[1].rejected, Some(Rejection::Sgp4(_))),
        "{records:?}"
    );
    assert_eq!(prepared.population.objects().len(), 1);
}

#[test]
fn filter_selecting_nothing_is_an_error() {
    let Some(env) = environment() else {
        return;
    };
    let catalog = argus_io::catalog::bundled_sample().unwrap();
    let mut scenario = baseline(1.0, TruthModel::Numerical);
    scenario.population.norad = Some(vec![NoradId(999_999_999)]);
    let err = build(&scenario, &catalog.elements, &env).unwrap_err();
    assert!(
        matches!(err, EngineError::EmptyPopulation { catalog: 100 }),
        "{err}"
    );
}

#[test]
fn object_re_entering_mid_run_is_marked_rejected() {
    let Some(env) = environment() else {
        return;
    };
    let catalog = argus_io::catalog::bundled_sample().unwrap();
    // About 150 km up with heavy drag, elements at the run start: SGP4
    // accepts it there, and the numerical truth brings it below 100 km
    // within the run.
    let mut decaying = element(&catalog.elements[0], 7, 16.4);
    decaying.drag_term = 0.05;
    decaying.datetime = sgp4::chrono::NaiveDate::from_ymd_opt(2026, 11, 30)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .unwrap();
    let elements = vec![decaying, catalog.elements[0].clone()];
    let scenario = baseline(6.0, TruthModel::Numerical);
    let prepared = build(&scenario, &elements, &env).unwrap();
    assert_eq!(prepared.objects[0].norad, NoradId(7));
    assert_eq!(prepared.objects[0].rejected, None, "rejected at the start");
    let data = run(prepared, &env, &mut |_: &Event| {}).unwrap();
    let reason = &data.objects[0].rejected;
    println!("NORAD 7: {reason:?}");
    assert!(
        matches!(reason, Some(Rejection::Reentered { .. })),
        "{reason:?}"
    );
    assert_eq!(data.objects[1].rejected, None);
}

/// Radars every 12° of latitude and longitude with a -5° mask and no range
/// limit: something sees any object above about 100 km at every moment.
fn global_grid() -> Vec<SensorSpec> {
    let mut sensors = Vec::new();
    for i in 0..15 {
        for j in 0..30 {
            sensors.push(SensorSpec {
                id: SensorId(format!("g{i:02}-{j:02}")),
                kind: SensorKind::Radar,
                latitude: Deg(-84.0 + 12.0 * f64::from(i)),
                longitude: Deg(-180.0 + 12.0 * f64::from(j)),
                altitude: Km(0.0),
                min_elevation: Deg(-5.0),
                max_range: None,
                azimuth: None,
                elevation: None,
                sun_elevation_max: None,
                source: None,
            });
        }
    }
    sensors
}

#[test]
fn pass_open_at_rejection_reaches_the_run_files() {
    let Some(env) = environment() else {
        return;
    };
    let catalog = argus_io::catalog::bundled_sample().unwrap();
    // As in `object_re_entering_mid_run_is_marked_rejected`, over a network
    // that sees it the whole time, so a pass is open when it drops out.
    let mut decaying = element(&catalog.elements[0], 7, 16.4);
    decaying.drag_term = 0.05;
    decaying.datetime = sgp4::chrono::NaiveDate::from_ymd_opt(2026, 11, 30)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .unwrap();
    let mut scenario = baseline(6.0, TruthModel::Numerical);
    scenario.sensors = global_grid();
    scenario.sha256 = argus_io::scenario::canonical_sha256(&scenario).unwrap();
    let prepared = build(&scenario, &[decaying], &env).unwrap();
    let data = run(prepared, &env, &mut |_: &Event| {}).unwrap();
    let reason = data.objects[0].rejected.clone().unwrap();
    let Rejection::Reentered { at: rejected_at } = reason else {
        panic!("not a re-entry: {reason:?}");
    };
    let last = data
        .passes
        .iter()
        .filter(|p| p.norad == NoradId(7))
        .max_by_key(|p| p.end)
        .unwrap();
    println!("{reason}\n{last:?}");
    assert!(last.end_truncated, "{last:?}");
    // Closed at the last sample above 100 km, one 20 s LEO step before the
    // sample that found it below.
    assert_eq!(last.end + 20.0, rejected_at, "{last:?}");

    // Through the run files: the reason in objects.parquet, the closed
    // pass in passes.parquet.
    let info = argus_io::run::RunInfo {
        argus_version: "test".to_owned(),
        scenario,
        catalog_file: "sample".to_owned(),
        catalog_sha256: "00".repeat(32),
        data_files: Vec::new(),
    };
    let timings = argus_io::run::Timings {
        wall_s: 0.0,
        threads: 1,
        cpu: None,
        os: "test".to_owned(),
    };
    let dir = tempfile::tempdir().unwrap();
    argus_io::run::write_run(dir.path(), &info, &data, &timings).unwrap();
    let (_, read) = argus_io::run::read_run(dir.path()).unwrap();
    assert_eq!(read.objects[0].rejected, Some(reason));
    assert!(read.passes.contains(last), "{last:?} not in passes.parquet");
}
