//! The numerical truth propagator against analytic solutions, plus one run
//! with the downloaded environment.

mod common;

use std::f64::consts::{PI, TAU};
use std::path::Path;

use argus_astro::Sgp4;
use argus_astro::numerical::{
    Body, Dop853, EnvTable, ForceModel, Integrator, NumericalPropagator, harris_priester,
};
use argus_core::frame::{Gcrf, Teme};
use argus_core::state::State;
use argus_core::{Duration, Epoch};
use nalgebra::{Matrix3, Rotation3, Vector3, Vector6};

const MU: f64 = 398_600.441_8;
const RE: f64 = 6378.137;
/// Unnormalised zonal coefficients J2..J6, index n - 2.
const JN: [f64; 5] = [
    1.082_626_68e-3,
    -2.532_656_49e-6,
    -1.619_621_59e-6,
    -2.272_960_83e-7,
    5.406_812_39e-7,
];

fn epoch() -> Epoch {
    Epoch::from_gregorian_utc_at_midnight(2026, 11, 29)
}

/// A fixed pole along GCRF z, with the Sun and Moon parked far away. Only
/// force models without third body, SRP or drag are run against it.
fn fixed_table() -> EnvTable {
    EnvTable::constant(
        Vector3::z(),
        Vector3::new(1.496e8, 0.0, 0.0),
        Vector3::new(0.0, 3.844e5, 0.0),
    )
}

/// The rotation from the orbital plane to GCRF: Rz(raan) * Rx(inc).
fn plane_to_inertial(raan: f64, inc: f64) -> Matrix3<f64> {
    (Rotation3::from_axis_angle(&Vector3::z_axis(), raan)
        * Rotation3::from_axis_angle(&Vector3::x_axis(), inc))
    .into_inner()
}

/// The GCRF state of Keplerian elements (angles in radians).
fn keplerian(a: f64, e: f64, inc: f64, raan: f64, argp: f64, nu: f64) -> State<Gcrf> {
    let p = a * (1.0 - e * e);
    let r = p / (1.0 + e * nu.cos());
    let pos = Vector3::new(r * nu.cos(), r * nu.sin(), 0.0);
    let vel = (MU / p).sqrt() * Vector3::new(-nu.sin(), e + nu.cos(), 0.0);
    let rot = plane_to_inertial(raan, inc) * Rotation3::from_axis_angle(&Vector3::z_axis(), argp);
    State::new(epoch(), rot * pos, rot * vel)
}

fn propagator(model: ForceModel) -> NumericalPropagator<Dop853> {
    NumericalPropagator {
        model,
        integrator: Dop853::default(),
    }
}

/// Specific energy including the zonal potential for a pole along z.
fn zonal_energy(s: &State<Gcrf>, degree: usize) -> f64 {
    let r = s.position_km.norm();
    let sin_lat = s.position_km.z / r;
    let mut p = [0.0; 7];
    p[0] = 1.0;
    p[1] = sin_lat;
    let mut perturbation = 0.0;
    let mut ratio_n = RE / r;
    for n in 2..=degree {
        #[allow(clippy::cast_precision_loss)]
        let nf = n as f64;
        p[n] = ((2.0 * nf - 1.0) * sin_lat * p[n - 1] - (nf - 1.0) * p[n - 2]) / nf;
        ratio_n *= RE / r;
        perturbation += JN[n - 2] * ratio_n * p[n];
    }
    0.5 * s.velocity_km_s.norm_squared() - MU / r * (1.0 - perturbation)
}

#[test]
fn two_body_matches_kepler() {
    let (a, inc, raan) = (7000.0, 51.6_f64.to_radians(), 30.0_f64.to_radians());
    let s0 = keplerian(a, 0.0, inc, raan, 0.0, 0.0);
    let n = (MU / a.powi(3)).sqrt();
    let t_end = epoch() + Duration::from_seconds(10.0 * TAU / n);

    let out = propagator(ForceModel::two_body())
        .propagate(&fixed_table(), &s0, &Body::from_bstar(0.0), &[t_end])
        .unwrap();

    let t = (t_end - epoch()).to_seconds();
    let want =
        plane_to_inertial(raan, inc) * Vector3::new(a * (n * t).cos(), a * (n * t).sin(), 0.0);
    let error_km = (out[0].position_km - want).norm();
    println!("Kepler position error after 10 periods: {error_km:.3e} km");
    assert_eq!(out[0].epoch, t_end);
    assert!(error_km < 1e-3, "error {error_km} km");
}

#[test]
fn j2_node_regression_matches_analytic() {
    let (a, e, inc) = (7000.0, 0.001, 51.6_f64.to_radians());
    let s0 = keplerian(a, e, inc, 0.5, 0.3, 0.0);
    let t_out: Vec<Epoch> = (0..=14_400)
        .map(|k| epoch() + Duration::from_seconds(60.0 * f64::from(k)))
        .collect();

    let out = propagator(ForceModel::j2())
        .propagate(&fixed_table(), &s0, &Body::from_bstar(0.0), &t_out)
        .unwrap();

    // Osculating node, semi-major axis, eccentricity and inclination per
    // sample; their averages over 10 days stand in for the mean elements.
    let mut times = Vec::new();
    let mut nodes = Vec::new();
    let (mut sum_a, mut sum_e, mut sum_i) = (0.0, 0.0, 0.0);
    let mut last = f64::NAN;
    let mut turns = 0.0;
    for s in &out {
        let h = s.position_km.cross(&s.velocity_km_s);
        let mut node = h.x.atan2(-h.y);
        if last.is_finite() && node - last > PI {
            turns -= TAU;
        } else if last.is_finite() && node - last < -PI {
            turns += TAU;
        }
        last = node;
        node += turns;
        let r = s.position_km.norm();
        let v2 = s.velocity_km_s.norm_squared();
        let sma = 1.0 / (2.0 / r - v2 / MU);
        let ecc = (1.0 - h.norm_squared() / (MU * sma)).max(0.0).sqrt();
        sum_a += sma;
        sum_e += ecc;
        sum_i += (h.z / h.norm()).acos();
        times.push((s.epoch - epoch()).to_seconds());
        nodes.push(node);
    }
    #[allow(clippy::cast_precision_loss)]
    let count = out.len() as f64;
    let (a_mean, e_mean, i_mean) = (sum_a / count, sum_e / count, sum_i / count);

    let t_mean = times.iter().sum::<f64>() / count;
    let node_mean = nodes.iter().sum::<f64>() / count;
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (t, node) in times.iter().zip(&nodes) {
        sxy += (t - t_mean) * (node - node_mean);
        sxx += (t - t_mean) * (t - t_mean);
    }
    let fitted = sxy / sxx;

    let n = (MU / a_mean.powi(3)).sqrt();
    let p = a_mean * (1.0 - e_mean * e_mean);
    let analytic = -1.5 * n * JN[0] * (RE / p).powi(2) * i_mean.cos();
    let relative = (fitted - analytic).abs() / analytic.abs();
    println!(
        "RAAN rate fitted {:.6} deg/day, analytic {:.6} deg/day, relative error {relative:.3e}",
        fitted.to_degrees() * 86_400.0,
        analytic.to_degrees() * 86_400.0
    );
    assert!(relative < 0.01, "relative error {relative}");
}

#[test]
fn conservative_model_conserves_energy() {
    let model = ForceModel {
        zonal_degree: 6,
        drag: false,
        third_body: false,
        srp: false,
    };
    let s0 = keplerian(7000.0, 0.001, 51.6_f64.to_radians(), 0.5, 0.3, 0.0);
    let t_out: Vec<Epoch> = (1..=24)
        .map(|k| epoch() + Duration::from_seconds(3600.0 * f64::from(k)))
        .collect();

    let out = propagator(model)
        .propagate(&fixed_table(), &s0, &Body::from_bstar(0.0), &t_out)
        .unwrap();

    let e0 = zonal_energy(&s0, 6);
    let drift = out
        .iter()
        .map(|s| ((zonal_energy(s, 6) - e0) / e0).abs())
        .fold(0.0, f64::max);
    println!("max relative energy change over 1 day: {drift:.3e}");
    assert!(drift < 1e-9, "relative energy change {drift}");
}

#[test]
fn harris_priester_bounds() {
    let pole = Vector3::z();
    let sun = Vector3::new(1.496e8, 0.0, 0.0);
    // Table 3.8 rows, in kg/m^3.
    let (min_400, max_400) = (2.249e-12, 7.492e-12);
    let (min_1000, max_960) = (1.150e-15, 2.360e-14);
    let ratio_tol = 1e-12;

    for k in 0..36 {
        let angle = f64::from(k) * 10.0_f64.to_radians();
        let dir = Vector3::new(angle.cos(), angle.sin(), 0.0);
        let rho_400 = harris_priester(&(dir * (RE + 400.0)), &sun, &pole);
        assert!(
            rho_400 >= min_400 * (1.0 - ratio_tol) && rho_400 <= max_400 * (1.0 + ratio_tol),
            "400 km density {rho_400} outside [{min_400}, {max_400}]"
        );
        // 990 km lies between the 960 and 1000 km rows.
        let rho_990 = harris_priester(&(dir * (RE + 990.0)), &sun, &pole);
        assert!(
            rho_990 >= min_1000 && rho_990 <= max_960,
            "990 km density {rho_990} outside [{min_1000}, {max_960}]"
        );
        // No atmosphere above the table (Montenbruck & Gill).
        let rho_1200 = harris_priester(&(dir * (RE + 1200.0)), &sun, &pole);
        assert!(
            rho_1200.abs() < f64::MIN_POSITIVE,
            "1200 km density {rho_1200}"
        );
    }

    // The bulge apex lags the Sun by 30 degrees eastward; the antapex sees
    // the minimum.
    let lag = 30.0_f64.to_radians();
    let apex = Vector3::new(lag.cos(), lag.sin(), 0.0);
    let apex_rho = harris_priester(&(apex * (RE + 400.0)), &sun, &pole);
    let antapex_rho = harris_priester(&(-apex * (RE + 400.0)), &sun, &pole);
    assert!(
        (apex_rho - max_400).abs() <= max_400 * 1e-9,
        "apex {apex_rho}"
    );
    assert!(
        (antapex_rho - min_400).abs() <= min_400 * 1e-9,
        "antapex {antapex_rho}"
    );
}

#[test]
fn bstar_to_body() {
    let body = Body::from_bstar(1e-4);
    let want = 0.001_274;
    assert!(
        (body.cd_area_mass_m2_kg - want).abs() <= want * 0.01,
        "Cd*A/m {}",
        body.cd_area_mass_m2_kg
    );
    assert!((body.cr_area_mass_m2_kg - 0.013).abs() < 1e-15);
    assert!((Body::from_bstar(0.0).cd_area_mass_m2_kg - 0.022).abs() < 1e-15);
    assert!((Body::from_bstar(-1e-4).cd_area_mass_m2_kg - 0.022).abs() < 1e-15);
    // 1.0 m^2/kg corresponds to B* of about 0.078 per Earth radius.
    assert!((Body::from_bstar(0.5).cd_area_mass_m2_kg - 0.022).abs() < 1e-15);
}

#[test]
fn dop853_rejects_unordered_output_times() {
    let rhs = |_t: f64, y: &Vector6<f64>| -> Vector6<f64> { -y };
    let y0 = Vector6::repeat(1.0);
    let err = Dop853::default()
        .solve(&rhs, 0.0, y0, &[2.0, 1.0])
        .unwrap_err();
    assert!(err.to_string().contains("output times"), "{err}");

    let out = Dop853::default().solve(&rhs, 0.0, y0, &[0.0, 1.0]).unwrap();
    assert_eq!(out[0], y0);
    assert!((out[1][0] - (-1.0_f64).exp()).abs() < 1e-9);
}

#[test]
fn dop853_validate_rejects_bad_settings() {
    assert!(Dop853::default().validate().is_ok());
    let bad = [
        Dop853 {
            rtol: 0.0,
            ..Dop853::default()
        },
        Dop853 {
            rtol: f64::NAN,
            ..Dop853::default()
        },
        Dop853 {
            atol: -1e-9,
            ..Dop853::default()
        },
        Dop853 {
            atol: f64::INFINITY,
            ..Dop853::default()
        },
        Dop853 {
            max_steps: 0,
            ..Dop853::default()
        },
    ];
    for integrator in bad {
        let err = integrator.validate().unwrap_err();
        assert!(
            matches!(err, argus_astro::AstroError::Integration { .. }),
            "{integrator:?}: {err:?}"
        );
    }
}

#[test]
fn propagate_rejects_epochs_outside_the_table() {
    let Some(env) = common::environment() else {
        return;
    };
    let start = epoch();
    let table = EnvTable::sample(&env, start, start + Duration::from_seconds(3600.0)).unwrap();
    let s0 = keplerian(7000.0, 0.0, 0.9, 0.0, 0.0, 0.0);
    let err = propagator(ForceModel::truth())
        .propagate(
            &table,
            &s0,
            &Body::from_bstar(0.0),
            &[start + Duration::from_seconds(7200.0)],
        )
        .unwrap_err();
    assert!(err.to_string().contains("environment table"), "{err}");
}

#[test]
fn environment_sun_moon_and_pole() {
    let Some(env) = common::environment() else {
        return;
    };
    let t = epoch();
    let au = 1.495_978_707e8;
    let sun = env.sun_gcrf_km(t).unwrap().norm() / au;
    let moon = env.moon_gcrf_km(t).unwrap().norm();
    let pole = env.earth_pole_gcrf(t).unwrap();
    let tilt = pole.z.acos().to_degrees();
    println!("Sun {sun:.5} AU, Moon {moon:.0} km, pole {tilt:.4} deg from GCRF z");
    assert!((0.98..1.02).contains(&sun));
    assert!((356_000.0..407_000.0).contains(&moon));
    assert!((pole.norm() - 1.0).abs() < 1e-12);
    // Precession moves the pole about 20 arcsec per year, so about 0.15
    // degrees between J2000 and 2026.
    assert!((0.1..0.2).contains(&tilt), "pole tilt {tilt} deg");
}

#[test]
fn truth_model_runs_with_environment() {
    let Some(env) = common::environment() else {
        return;
    };
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog/celestrak-sample.json");
    let catalog = argus_io::catalog::load(&path).unwrap();
    let iss = catalog
        .elements
        .iter()
        .find(|e| e.norad_id == 25544)
        .expect("ISS in the sample catalog");
    let sgp4 = Sgp4::new(iss).unwrap();
    let start = sgp4.epoch();
    let teme: State<Teme> = sgp4.state_at(start).unwrap();
    let s0: State<Gcrf> = env.transform(&teme).unwrap();

    let end = start + Duration::from_seconds(3600.0);
    let table = EnvTable::sample(&env, start, end).unwrap();
    let t_out: Vec<Epoch> = (1..=12)
        .map(|k| start + Duration::from_seconds(300.0 * f64::from(k)))
        .collect();
    let out = propagator(ForceModel::truth())
        .propagate(&table, &s0, &Body::from_bstar(iss.drag_term), &t_out)
        .unwrap();

    assert_eq!(out.len(), t_out.len());
    for s in &out {
        let r = s.position_km.norm();
        assert!((6600.0..6900.0).contains(&r), "|r| = {r} km at {}", s.epoch);
    }
    // SGP4 and the truth model agree to about 30 m after 1 h; a wrong force
    // term (a sign, a unit) moves the truth state by kilometres.
    let sgp4_end: State<Gcrf> = env.transform(&sgp4.state_at(end).unwrap()).unwrap();
    let diff = (out[11].position_km - sgp4_end.position_km).norm();
    assert!(diff < 1.0, "truth vs SGP4 after 1 h: {diff:.3} km");
}

/// The Astronomical Almanac's low-precision Sun (good to 0.01° for
/// 1950–2050) at 2026-11-29T00:00 UTC, n = 9828.5 days after J2000:
/// L = 280.460° + 0.9856474° n, g = 357.528° + 0.9856003° n,
/// λ = L + 1.915° sin g + 0.020° sin 2g, ε = 23.439° − 4e-7° n, giving
/// RA 244.924°, Dec −21.435° (of date; precession since J2000 is about
/// 0.35° in RA, well inside the 1° check).
#[test]
fn sun_direction_matches_almanac() {
    let Some(env) = common::environment() else {
        return;
    };
    let (ra, dec) = (244.924_f64.to_radians(), (-21.435_f64).to_radians());
    let want = Vector3::new(dec.cos() * ra.cos(), dec.cos() * ra.sin(), dec.sin());
    let got = env.sun_gcrf_km(epoch()).unwrap().normalize();
    let separation = got.dot(&want).clamp(-1.0, 1.0).acos().to_degrees();
    println!(
        "Sun RA {:.3} deg, Dec {:.3} deg, {separation:.3} deg from the almanac",
        got.y.atan2(got.x).to_degrees().rem_euclid(360.0),
        got.z.asin().to_degrees()
    );
    assert!(
        separation < 1.0,
        "Sun {separation} deg from the almanac direction"
    );
}
