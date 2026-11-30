//! Benchmarks of SGP4, the truth propagator, the visibility kernel and one
//! population window.
//!
//! Benches that need the downloaded data skip with a printed reason when it
//! is missing (and panic if `ARGUS_REQUIRE_DATA=1`).

#[path = "../tests/common/mod.rs"]
mod common;
#[path = "../tests/common/radar.rs"]
mod radar;

use std::hint::black_box;
use std::path::Path;

use argus_astro::numerical::{Body, Dop853, EnvTable, NumericalPropagator};
use argus_astro::{EngineConfig, Environment, Population, Sgp4, Site, SiteGeometry};
use argus_core::Epoch;
use argus_core::frame::{Gcrf, Teme};
use argus_core::position::Position;
use argus_core::state::State;
use argus_core::units::{Deg, Km};
use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use nalgebra::Vector3;
use radar::TestRadar;

/// The 100 objects of the bundled sample catalog.
fn sample_elements() -> Vec<sgp4::Elements> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog/celestrak-sample.json");
    match argus_io::catalog::load(&path) {
        Ok(catalog) => catalog.elements,
        Err(e) => panic!("sample catalog: {e}"),
    }
}

/// The ISS elements and propagator; its element epoch is the benches'
/// start epoch.
fn iss() -> (sgp4::Elements, Sgp4) {
    let Some(iss) = sample_elements().into_iter().find(|e| e.norad_id == 25544) else {
        panic!("ISS missing from the sample catalog");
    };
    match Sgp4::new(&iss) {
        Ok(sgp4) => (iss, sgp4),
        Err(e) => panic!("ISS elements: {e}"),
    }
}

fn truth() -> NumericalPropagator<Dop853> {
    NumericalPropagator::truth()
}

fn sgp4_state(c: &mut Criterion) {
    let (_, sgp4) = iss();
    let t = sgp4.epoch() + 3600.0;
    c.bench_function("sgp4_state", |b| {
        b.iter(|| black_box(&sgp4).state_at(black_box(t)));
    });
}

/// One LEO object (the ISS) over 1 h with the truth model, output on a
/// 20 s grid (the LEO visibility step before ADR 0013's M1b measurement
/// doubled it; kept so results stay comparable).
fn truth_one_hour_leo(c: &mut Criterion, env: &Environment) {
    let (elements, sgp4) = iss();
    let t0 = sgp4.epoch();
    let teme: State<Teme> = sgp4.state_at(t0).unwrap_or_else(|e| panic!("{e}"));
    let gcrf: State<Gcrf> = env.transform(&teme).unwrap_or_else(|e| panic!("{e}"));
    let table = EnvTable::sample(env, t0, t0 + 3600.0).unwrap_or_else(|e| panic!("{e}"));
    let t_out: Vec<Epoch> = (1..=180).map(|k| t0 + 20.0 * f64::from(k)).collect();
    let body = Body::from_bstar(elements.drag_term);
    let prop = truth();
    c.bench_function("truth_one_hour_leo", |b| {
        b.iter(|| prop.propagate(&table, black_box(&gcrf), &body, &t_out));
    });
}

/// One site against one target. The geometry is built by hand, so this
/// bench needs no data.
fn kernel_sees(c: &mut Criterion) {
    let up = Vector3::new(0.6, 0.0, 0.8);
    let site = SiteGeometry {
        position: Position::new(6371.0 * up),
        up,
        sin_min_elevation: 10.0_f64.to_radians().sin(),
        max_range_km: 45_000.0,
    };
    let target = Position::new(Vector3::new(4500.0, 1000.0, 5500.0));
    c.bench_function("kernel_sees", |b| {
        b.iter(|| black_box(&site).sees(black_box(&target)));
    });
}

/// 1,000 objects (the 100 sample objects ten times, copy `k` with its mean
/// anomaly advanced by 36·k degrees) over a 1 h window with five sites,
/// finding passes with the default engine configuration.
fn step_window_1k_1h(c: &mut Criterion, env: &Environment) {
    let elements: Vec<sgp4::Elements> = (0..10_u8)
        .flat_map(|k| {
            sample_elements().into_iter().map(move |mut e| {
                e.mean_anomaly = (e.mean_anomaly + 36.0 * f64::from(k)) % 360.0;
                e
            })
        })
        .collect();
    let t0 = iss().1.epoch();
    let t1 = t0 + 3600.0;
    let config = EngineConfig::default();
    let pop = Population::from_elements(env, &elements, t0, &config.steps);
    assert_eq!(pop.objects().len(), 1000, "rejected: {:?}", pop.rejected());
    let sites: Vec<TestRadar> = [
        (67.857, 20.964, 0.4),
        (-35.402, 148.982, 0.69),
        (78.23, 15.39, 0.5),
        (20.71, -156.26, 3.05),
        (40.43, -4.25, 0.83),
    ]
    .iter()
    .map(|&(lat, lon, alt)| {
        let site =
            Site::new(String::new(), Deg(lat), Deg(lon), Km(alt)).unwrap_or_else(|e| panic!("{e}"));
        let geometry = SiteGeometry::new(env, &site, Deg(10.0), Km(45_000.0))
            .unwrap_or_else(|e| panic!("{e}"));
        TestRadar::new("bench", geometry)
    })
    .collect();
    let truth = truth();
    let mut group = c.benchmark_group("population");
    group.sample_size(10);
    group.bench_function("step_window_1k_1h", |b| {
        b.iter_batched(
            || pop.clone(),
            |mut pop| pop.advance(env, &truth, t1, &sites, &config),
            BatchSize::LargeInput,
        );
    });
    group.finish();
}

fn benches(c: &mut Criterion) {
    sgp4_state(c);
    kernel_sees(c);
    if let Some(env) = common::environment() {
        truth_one_hour_leo(c, &env);
        step_window_1k_1h(c, &env);
    }
}

criterion_group!(astro, benches);
criterion_main!(astro);
