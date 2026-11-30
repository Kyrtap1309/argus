//! Lockstep population propagation and the visibility kernel.

mod common;

use std::path::Path;

use argus_astro::numerical::{Dop853, ForceModel, NumericalPropagator};
use argus_astro::{AstroError, Sgp4, Site};
use argus_astro::{
    Environment, Population, SiteGeometry, WindowStats, step_for_mean_motion, step_window,
};
use argus_core::Epoch;
use argus_core::frame::Gcrf;
use argus_core::state::State;
use argus_core::units::{Deg, Km, Seconds};
use nalgebra::Vector3;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestRunner};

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
    Site {
        name: name.to_owned(),
        latitude: Deg(lat),
        longitude: Deg(lon),
        altitude: Km(alt),
    }
}

fn sites(env: &Environment) -> Vec<SiteGeometry> {
    [
        site("Kiruna", 67.857, 20.964, 0.4),
        site("Canberra", -35.402, 148.982, 0.69),
        site("Svalbard", 78.23, 15.39, 0.5),
        site("Hawaii", 20.71, -156.26, 3.05),
    ]
    .iter()
    .map(|s| SiteGeometry::new(env, s, Deg(10.0), Km(45_000.0)).unwrap_or_else(|e| panic!("{e}")))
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
    let dcm = env.gcrf_to_itrf_dcm(epoch).unwrap();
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
                let r_itrf = along(&geometry.position_itrf_km, &dir, radius);
                let target = State::<Gcrf>::new(epoch, dcm.transpose() * r_itrf, Vector3::zeros());
                let look = env.look(&s, &target).unwrap();
                prop_assume!((look.elevation.0 - min_el).abs() > 1e-3);
                prop_assume!((look.range.0 - max_range).abs() > 1e-6);
                let want = look.elevation.0 >= min_el && look.range.0 <= max_range;
                if want {
                    seen.set(seen.get() + 1);
                }
                prop_assert_eq!(geometry.sees(&r_itrf), want, "look {:?}", look);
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

    let pop = Population::from_elements(&env, &elements, start());
    println!("rejected: {:?}", pop.rejected);
    assert_eq!(pop.rejected.len(), 1);
    assert_eq!(pop.rejected[0].0.0, 99_999);
    assert_eq!(pop.objects.len(), 100);
    assert!(pop.objects.iter().all(|o| o.state.epoch == start()));
}

#[test]
fn step_policy_by_mean_motion() {
    assert_eq!(step_for_mean_motion(15.0), Seconds(20.0));
    assert_eq!(step_for_mean_motion(2.0), Seconds(120.0));
    assert_eq!(step_for_mean_motion(1.0027), Seconds(600.0));
    assert_eq!(step_for_mean_motion(0.5), Seconds(600.0));
}

/// Runs one 1 h window over the sample catalog on a pool of `threads`.
fn run_window(env: &Environment, threads: usize) -> (WindowStats, Population) {
    let t0 = start();
    let t1 = t0 + 3600.0;
    let mut pop = Population::from_elements(env, &sample_elements(), t0);
    let sites = sites(env);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap_or_else(|e| panic!("thread pool: {e}"));
    let stats = pool
        .install(|| step_window(env, &truth(), &mut pop, t0, t1, &sites))
        .unwrap_or_else(|e| panic!("window: {e}"));
    (stats, pop)
}

#[test]
fn window_is_deterministic_across_thread_counts() {
    let Some(env) = common::environment() else {
        return;
    };
    let (stats_1, pop_1) = run_window(&env, 1);
    let (stats_4, pop_4) = run_window(&env, 4);
    println!("1 thread: {stats_1:?}; 4 threads: {stats_4:?}");
    assert_eq!(stats_1, stats_4);
    assert!(stats_1.visible > 0);
    assert_eq!(pop_1.rejected, pop_4.rejected);
    assert_eq!(pop_1.objects.len(), pop_4.objects.len());
    let t1 = start() + 3600.0;
    for (a, b) in pop_1.objects.iter().zip(&pop_4.objects) {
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
    let sites = sites(&env);
    let elements = sample_elements();

    let mut whole = Population::from_elements(&env, &elements, t0);
    let one = step_window(&env, &truth(), &mut whole, t0, t1, &sites).unwrap();

    let mut halves = Population::from_elements(&env, &elements, t0);
    let first = step_window(&env, &truth(), &mut halves, t0, mid, &sites).unwrap();
    let second = step_window(&env, &truth(), &mut halves, mid, t1, &sites).unwrap();

    // 70 LEO objects at 20 s, 14 MEO at 120 s and 16 GEO at 600 s.
    assert_eq!(one.samples, 70 * 180 + 14 * 30 + 16 * 6);
    assert_eq!(first.samples + second.samples, one.samples);
    println!("whole {one:?}; halves {first:?} + {second:?}");
    let drift = one.visible.abs_diff(first.visible + second.visible);
    assert!(drift <= 2, "visible counts differ by {drift}");
}

#[test]
fn failing_objects_move_to_rejected_in_order() {
    let Some(env) = common::environment() else {
        return;
    };
    let t0 = start();
    let t1 = t0 + 3600.0;
    let mut pop = Population::from_elements(&env, &sample_elements(), t0);
    let (first, second) = (pop.objects[10].norad, pop.objects[40].norad);
    pop.objects[10].step = Seconds(0.0);
    pop.objects[40].step = Seconds(f64::NAN);

    let stats = step_window(&env, &truth(), &mut pop, t0, t1, &sites(&env)).unwrap();
    println!("rejected: {:?}", pop.rejected);
    let rejected: Vec<_> = pop.rejected.iter().map(|(norad, _)| *norad).collect();
    assert_eq!(rejected, [first, second]);
    assert!(pop.rejected.iter().all(|(_, why)| why.contains("step")));
    assert_eq!(pop.objects.len(), 98);
    assert!(pop.objects.iter().all(|o| o.state.epoch == t1));
    assert!(stats.samples > 0 && stats.visible > 0);
}

#[test]
fn re_entering_object_is_rejected() {
    let Some(env) = common::environment() else {
        return;
    };
    let t0 = start();
    let mut pop = Population::from_elements(&env, &sample_elements(), t0);
    let norad = pop.objects[0].norad;
    // 150 km up and falling at 1 km/s: below 100 km within a minute.
    pop.objects[0].state = State::new(
        t0,
        Vector3::new(6378.137 + 150.0, 0.0, 0.0),
        Vector3::new(-1.0, 7.8, 0.0),
    );

    step_window(&env, &truth(), &mut pop, t0, t0 + 3600.0, &sites(&env)).unwrap();
    assert_eq!(pop.rejected.len(), 1, "{:?}", pop.rejected);
    assert_eq!(pop.rejected[0].0, norad);
    assert!(
        pop.rejected[0].1.contains("re-entered"),
        "{:?}",
        pop.rejected
    );
}

#[test]
fn invalid_force_model_is_an_error_and_leaves_population_unchanged() {
    let Some(env) = common::environment() else {
        return;
    };
    let t0 = start();
    let mut pop = Population::from_elements(&env, &sample_elements(), t0);
    let before = pop.clone();
    let invalid = NumericalPropagator {
        model: ForceModel {
            zonal_degree: 1,
            ..ForceModel::truth()
        },
        integrator: Dop853::default(),
    };

    let err = step_window(&env, &invalid, &mut pop, t0, t0 + 3600.0, &sites(&env)).unwrap_err();
    println!("{err}");
    assert!(matches!(err, AstroError::Integration { .. }));
    assert_eq!(pop.objects, before.objects);
    assert_eq!(pop.rejected, before.rejected);
}

#[test]
fn invalid_integrator_is_an_error_and_leaves_population_unchanged() {
    let Some(env) = common::environment() else {
        return;
    };
    let t0 = start();
    let mut pop = Population::from_elements(&env, &sample_elements(), t0);
    let before = pop.clone();
    let invalid = NumericalPropagator {
        model: ForceModel::truth(),
        integrator: Dop853 {
            rtol: -1.0,
            ..Dop853::default()
        },
    };

    let err = step_window(&env, &invalid, &mut pop, t0, t0 + 3600.0, &sites(&env)).unwrap_err();
    println!("{err}");
    assert!(err.to_string().contains("rtol"), "{err}");
    assert_eq!(pop.objects, before.objects);
    assert_eq!(pop.rejected, before.rejected);
}
