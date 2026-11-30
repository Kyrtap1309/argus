//! Frame transforms and look angles against the downloaded ANISE data.

mod common;

use argus_astro::{AstroError, Site};
use argus_core::Epoch;
use argus_core::frame::{Gcrf, Itrf, Teme};
use argus_core::state::State;
use argus_core::units::{Deg, Km};
use nalgebra::Vector3;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestRunner};

/// Asserts every component of `got` is within `tol_km` of `want` and prints
/// the residuals.
fn assert_close(label: &str, got: Vector3<f64>, want: Vector3<f64>, tol_km: f64) {
    let residual = got - want;
    println!(
        "{label} residual km: dx={:+.6} dy={:+.6} dz={:+.6} |d|={:.6}",
        residual.x,
        residual.y,
        residual.z,
        residual.norm()
    );
    for i in 0..3 {
        assert!(
            residual[i].abs() <= tol_km,
            "{label} axis {i}: got {got:?}, want {want:?}"
        );
    }
}

/// Vallado, *Fundamentals of Astrodynamics and Applications*, Example 3-15
/// (also Vallado et al. 2006, "Revisiting Spacetrack Report #3").
#[test]
#[allow(clippy::unreadable_literal)] // reference values, copied verbatim
fn vallado_teme_to_gcrf_and_itrf() {
    let Some(env) = common::environment() else {
        return;
    };
    let epoch = Epoch::from_gregorian_utc(2004, 4, 6, 7, 51, 28, 386_009_000);
    let teme = State::<Teme>::new(
        epoch,
        Vector3::new(5094.18016210, 6127.64465950, 6380.34453270),
        Vector3::new(-4.746131487, 0.785818041, 5.531931288),
    );

    // Residuals are about 1.6 m (GCRF) and 0.9 m (ITRF), from our EOP
    // snapshot differing from Vallado's; 5 m still catches a dropped
    // nutation or polar-motion term.
    let gcrf: State<Gcrf> = env.transform(&teme).unwrap();
    assert_close(
        "GCRF",
        gcrf.position_km,
        Vector3::new(5102.508958, 6123.011401, 6378.136928),
        0.005,
    );

    let itrf: State<Itrf> = env.transform(&teme).unwrap();
    assert_close(
        "ITRF",
        itrf.position_km,
        Vector3::new(-1033.4793830, 7901.2952754, 6380.3565958),
        0.005,
    );
}

#[test]
fn overhead_target_has_90_deg_elevation() {
    let Some(env) = common::environment() else {
        return;
    };
    let epoch = Epoch::from_gregorian_utc_at_midnight(2024, 1, 1);
    let site = Site {
        name: "equator".to_owned(),
        latitude: Deg(0.0),
        longitude: Deg(0.0),
        altitude: Km(0.0),
    };
    let target_itrf = State::<Itrf>::new(epoch, Vector3::new(7000.0, 0.0, 0.0), Vector3::zeros());
    let target: State<Gcrf> = env.transform(&target_itrf).unwrap();

    let look = env.look(&site, &target).unwrap();
    assert!(
        (look.elevation.0 - 90.0).abs() <= 1e-6,
        "elevation {:?}",
        look.elevation
    );
    assert!(
        (look.range.0 - (7000.0 - 6378.137)).abs() <= 1e-3,
        "range {:?}",
        look.range
    );
}

#[test]
fn epoch_outside_orientation_coverage_is_an_error() {
    let Some(env) = common::environment() else {
        return;
    };
    let epoch = Epoch::from_gregorian_utc_at_midnight(1990, 1, 1);
    let gcrf = State::<Gcrf>::new(epoch, Vector3::new(7000.0, 0.0, 0.0), Vector3::zeros());

    let err = env.transform::<Gcrf, Itrf>(&gcrf).unwrap_err();
    match &err {
        AstroError::OutsideCoverage { epoch, detail } => {
            assert!(epoch.contains("1990-01-01"), "epoch {epoch}");
            assert!(detail.contains("covers"), "detail {detail}");
        }
        other => panic!("expected OutsideCoverage, got {other:?}"),
    }
    println!("{err}");
}

#[test]
fn itrf_round_trip() {
    let Some(env) = common::environment() else {
        return;
    };
    // Coverage of the high-precision kernel starts 2000-01-01; stay well inside.
    let start = Epoch::from_gregorian_utc_at_midnight(2001, 1, 1);
    let span_days = 365.25 * 24.0;
    let strategy = (
        0.0..span_days,
        6_400.0..45_000.0_f64,
        -1.0..1.0_f64,
        0.0..std::f64::consts::TAU,
        prop::array::uniform3(-8.0..8.0_f64),
    );
    let mut runner = TestRunner::new(Config {
        failure_persistence: None,
        // Fixed, so a CI failure can be replayed.
        rng_seed: RngSeed::Fixed(42),
        ..Config::with_cases(64)
    });
    runner
        .run(&strategy, |(days, radius, z, lon, v)| {
            let epoch = start + days * 86_400.0;
            let rho = (1.0 - z * z).sqrt();
            let position = radius * Vector3::new(rho * lon.cos(), rho * lon.sin(), z);
            let gcrf = State::<Gcrf>::new(epoch, position, Vector3::from(v));

            let itrf: State<Itrf> = env.transform(&gcrf).unwrap();
            let back: State<Gcrf> = env.transform(&itrf).unwrap();

            prop_assert!((back.position_km - gcrf.position_km).norm() <= 1e-6);
            prop_assert_eq!(back.epoch, gcrf.epoch);
            Ok(())
        })
        .unwrap();
}

#[test]
fn gcrf_to_itrf_dcm_matches_state_transform() {
    let Some(env) = common::environment() else {
        return;
    };
    let epoch = Epoch::from_gregorian_utc_at_midnight(2024, 6, 1);
    let gcrf = State::<Gcrf>::new(
        epoch,
        Vector3::new(4000.0, -5000.0, 3000.0),
        Vector3::new(1.0, 5.0, 4.0),
    );
    let itrf: State<Itrf> = env.transform(&gcrf).unwrap();
    let dcm = env.gcrf_to_itrf_dcm(epoch).unwrap();
    assert!((dcm * gcrf.position_km - itrf.position_km).norm() <= 1e-9);

    let early = Epoch::from_gregorian_utc_at_midnight(1990, 1, 1);
    assert!(matches!(
        env.gcrf_to_itrf_dcm(early),
        Err(AstroError::OutsideCoverage { .. })
    ));
}

#[test]
fn unloadable_file_is_named_with_a_hint() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("unloadable-data");
    std::fs::create_dir_all(&dir).unwrap();
    let junk = dir.join("earth-orientation-20261129T0000Z.bpc");
    std::fs::write(&junk, b"<html>captive portal</html>").unwrap();

    let err = argus_astro::Environment::load(&junk, &junk, &junk).unwrap_err();

    let text = err.to_string();
    println!("{text}");
    assert!(
        matches!(err, AstroError::Data { ref path, .. } if *path == junk),
        "{err:?}"
    );
    assert!(text.contains(&junk.display().to_string()), "{text}");
    assert!(text.contains("argus data verify"), "{text}");
    assert!(text.contains("delete it"), "{text}");
}
