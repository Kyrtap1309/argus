//! Lockstep population propagation and the visibility kernel.

mod common;
#[path = "common/radar.rs"]
mod radar;

use std::path::Path;

use argus_astro::numerical::{Body, Dop853, NumericalPropagator};
use argus_astro::{AstroError, Sgp4, Site};
use argus_astro::{
    EngineConfig, Environment, PopObject, Population, SampleSteps, SiteGeometry, WindowOutput,
};
use argus_core::frame::Gcrf;
use argus_core::id::NoradId;
use argus_core::position::Position;
use argus_core::run::Rejection;
use argus_core::state::State;
use argus_core::units::{Deg, Km, Seconds};
use argus_core::{Duration, Epoch};
use nalgebra::Vector3;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestRunner};
use radar::TestRadar;

fn sample_elements() -> Vec<sgp4::Elements> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog/celestrak-sample.json");
    argus_io::catalog::load(&path)
        .unwrap_or_else(|e| panic!("sample catalog: {e}"))
        .elements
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

fn site(name: &str, lat: f64, lon: f64, alt: f64) -> Site {
    Site::new(name.to_owned(), Deg(lat), Deg(lon), Km(alt)).unwrap_or_else(|e| panic!("{e}"))
}

fn sites(env: &Environment) -> Vec<TestRadar> {
    [
        site("Kiruna", 67.857, 20.964, 0.4),
        site("Canberra", -35.402, 148.982, 0.69),
        site("Svalbard", 78.23, 15.39, 0.5),
        site("Hawaii", 20.71, -156.26, 3.05),
    ]
    .iter()
    .map(|s| {
        let geometry =
            SiteGeometry::new(env, s, Deg(10.0), Km(45_000.0)).unwrap_or_else(|e| panic!("{e}"));
        TestRadar::new(s.name(), geometry)
    })
    .collect()
}

fn truth() -> NumericalPropagator<Dop853> {
    NumericalPropagator::truth()
}

/// The unit line-of-sight vector at elevation `el` and azimuth `az`
/// (radians, azimuth from north towards east) in the local frame of `up`.
fn line_of_sight(up: &Vector3<f64>, el: f64, az: f64) -> Vector3<f64> {
    let east = Vector3::z().cross(up).normalize();
    let north = up.cross(&east);
    el.cos() * (az.cos() * north + az.sin() * east) + el.sin() * up
}

/// The point at geocentric radius `radius` along `dir` from `site`.
fn along(site: &Vector3<f64>, dir: &Vector3<f64>, radius: f64) -> Vector3<f64> {
    let b = site.dot(dir);
    let t = -b + (b * b - site.norm_squared() + radius * radius).sqrt();
    site + t * dir
}

#[test]
fn kernel_agrees_with_anise_look() {
    let Some(env) = common::environment() else {
        return;
    };
    let epoch = Epoch::from_gregorian_utc_at_midnight(2024, 1, 1);
    let to_itrf = env.gcrf_to_itrf(epoch).unwrap();
    // Targets are LEO or GEO points placed by their direction from the site:
    // half at any elevation, half within 0.5 deg of the mask, where a wrong
    // "up" (for example geocentric instead of geodetic) would show.
    let strategy = (
        (-85.0..85.0_f64, -180.0..180.0_f64, 0.0..3.0_f64),
        prop_oneof![6600.0..8000.0_f64, 42_000.0..42_300.0_f64],
        (prop_oneof![-30.0..90.0_f64, -0.5..0.5_f64], 0.0..360.0_f64),
        (-5.0..40.0_f64, 500.0..50_000.0_f64),
    );
    let mut runner = TestRunner::new(Config {
        failure_persistence: None,
        // Fixed, so a CI failure can be replayed.
        rng_seed: RngSeed::Fixed(42),
        ..Config::with_cases(200)
    });
    let seen = std::cell::Cell::new(0_u32);
    runner
        .run(
            &strategy,
            |((lat, lon, alt), radius, (el_or_offset, az), (min_el, max_range))| {
                let s = site("random", lat, lon, alt);
                let geometry = SiteGeometry::new(&env, &s, Deg(min_el), Km(max_range)).unwrap();
                let el = if el_or_offset.abs() < 0.5 {
                    (min_el + el_or_offset).min(90.0)
                } else {
                    el_or_offset
                };
                let dir = line_of_sight(&geometry.up, el.to_radians(), az.to_radians());
                let r_itrf = along(&geometry.position.km, &dir, radius);
                let r_gcrf = to_itrf.matrix().transpose() * r_itrf;
                let target = State::<Gcrf>::new(epoch, r_gcrf, Vector3::zeros());
                let look = env.look(&s, &target).unwrap();
                prop_assume!((look.elevation.0 - min_el).abs() > 1e-3);
                prop_assume!((look.range.0 - max_range).abs() > 1e-6);
                let want = look.elevation.0 >= min_el && look.range.0 <= max_range;
                if want {
                    seen.set(seen.get() + 1);
                }
                prop_assert_eq!(
                    geometry.sees(&Position::new(r_itrf)),
                    want,
                    "look {:?}",
                    look
                );
                Ok(())
            },
        )
        .unwrap();
    println!("{} of 200 targets visible", seen.get());
    assert!(seen.get() > 20);
}

#[test]
fn rejected_elements_are_counted_not_fatal() {
    let Some(env) = common::environment() else {
        return;
    };
    let mut elements = sample_elements();
    let mut bad = elements[0].clone();
    bad.norad_id = 99_999;
    bad.eccentricity = 0.99999;
    elements.push(bad);

    let pop = Population::from_elements(&env, &elements, start(), &SampleSteps::default());
    println!("rejected: {:?}", pop.rejected());
    assert_eq!(pop.rejected().len(), 1);
    assert_eq!(pop.rejected()[0].0.0, 99_999);
    assert!(
        matches!(pop.rejected()[0].1, Rejection::Sgp4(_)),
        "{:?}",
        pop.rejected()
    );
    assert_eq!(pop.objects().len(), 100);
    assert!(pop.objects().iter().all(|o| o.state.epoch == start()));
}

#[test]
fn step_policy_by_mean_motion() {
    let steps = SampleSteps::default();
    assert_eq!(steps.for_mean_motion(15.0), Seconds(20.0));
    assert_eq!(steps.for_mean_motion(2.0), Seconds(120.0));
    assert_eq!(steps.for_mean_motion(1.0027), Seconds(600.0));
    assert_eq!(steps.for_mean_motion(0.5), Seconds(600.0));
    let custom = SampleSteps {
        leo: Seconds(10.0),
        meo: Seconds(60.0),
        geo: Seconds(300.0),
    };
    assert_eq!(custom.for_mean_motion(15.0), Seconds(10.0));
    assert_eq!(custom.for_mean_motion(2.0), Seconds(60.0));
    assert_eq!(custom.for_mean_motion(0.5), Seconds(300.0));
}

/// `from_elements` with the default steps.
fn population(env: &Environment, t0: Epoch) -> Population {
    Population::from_elements(env, &sample_elements(), t0, &SampleSteps::default())
}

/// One window with the default engine configuration.
fn advance(env: &Environment, pop: &mut Population, t1: Epoch) -> Result<WindowOutput, AstroError> {
    pop.advance(env, &truth(), t1, &sites(env), &EngineConfig::default())
}

/// Runs one 1 h window over the sample catalog on a pool of `threads`.
fn run_window(env: &Environment, threads: usize) -> (WindowOutput, Population) {
    let t0 = start();
    let t1 = t0 + 3600.0;
    let mut pop = population(env, t0);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap_or_else(|e| panic!("thread pool: {e}"));
    let out = pool
        .install(|| advance(env, &mut pop, t1))
        .unwrap_or_else(|e| panic!("window: {e}"));
    (out, pop)
}

#[test]
fn window_is_deterministic_across_thread_counts() {
    let Some(env) = common::environment() else {
        return;
    };
    let (out_1, pop_1) = run_window(&env, 1);
    let (out_4, pop_4) = run_window(&env, 4);
    println!("1 thread: {:?}; 4 threads: {:?}", out_1.stats, out_4.stats);
    assert_eq!(out_1, out_4);
    assert_ne!(out_1.closed.len(), 0);
    assert_ne!(out_1.started.len(), 0);
    assert_eq!(pop_1.rejected(), pop_4.rejected());
    assert_eq!(pop_1.objects().len(), pop_4.objects().len());
    let t1 = start() + 3600.0;
    for (a, b) in pop_1.objects().iter().zip(pop_4.objects()) {
        assert_eq!(a.norad, b.norad);
        assert_eq!(a.state.epoch, t1);
        let bits = |s: &State<Gcrf>| s.to_vector6().map(f64::to_bits);
        assert_eq!(bits(&a.state), bits(&b.state), "NORAD {}", a.norad.0);
    }
}

#[test]
fn windows_chain_without_double_counting() {
    let Some(env) = common::environment() else {
        return;
    };
    let t0 = start();
    let (mid, t1) = (t0 + 1800.0, t0 + 3600.0);

    let mut whole = population(&env, t0);
    let one = advance(&env, &mut whole, t1).unwrap();
    let one_end = whole.finish(t1);

    let mut halves = population(&env, t0);
    let first = advance(&env, &mut halves, mid).unwrap();
    let second = advance(&env, &mut halves, t1).unwrap();
    let halves_end = halves.finish(t1);

    // 70 LEO objects at 20 s, 14 MEO at 120 s and 16 GEO at 600 s.
    assert_eq!(one.stats.samples, 70 * 180 + 14 * 30 + 16 * 6);
    assert_eq!(
        first.stats.samples + second.stats.samples,
        one.stats.samples
    );
    println!(
        "whole {:?}; halves {:?} + {:?}",
        one.stats, first.stats, second.stats
    );
    // Every pass is found once, whichever way the hour is cut.
    let count = |closed: usize, open: usize| closed + open;
    assert_eq!(
        count(one.closed.len(), one_end.len()),
        count(first.closed.len() + second.closed.len(), halves_end.len())
    );
    assert_eq!(
        one.started.len(),
        first.started.len() + second.started.len()
    );
}

#[test]
fn re_entering_objects_move_to_rejected_in_order() {
    let Some(env) = common::environment() else {
        return;
    };
    let t0 = start();
    let t1 = t0 + 3600.0;
    let mut objects = population(&env, t0).objects().to_vec();
    let (first, second) = (objects[10].norad, objects[40].norad);
    // 150 km up and falling at 1 km/s: below 100 km within a minute.
    for k in [10, 40] {
        objects[k].state = State::new(
            t0,
            Vector3::new(6378.137 + 150.0, 0.0, 0.0),
            Vector3::new(-1.0, 7.8, 0.0),
        );
    }
    let mut pop = Population::new(t0, objects).unwrap();

    let out = advance(&env, &mut pop, t1).unwrap();
    println!("rejected: {:?}", pop.rejected());
    assert_eq!(out.rejected, pop.rejected());
    let rejected: Vec<_> = pop.rejected().iter().map(|(norad, _)| *norad).collect();
    assert_eq!(rejected, [first, second]);
    assert!(
        pop.rejected()
            .iter()
            .all(|(_, why)| matches!(why, Rejection::Reentered { .. }))
    );
    assert_eq!(pop.objects().len(), 98);
    assert_eq!(pop.epoch(), t1);
    assert!(pop.objects().iter().all(|o| o.state.epoch == t1));
    assert!(out.stats.samples > 0 && !out.closed.is_empty());
}

#[test]
fn population_rejects_bad_steps_and_mixed_epochs() {
    let t0 = Epoch::from_gregorian_utc_at_midnight(2026, 12, 1);
    let object = |step: f64, epoch: Epoch| PopObject {
        norad: NoradId(1),
        state: State::new(
            epoch,
            Vector3::new(7000.0, 0.0, 0.0),
            Vector3::new(0.0, 7.5, 0.0),
        ),
        body: Body::from_bstar(0.0),
        step: Seconds(step),
        next_step_s: None,
    };
    assert!(Population::new(t0, vec![object(20.0, t0)]).is_ok());
    for bad in [
        object(0.0, t0),
        object(f64::NAN, t0),
        object(2.0 * 86_400.0, t0),
        object(20.0, t0 + 1.0),
    ] {
        let err = Population::new(t0, vec![bad]).unwrap_err();
        assert!(matches!(err, AstroError::InvalidInput { .. }), "{err:?}");
    }
}

#[test]
fn window_before_the_epoch_is_an_error_and_leaves_population_unchanged() {
    let Some(env) = common::environment() else {
        return;
    };
    let t0 = start();
    let mut pop = population(&env, t0);
    let before = pop.clone();

    let err = advance(&env, &mut pop, t0 - Duration::from_seconds(60.0)).unwrap_err();
    assert!(matches!(err, AstroError::InvalidInput { .. }), "{err:?}");
    assert_eq!(pop.epoch(), before.epoch());
    assert_eq!(pop.objects(), before.objects());
    assert_eq!(pop.rejected(), before.rejected());
}

#[test]
fn sgp4_truth_samples_sgp4_in_gcrf() {
    let Some(env) = common::environment() else {
        return;
    };
    let t0 = start();
    let t1 = t0 + 3600.0;
    let elements = sample_elements();
    let mut pop = population(&env, t0);
    let out = pop
        .advance_sgp4(&env, t1, &sites(&env), &EngineConfig::default())
        .unwrap();
    assert_ne!(out.closed.len(), 0);
    assert_eq!(out.stats.samples, 70 * 180 + 14 * 30 + 16 * 6);
    // Every surviving object ends on its SGP4 state at t1, in GCRF.
    let to_gcrf = env.teme_to_gcrf(t1).unwrap();
    for object in pop.objects() {
        let e = elements
            .iter()
            .find(|e| e.norad_id == object.norad.0)
            .unwrap();
        let teme = Sgp4::new(e).unwrap().state_at(t1).unwrap();
        let expected = to_gcrf.matrix() * teme.position_km;
        assert_eq!(object.state.epoch, t1);
        assert!(
            (object.state.position_km - expected).norm() < 1e-9,
            "NORAD {}",
            object.norad.0
        );
        // The velocity is rotated with the same matrix, not left in TEME.
        let expected_v = to_gcrf.matrix() * teme.velocity_km_s;
        assert!(
            (object.state.velocity_km_s - expected_v).norm() < 1e-12,
            "NORAD {}",
            object.norad.0
        );
        // And it agrees with ANISE's full TEME→GCRF state transform, whose
        // frame-rate terms are far below a mm/s.
        let anise: State<Gcrf> = env.transform(&teme).unwrap();
        assert!(
            (object.state.velocity_km_s - anise.velocity_km_s).norm() < 1e-6,
            "NORAD {}: {} km/s",
            object.norad.0,
            (object.state.velocity_km_s - anise.velocity_km_s).norm()
        );
    }
}

#[test]
fn sgp4_truth_needs_elements() {
    let Some(env) = common::environment() else {
        return;
    };
    let t0 = start();
    let objects = population(&env, t0).objects().to_vec();
    let mut pop = Population::new(t0, objects).unwrap();
    let err = pop
        .advance_sgp4(&env, t0 + 3600.0, &sites(&env), &EngineConfig::default())
        .unwrap_err();
    assert!(matches!(err, AstroError::InvalidInput { .. }), "{err}");
    assert_eq!(pop.epoch(), t0);
}
