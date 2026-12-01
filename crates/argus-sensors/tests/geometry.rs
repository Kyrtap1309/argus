//! Radar and optical visibility geometry.

use argus_astro::{Environment, Site};
use argus_core::Epoch;
use argus_core::frame::{Gcrf, Itrf};
use argus_core::position::Position;
use argus_core::sensor::{Sensor, SensorId, Sky, Station, elevation};
use argus_core::state::State;
use argus_core::units::{Deg, Km};
use argus_sensors::{AnySensor, FieldOfRegard, NO_RANGE_LIMIT, Optical, Radar, SensorError};
use nalgebra::Vector3;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestRunner};

const AU_KM: f64 = 1.495_978_707e8;
const EARTH_RADIUS_KM: f64 = 6378.137;

/// Loads the [`Environment`], or `None` after printing why it skipped.
fn environment() -> Option<Environment> {
    let (_, files) = argus_io::test_support::data_files()?;
    match Environment::load(&files.de440s, &files.pck, &files.earth_orientation) {
        Ok(env) => Some(env),
        Err(e) => panic!("data files present but failed to load: {e}"),
    }
}

fn site(lat: f64, lon: f64, alt: f64) -> Site {
    Site::new("test", Deg(lat), Deg(lon), Km(alt)).unwrap_or_else(|e| panic!("{e}"))
}

fn id(name: &str) -> SensorId {
    SensorId(name.to_owned())
}

/// The local east and north unit vectors at geodetic longitude `lon_deg`
/// with local vertical `up`.
fn east_north(up: &Vector3<f64>, lon_deg: f64) -> (Vector3<f64>, Vector3<f64>) {
    let lambda = lon_deg.to_radians();
    let east = Vector3::new(-lambda.sin(), lambda.cos(), 0.0);
    (east, up.cross(&east))
}

/// The unit line of sight at elevation `el` and azimuth `az` (degrees).
fn line_of_sight(up: &Vector3<f64>, lon_deg: f64, el: f64, az: f64) -> Vector3<f64> {
    let (east, north) = east_north(up, lon_deg);
    let (el, az) = (el.to_radians(), az.to_radians());
    el.cos() * (az.cos() * north + az.sin() * east) + el.sin() * up
}

/// The point at geocentric radius `radius` along `dir` from `site`.
fn along(site: &Vector3<f64>, dir: &Vector3<f64>, radius: f64) -> Vector3<f64> {
    let b = site.dot(dir);
    let t = -b + (b * b - site.norm_squared() + radius * radius).sqrt();
    site + t * dir
}

/// A spherical-Earth station on the equator at longitude `lon_deg`.
fn equator_station(lon_deg: f64) -> Station {
    let lambda = lon_deg.to_radians();
    let up = Vector3::new(lambda.cos(), lambda.sin(), 0.0);
    Station {
        position: Position::new(EARTH_RADIUS_KM * up),
        up,
    }
}

fn no_sun() -> Sky {
    Sky::new(Vector3::new(AU_KM, 0.0, 0.0))
}

fn all_sky() -> FieldOfRegard {
    FieldOfRegard {
        azimuth: None,
        elevation: (Deg(-90.0), Deg(90.0)),
    }
}

fn azimuth_in(az: f64, (lo, hi): (f64, f64)) -> bool {
    if lo <= hi {
        (lo..=hi).contains(&az)
    } else {
        az >= lo || az <= hi
    }
}

/// The angular distance from `az` to `bound`, both in degrees.
fn az_gap(az: f64, bound: f64) -> f64 {
    let d = (az - bound).rem_euclid(360.0);
    d.min(360.0 - d)
}

#[test]
fn radar_agrees_with_look() {
    let Some(env) = environment() else {
        return;
    };
    let epoch = Epoch::from_gregorian_utc_at_midnight(2024, 1, 1);
    let to_itrf = env.gcrf_to_itrf(epoch).unwrap();
    let strategy = (
        (-89.0..89.0_f64, -180.0..180.0_f64, 0.0..3.0_f64),
        prop_oneof![6600.0..8000.0_f64, 20_000.0..42_300.0_f64],
        (-10.0..90.0_f64, 0.0..360.0_f64),
        (-5.0..40.0_f64, 500.0..50_000.0_f64),
        (
            proptest::option::of((0.0..360.0_f64, 0.0..360.0_f64)),
            prop_oneof![Just((-90.0, 90.0)), (-10.0..30.0_f64, 30.0..90.0_f64)],
        ),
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
            |((lat, lon, alt), radius, (el, az), (min_el, max_range), (sector, band))| {
                let s = site(lat, lon, alt);
                prop_assume!(min_el.max(band.0) <= band.1);
                let field = FieldOfRegard {
                    azimuth: sector.map(|(a, b)| (Deg(a), Deg(b))),
                    elevation: (Deg(band.0), Deg(band.1)),
                };
                let radar = Radar::new(&env, id("r"), s.clone(), Deg(min_el), Km(max_range), field)
                    .unwrap();
                let station = radar.station();
                let dir = line_of_sight(&station.up, lon, el, az);
                let r_itrf = along(&station.position.km, &dir, radius);
                let r_gcrf = to_itrf.matrix().transpose() * r_itrf;
                let target = State::<Gcrf>::new(epoch, r_gcrf, Vector3::zeros());
                let look = env.look(&s, &target).unwrap();
                let (lel, laz, lr) = (look.elevation.0, look.azimuth.0, look.range.0);
                let lower = min_el.max(band.0);
                prop_assume!((lel - lower).abs() > 1e-3 && (lel - band.1).abs() > 1e-3);
                prop_assume!((lr - max_range).abs() > 1e-3);
                if let Some((a, b)) = sector {
                    prop_assume!(az_gap(laz, a) > 1e-3 && az_gap(laz, b) > 1e-3);
                }
                let want = lr <= max_range
                    && lel >= lower
                    && lel <= band.1
                    && sector.is_none_or(|bounds| azimuth_in(laz, bounds));
                if want {
                    seen.set(seen.get() + 1);
                }
                let target = Position::<Itrf>::new(r_itrf);
                prop_assert_eq!(radar.sees(&target, &no_sun()), want, "look {:?}", look);
                let any = AnySensor::Radar(radar.clone());
                prop_assert_eq!(any.sees(&target, &no_sun()), want);
                prop_assert!(
                    (elevation(station, &target).0.to_degrees() - lel).abs() < 1e-6,
                    "elevation {:?} vs look {:?}",
                    elevation(station, &target),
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
fn azimuth_sector_wraps_through_north() {
    let station = equator_station(0.0);
    let field = FieldOfRegard {
        azimuth: Some((Deg(300.0), Deg(60.0))),
        elevation: (Deg(-90.0), Deg(90.0)),
    };
    let radar = Radar::with_station(
        id("fence"),
        site(0.0, 0.0, 0.0),
        station,
        Deg(0.0),
        NO_RANGE_LIMIT,
        field,
    )
    .unwrap();
    let target_at = |az: f64| {
        let dir = line_of_sight(&station.up, 0.0, 45.0, az);
        Position::<Itrf>::new(station.position.km + 1000.0 * dir)
    };
    for az in [0.0, 59.0, 300.5, 359.0] {
        assert!(radar.sees(&target_at(az), &no_sun()), "az {az}");
    }
    for az in [61.0, 299.0, 180.0] {
        assert!(!radar.sees(&target_at(az), &no_sun()), "az {az}");
    }
}

/// An optical sensor on the equator at longitude 0 and a target 2000 km
/// overhead, with the Sun at elevation `sun_el` due north of the site.
fn dark_site_case(sun_el: f64) -> bool {
    let station = equator_station(0.0);
    let optical = Optical::with_station(
        id("telescope"),
        site(0.0, 0.0, 0.0),
        station,
        Deg(10.0),
        NO_RANGE_LIMIT,
        all_sky(),
        Optical::DEFAULT_SUN_ELEVATION_MAX,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let sun_dir = line_of_sight(&station.up, 0.0, sun_el, 0.0);
    let sky = Sky::new(station.position.km + AU_KM * sun_dir);
    let target = Position::<Itrf>::new(station.position.km + 2000.0 * station.up);
    optical.sees(&target, &sky)
}

#[test]
fn optical_needs_dark_site() {
    assert!(dark_site_case(-13.0));
    assert!(!dark_site_case(-11.0));
}

#[test]
fn optical_needs_sunlit_target() {
    // A midnight site: the Sun is along +x, the site at longitude 180°.
    let station = equator_station(180.0);
    let optical = Optical::with_station(
        id("telescope"),
        site(0.0, 180.0, 0.0),
        station,
        Deg(0.0),
        NO_RANGE_LIMIT,
        all_sky(),
        Optical::DEFAULT_SUN_ELEVATION_MAX,
    )
    .unwrap();
    let sky = no_sun();
    let behind = Vector3::new(-EARTH_RADIUS_KM - 1000.0, 0.0, 0.0);
    assert!(!optical.sees(&Position::new(behind), &sky));
    let offset = behind + Vector3::new(0.0, 0.0, 1.1 * EARTH_RADIUS_KM);
    assert!(optical.sees(&Position::new(offset), &sky));
    // The radar at the same site sees both.
    let radar = Radar::with_station(
        id("radar"),
        site(0.0, 180.0, 0.0),
        station,
        Deg(0.0),
        NO_RANGE_LIMIT,
        all_sky(),
    )
    .unwrap();
    assert!(radar.sees(&Position::new(behind), &sky));
    assert!(radar.sees(&Position::new(offset), &sky));
    assert!(AnySensor::Optical(optical).sees(&Position::new(offset), &sky));
}

#[test]
fn invalid_sensor_parameters_are_errors() {
    let radar = |min_el: f64, range: f64, band: (f64, f64)| {
        Radar::with_station(
            id("r"),
            site(0.0, 0.0, 0.0),
            equator_station(0.0),
            Deg(min_el),
            Km(range),
            FieldOfRegard {
                azimuth: None,
                elevation: (Deg(band.0), Deg(band.1)),
            },
        )
    };
    let full = (-90.0, 90.0);
    assert!(radar(5.0, 3000.0, full).is_ok());
    assert!(radar(-5.0, f64::INFINITY, full).is_ok());
    assert!(radar(90.0, 3000.0, full).is_ok());
    for (min_el, range, band) in [
        (-5.1, 3000.0, full),
        (90.1, 3000.0, full),
        (f64::NAN, 3000.0, full),
        (5.0, 0.0, full),
        (5.0, -1.0, full),
        (5.0, f64::NAN, full),
        (5.0, 3000.0, (40.0, 30.0)),
        // Empty once the elevation mask is applied.
        (50.0, 3000.0, (0.0, 40.0)),
        (5.0, 3000.0, (f64::NAN, 40.0)),
    ] {
        let result = radar(min_el, range, band);
        assert!(
            matches!(result, Err(SensorError::InvalidParameter { .. })),
            "min_el {min_el}, range {range}, band {band:?}: {result:?}"
        );
    }
    let sector = Radar::with_station(
        id("r"),
        site(0.0, 0.0, 0.0),
        equator_station(0.0),
        Deg(5.0),
        Km(3000.0),
        FieldOfRegard {
            azimuth: Some((Deg(f64::NAN), Deg(10.0))),
            elevation: (Deg(-90.0), Deg(90.0)),
        },
    );
    assert!(matches!(sector, Err(SensorError::InvalidParameter { .. })));
    let zero_width = Radar::with_station(
        id("r"),
        site(0.0, 0.0, 0.0),
        equator_station(0.0),
        Deg(5.0),
        Km(3000.0),
        FieldOfRegard {
            azimuth: Some((Deg(90.0), Deg(90.0))),
            elevation: (Deg(-90.0), Deg(90.0)),
        },
    );
    match zero_width {
        Err(SensorError::InvalidParameter { sensor, message }) => {
            assert_eq!(sensor, id("r"));
            assert_eq!(message, "azimuth sector (90, 90) deg has zero width");
        }
        other => panic!("{other:?}"),
    }
    let optical = Optical::with_station(
        id("o"),
        site(0.0, 0.0, 0.0),
        equator_station(0.0),
        Deg(5.0),
        Km(3000.0),
        all_sky(),
        Deg(f64::NAN),
    );
    assert!(matches!(optical, Err(SensorError::InvalidParameter { .. })));
}

#[test]
fn sensor_accessors() {
    let radar = Radar::with_station(
        id("fps"),
        site(0.0, 0.0, 0.0),
        equator_station(0.0),
        Deg(5.0),
        Km(3000.0),
        FieldOfRegard {
            azimuth: None,
            elevation: (Deg(10.0), Deg(80.0)),
        },
    )
    .unwrap();
    assert_eq!(radar.id(), &id("fps"));
    assert_eq!(radar.id().to_string(), "fps");
    // The effective lower elevation limit: the mask or the field, whichever
    // is higher.
    assert_eq!(radar.min_elevation(), Deg(10.0));
    let any = AnySensor::Radar(radar);
    assert_eq!(any.min_elevation(), Deg(10.0));
    assert_eq!(any.station(), &equator_station(0.0));
}
