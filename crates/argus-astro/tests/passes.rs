//! Pass finding: interpolation, boundary refinement, the peak search and
//! passes that span windows.

mod common;
#[path = "common/radar.rs"]
mod radar;

use std::path::Path;

use argus_astro::numerical::{Body, Dop853, EnvTable, NumericalPropagator};
use argus_astro::passes::{earth_rotation, hermite, rotation_pole};
use argus_astro::{
    AstroError, EngineConfig, Environment, PopObject, Population, SampleSteps, Sgp4, Site,
    SiteGeometry,
};
use argus_core::Epoch;
use argus_core::frame::{Gcrf, Itrf};
use argus_core::id::NoradId;
use argus_core::pass::{Pass, SensorIndex};
use argus_core::position::{Position, Rotation};
use argus_core::state::State;
use argus_core::units::{Deg, Km, Seconds};
use nalgebra::{Matrix3, Vector3};
use radar::TestRadar;

const MU: f64 = 398_600.441_8;

fn sample_elements() -> Vec<sgp4::Elements> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog/celestrak-sample.json");
    argus_io::catalog::load(&path)
        .unwrap_or_else(|e| panic!("sample catalog: {e}"))
        .elements
}

/// The first 20 LEO objects (above 11.25 rev/day) of the sample catalog.
fn leo_elements() -> Vec<sgp4::Elements> {
    sample_elements()
        .into_iter()
        .filter(|e| e.mean_motion > 11.25)
        .take(20)
        .collect()
}

/// The ISS element epoch: every sample object is within a few days of it.
fn start() -> Epoch {
    let elements = sample_elements();
    let Some(iss) = elements.iter().find(|e| e.norad_id == 25544) else {
        panic!("ISS missing from the sample catalog");
    };
    Sgp4::new(iss)
        .unwrap_or_else(|e| panic!("ISS elements: {e}"))
        .epoch()
}

/// The first five sites of the test network (`xtask` `bench_gate::SITES`,
/// Task 7's `test.toml`): sea level, 10° mask, 6 000 km range.
fn test_network(env: &Environment) -> Vec<TestRadar> {
    [
        (35.0, -180.0),
        (-35.0, -162.0),
        (35.0, -144.0),
        (-35.0, -126.0),
        (35.0, -108.0),
    ]
    .iter()
    .enumerate()
    .map(|(k, &(lat, lon))| {
        let name = format!("test-{k:02}");
        let site =
            Site::new(name.clone(), Deg(lat), Deg(lon), Km(0.0)).unwrap_or_else(|e| panic!("{e}"));
        let geometry =
            SiteGeometry::new(env, &site, Deg(10.0), Km(6_000.0)).unwrap_or_else(|e| panic!("{e}"));
        TestRadar::new(&name, geometry)
    })
    .collect()
}

/// Runs `pop` from its epoch for `hours` in windows of `config.window`, and
/// returns every pass (sorted) and the rejections.
fn run(
    env: &Environment,
    mut pop: Population,
    hours: f64,
    config: &EngineConfig,
    sensors: &[TestRadar],
) -> (Vec<Pass>, Vec<(NoradId, String)>) {
    let truth = NumericalPropagator::truth();
    let end = pop.epoch() + hours * 3600.0;
    let mut passes = Vec::new();
    let mut rejected = Vec::new();
    let mut t0 = pop.epoch();
    while t0 < end {
        let t1 = (t0 + config.window.0).min(end);
        let out = pop
            .advance(env, &truth, t1, sensors, config)
            .unwrap_or_else(|e| panic!("window {t0}: {e}"));
        assert_eq!(out.stats.passes_closed, out.closed.len() as u64);
        assert!(out.closed.is_sorted_by_key(Pass::sort_key));
        passes.extend(out.closed);
        rejected.extend(out.rejected);
        t0 = t1;
    }
    passes.extend(pop.finish(end));
    passes.sort_by_key(Pass::sort_key);
    (passes, rejected)
}

/// The scenario of the boundary tests: 20 LEO objects, five sites, 6 h.
fn leo_scenario(env: &Environment, config: &EngineConfig) -> Vec<Pass> {
    let pop = Population::from_elements(env, &leo_elements(), start(), &config.steps);
    assert_eq!(pop.objects().len(), 20, "rejected: {:?}", pop.rejected());
    run(env, pop, 6.0, config, &test_network(env)).0
}

fn seconds(a: Epoch, b: Epoch) -> f64 {
    (a - b).to_seconds()
}

/// The pass of `reference` with the same object and sensor that overlaps
/// `pass`, if any.
fn counterpart<'a>(pass: &Pass, reference: &'a [Pass]) -> Option<&'a Pass> {
    reference.iter().find(|r| {
        r.norad == pass.norad
            && r.sensor == pass.sensor
            && r.start <= pass.end
            && pass.start <= r.end
    })
}

/// The rotation angle between two rotations (rad).
fn angle_between(a: &Matrix3<f64>, b: &Matrix3<f64>) -> f64 {
    let d = a * b.transpose();
    let axis = Vector3::new(
        d[(2, 1)] - d[(1, 2)],
        d[(0, 2)] - d[(2, 0)],
        d[(1, 0)] - d[(0, 1)],
    );
    (axis.norm() / 2.0).asin()
}

#[test]
fn rotation_interpolation_matches_anise() {
    let Some(env) = common::environment() else {
        return;
    };
    let a = Epoch::from_gregorian_utc_at_midnight(2026, 12, 1);
    let at_a: Rotation<Gcrf, Itrf> = env.gcrf_to_itrf(a).unwrap();
    // The pole from the window's end rotation, as `Population::advance`
    // takes it: polar motion tilts it by about 1.7e-6 rad from ITRF z.
    let pole = rotation_pole(&at_a, &env.gcrf_to_itrf(a + 3600.0).unwrap());
    println!("pole {pole:?}");
    for dt in [300.0, 600.0] {
        let interpolated = earth_rotation(&at_a, &pole, Seconds(dt));
        let exact = env.gcrf_to_itrf(a + dt).unwrap();
        let angle = angle_between(interpolated.matrix(), exact.matrix());
        println!("{dt} s: {angle:e} rad");
        assert!(angle < 1e-8, "{dt} s: {angle:e} rad");
        // A wrong sign would be off by twice the rotation angle.
        let unrotated = angle_between(at_a.matrix(), exact.matrix());
        assert!(unrotated > 1e-3, "{unrotated}");
    }
}

/// A circular orbit of radius `r` (km) inclined by `inc` (rad), at `epoch`.
fn circular(epoch: Epoch, r: f64, inc: f64) -> State<Gcrf> {
    let v = (MU / r).sqrt();
    State::new(
        epoch,
        Vector3::new(r, 0.0, 0.0),
        Vector3::new(0.0, v * inc.cos(), v * inc.sin()),
    )
}

/// The largest position error (km) of the Hermite interpolant over one
/// step of `step_s`, against the propagated states at quarter steps.
fn hermite_error(s0: &State<Gcrf>, step_s: f64) -> f64 {
    let table = EnvTable::constant(
        Vector3::z(),
        Vector3::new(1.496e8, 0.0, 0.0),
        Vector3::new(0.0, 3.844e5, 0.0),
    );
    let t0 = s0.epoch;
    let t_out: Vec<Epoch> = [0.25, 0.5, 0.75, 1.0]
        .iter()
        .map(|f| t0 + f * step_s)
        .collect();
    let states = NumericalPropagator::truth()
        .propagate(&table, s0, &Body::from_bstar(1e-4), &t_out)
        .unwrap_or_else(|e| panic!("{e}"));
    let end = states[3];
    states[..3]
        .iter()
        .map(|truth| (hermite(s0, &end, truth.epoch).position_km - truth.position_km).norm())
        .fold(0.0, f64::max)
}

#[test]
fn hermite_error_is_small() {
    let t0 = Epoch::from_gregorian_utc_at_midnight(2026, 12, 1);
    let leo = hermite_error(&circular(t0, 6778.0, 51.6_f64.to_radians()), 20.0);
    let geo = hermite_error(&circular(t0, 42_164.0, 0.05_f64.to_radians()), 600.0);
    println!(
        "LEO 20 s: {:.3e} m; GEO 600 s: {:.3e} m",
        leo * 1e3,
        geo * 1e3
    );
    assert!(leo < 1e-3, "LEO error {leo} km");
    assert!(geo < 1e-2, "GEO error {geo} km");
}

#[test]
fn boundaries_match_a_one_second_reference() {
    let Some(env) = common::environment() else {
        return;
    };
    let one_second = EngineConfig {
        steps: SampleSteps {
            leo: Seconds(1.0),
            meo: Seconds(1.0),
            geo: Seconds(1.0),
        },
        ..EngineConfig::default()
    };
    let passes = leo_scenario(&env, &EngineConfig::default());
    let reference = leo_scenario(&env, &one_second);
    println!(
        "{} passes, {} in the 1 s reference",
        passes.len(),
        reference.len()
    );
    assert!(
        passes.len() >= 10,
        "too few passes to test: {}",
        passes.len()
    );
    // No pass is lost to sampling or to the prunes: every reference pass
    // has a default counterpart with both boundaries within 1 s.
    assert_eq!(passes.len(), reference.len());
    for r in &reference {
        let Some(pass) = counterpart(r, &passes) else {
            panic!("reference pass {r:?} missing from the default passes");
        };
        let (ds, de) = (seconds(pass.start, r.start), seconds(pass.end, r.end));
        assert!(ds.abs() <= 1.0 && de.abs() <= 1.0, "{r:?} vs {pass:?}");
    }
    for pass in &passes {
        let Some(r) = counterpart(pass, &reference) else {
            panic!("no reference pass for {pass:?}");
        };
        let (ds, de) = (seconds(pass.start, r.start), seconds(pass.end, r.end));
        assert!(ds.abs() <= 1.0 && de.abs() <= 1.0, "{pass:?} vs {r:?}");
        assert_eq!(
            (pass.start_truncated, pass.end_truncated),
            (r.start_truncated, r.end_truncated)
        );
        assert!(
            (pass.max_elevation.0 - r.max_elevation.0).abs() < 0.05,
            "{pass:?} vs {r:?}"
        );
        assert!(
            (pass.min_range.0 - r.min_range.0).abs() < 1.0,
            "{pass:?} vs {r:?}"
        );
        assert!(pass.start <= pass.t_max_elevation && pass.t_max_elevation <= pass.end);
    }
}

/// Window independence: the same scenario run in 600 s, 1 800 s, 3 600 s,
/// 7 200 s and 21 600 s (one window for the whole run) windows finds the
/// same passes. The default steps divide every length, and the 6 h scenario
/// is a whole number of each.
#[test]
fn pass_spanning_windows_is_one_pass() {
    let Some(env) = common::environment() else {
        return;
    };
    let hourly = leo_scenario(&env, &EngineConfig::default());
    assert_eq!(EngineConfig::default().window, Seconds(3600.0));
    println!("{} passes", hourly.len());
    // The test means something only if some pass crosses a window edge.
    let t0 = start();
    let crosses = |p: &Pass, window: f64| {
        let (a, b) = (seconds(p.start, t0) / window, seconds(p.end, t0) / window);
        a.floor() < b.floor() && b.fract() > 0.0
    };
    let crossing = hourly.iter().filter(|p| crosses(p, 3600.0)).count();
    println!("{crossing} passes cross an hour edge");
    assert!(crossing > 0, "no pass crosses a window edge");
    // 21 600 s: the whole 6 h scenario in one window.
    for window in [600.0, 1800.0, 7200.0, 21_600.0] {
        let config = EngineConfig {
            window: Seconds(window),
            ..EngineConfig::default()
        };
        let other = leo_scenario(&env, &config);
        assert_eq!(hourly.len(), other.len(), "window {window} s");
        for (a, b) in hourly.iter().zip(&other) {
            assert_eq!(
                (a.norad, a.sensor),
                (b.norad, b.sensor),
                "window {window} s"
            );
            assert_eq!(
                (a.start_truncated, a.end_truncated),
                (b.start_truncated, b.end_truncated),
                "window {window} s: {a:?} vs {b:?}"
            );
            assert!(
                seconds(a.start, b.start).abs() <= 1.0,
                "window {window} s: {a:?} vs {b:?}"
            );
            assert!(
                seconds(a.end, b.end).abs() <= 1.0,
                "window {window} s: {a:?} vs {b:?}"
            );
        }
    }
}

/// A sensor on a sphere of the Earth's equatorial radius, directly below
/// `r_itrf`, with an elevation mask of `mask` degrees and no range limit.
fn sensor_below(r_itrf: &Vector3<f64>, mask: f64) -> TestRadar {
    let up = r_itrf.normalize();
    TestRadar::new(
        "below",
        SiteGeometry {
            position: Position::new(6378.137 * up),
            up,
            sin_min_elevation: mask.to_radians().sin(),
            max_range_km: 1e9,
        },
    )
}

#[test]
fn short_pass_between_samples_is_found() {
    let Some(env) = common::environment() else {
        return;
    };
    let t0 = start();
    let iss: Vec<_> = sample_elements()
        .into_iter()
        .filter(|e| e.norad_id == 25544)
        .collect();
    let steps = SampleSteps::default();
    let pop = Population::from_elements(&env, &iss, t0, &steps);
    assert_eq!(steps.leo, Seconds(20.0));
    // Overhead between the samples at 20 s and 40 s, away from both.
    let tm = t0 + 30.0;
    let table = EnvTable::sample(&env, t0, t0 + 3600.0).unwrap();
    let s = NumericalPropagator::<Dop853>::truth()
        .propagate(
            &table,
            &pop.objects()[0].state,
            &pop.objects()[0].body,
            &[tm],
        )
        .unwrap()[0];
    let r_itrf = env.gcrf_to_itrf(tm).unwrap().matrix() * s.position_km;
    let sensors = [sensor_below(&r_itrf, 85.0)];

    let with = EngineConfig::default();
    assert!(with.peak_search);
    let (found, _) = run(&env, pop.clone(), 1.0, &with, &sensors);
    println!("{found:?}");
    assert_eq!(found.len(), 1);
    let pass = &found[0];
    let duration = seconds(pass.end, pass.start);
    assert!(duration > 0.0 && duration <= 15.0, "{duration} s");
    assert!(pass.start > t0 + 20.0 && pass.end < t0 + 40.0, "{pass:?}");
    assert!(seconds(pass.t_max_elevation, tm).abs() <= 1.0, "{pass:?}");
    assert!(pass.max_elevation.0 > 89.0, "{pass:?}");
    assert!(!pass.start_truncated && !pass.end_truncated);

    let without = EngineConfig {
        peak_search: false,
        ..EngineConfig::default()
    };
    let (missed, _) = run(&env, pop, 1.0, &without, &sensors);
    assert_eq!(missed.len(), 0, "{missed:?}");
}

#[test]
fn rejected_object_closes_its_open_pass() {
    let Some(env) = common::environment() else {
        return;
    };
    let t0 = start();
    // 150 km up, falling at 1 km/s, with a lot of drag: below 100 km
    // within a minute or two.
    let r = Vector3::new(6378.137 + 150.0, 0.0, 0.0);
    let object = PopObject {
        norad: NoradId(99_001),
        state: State::new(t0, r, Vector3::new(-1.0, 7.8, 0.0)),
        body: Body::from_bstar(0.01),
        step: Seconds(20.0),
        next_step_s: None,
    };
    let pop = Population::new(t0, vec![object]).unwrap();
    let r_itrf = env.gcrf_to_itrf(t0).unwrap().matrix() * r;
    let sensors = [sensor_below(&r_itrf, 0.0)];

    let (passes, rejected) = run(&env, pop, 1.0, &EngineConfig::default(), &sensors);
    println!("{passes:?}\n{rejected:?}");
    assert_eq!(rejected.len(), 1);
    assert!(rejected[0].1.contains("re-entered"), "{rejected:?}");
    assert_eq!(passes.len(), 1);
    let pass = &passes[0];
    assert_eq!((pass.norad, pass.sensor), (NoradId(99_001), SensorIndex(0)));
    assert!(pass.start_truncated && pass.end_truncated, "{pass:?}");
    assert_eq!(pass.start, t0);
    assert!(pass.end > t0 && pass.end < t0 + 600.0, "{pass:?}");
    // The pass ends at the last good sample: one 20 s step before the
    // sample that found the object below 100 km.
    let below: Epoch = rejected[0]
        .1
        .rsplit_once(" at ")
        .and_then(|(_, t)| t.parse().ok())
        .unwrap_or_else(|| panic!("no time in {rejected:?}"));
    assert_eq!(pass.end + 20.0, below, "{pass:?}");
}

fn scenario_on(env: &Environment, threads: usize) -> Vec<Pass> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap_or_else(|e| panic!("thread pool: {e}"));
    let config = EngineConfig::default();
    pool.install(|| {
        let pop = Population::from_elements(env, &sample_elements(), start(), &config.steps);
        run(env, pop, 2.0, &config, &test_network(env)).0
    })
}

#[test]
fn passes_are_deterministic_across_thread_counts() {
    let Some(env) = common::environment() else {
        return;
    };
    let one = scenario_on(&env, 1);
    let four = scenario_on(&env, 4);
    println!("{} passes", one.len());
    assert_ne!(one.len(), 0);
    assert_eq!(one, four);
}

#[test]
fn engine_config_rejects_misaligned_window() {
    assert!(EngineConfig::default().validate().is_ok());
    let fine = EngineConfig {
        tolerance: Seconds(1e-3),
        ..EngineConfig::default()
    };
    assert!(fine.validate().is_ok());
    let misaligned = EngineConfig {
        window: Seconds(3590.0),
        ..EngineConfig::default()
    };
    let err = misaligned.validate().unwrap_err();
    assert!(matches!(err, AstroError::InvalidInput { .. }), "{err:?}");
    for bad in [
        // A tolerance longer than the LEO step.
        EngineConfig {
            tolerance: Seconds(SampleSteps::default().leo.0 + 10.0),
            ..EngineConfig::default()
        },
        EngineConfig {
            tolerance: Seconds(0.0),
            ..EngineConfig::default()
        },
        // Below 1 ms: bisection could otherwise stall on the spacing of
        // floating-point times.
        EngineConfig {
            tolerance: Seconds(1e-4),
            ..EngineConfig::default()
        },
        EngineConfig {
            steps: SampleSteps {
                leo: Seconds(-20.0),
                ..SampleSteps::default()
            },
            ..EngineConfig::default()
        },
        EngineConfig {
            window: Seconds(f64::NAN),
            ..EngineConfig::default()
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}

#[test]
fn engine_config_defaults() {
    let config = EngineConfig::default();
    assert_eq!(config.window, Seconds(3600.0));
    assert_eq!(
        config.steps,
        SampleSteps {
            leo: Seconds(20.0),
            meo: Seconds(120.0),
            geo: Seconds(600.0),
        }
    );
    assert_eq!(config.tolerance, Seconds(1.0));
    assert!(config.peak_search);
    assert_eq!(config.steps.for_mean_motion(15.0), Seconds(20.0));
    assert_eq!(config.steps.for_mean_motion(2.0), Seconds(120.0));
    assert_eq!(config.steps.for_mean_motion(1.1), Seconds(600.0));
    assert_eq!(config.steps.for_mean_motion(0.5), Seconds(600.0));
}
