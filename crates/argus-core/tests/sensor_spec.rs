//! Sensor value checks shared by scenario loading and the sensor
//! constructors.

use argus_core::scenario::{SensorKind, SensorSpec, SensorSpecProblem};
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km};

fn radar() -> SensorSpec {
    SensorSpec {
        id: SensorId("r".to_owned()),
        kind: SensorKind::Radar,
        latitude: Deg(10.0),
        longitude: Deg(20.0),
        altitude: Km(0.1),
        min_elevation: Deg(5.0),
        max_range: Some(Km(3000.0)),
        azimuth: Some((Deg(270.0), Deg(90.0))),
        elevation: Some((Deg(0.0), Deg(80.0))),
        sun_elevation_max: None,
        source: None,
    }
}

/// A change to the valid radar.
type Change = fn(&mut SensorSpec);

fn problems(change: impl FnOnce(&mut SensorSpec)) -> Vec<SensorSpecProblem> {
    let mut spec = radar();
    change(&mut spec);
    spec.validate().err().unwrap_or_default()
}

#[test]
fn a_valid_sensor_passes() {
    assert_eq!(radar().validate(), Ok(()));
    let mut optical = radar();
    optical.kind = SensorKind::Optical;
    optical.sun_elevation_max = Some(Deg(-12.0));
    optical.max_range = None;
    optical.azimuth = Some((Deg(0.0), Deg(360.0)));
    optical.elevation = None;
    optical.min_elevation = Deg(-5.0);
    assert_eq!(optical.validate(), Ok(()));
}

#[test]
fn each_problem_names_its_field() {
    let cases: [(Change, SensorSpecProblem, &str); 12] = [
        (
            |s| s.latitude = Deg(91.0),
            SensorSpecProblem::Latitude(91.0),
            "latitude_deg",
        ),
        (
            |s| s.longitude = Deg(-181.0),
            SensorSpecProblem::Longitude(-181.0),
            "longitude_deg",
        ),
        (
            |s| s.min_elevation = Deg(-5.5),
            SensorSpecProblem::MinElevation(-5.5),
            "min_elevation_deg",
        ),
        (
            |s| s.min_elevation = Deg(90.5),
            SensorSpecProblem::MinElevation(90.5),
            "min_elevation_deg",
        ),
        (
            |s| s.max_range = Some(Km(0.0)),
            SensorSpecProblem::MaxRange(0.0),
            "max_range_km",
        ),
        (
            |s| s.max_range = Some(Km(-1.0)),
            SensorSpecProblem::MaxRange(-1.0),
            "max_range_km",
        ),
        (
            |s| s.elevation = Some((Deg(-91.0), Deg(10.0))),
            SensorSpecProblem::ElevationBand(-91.0, 10.0),
            "elevation_deg",
        ),
        (
            |s| s.azimuth = Some((Deg(-1.0), Deg(10.0))),
            SensorSpecProblem::AzimuthSector(-1.0, 10.0),
            "azimuth_deg",
        ),
        (
            |s| s.azimuth = Some((Deg(45.0), Deg(45.0))),
            SensorSpecProblem::ZeroWidthSector(45.0, 45.0),
            "azimuth_deg",
        ),
        (
            |s| s.azimuth = Some((Deg(360.0), Deg(0.0))),
            SensorSpecProblem::ZeroWidthSector(360.0, 0.0),
            "azimuth_deg",
        ),
        (
            |s| s.elevation = Some((Deg(40.0), Deg(30.0))),
            SensorSpecProblem::EmptyBand {
                lower: 40.0,
                upper: 30.0,
                min_elevation: 5.0,
                band: true,
            },
            "elevation_deg",
        ),
        (
            |s| s.sun_elevation_max = Some(Deg(-12.0)),
            SensorSpecProblem::SunElevationOnRadar,
            "sun_elevation_max_deg",
        ),
    ];
    for (change, expected, field) in cases {
        let found = problems(change);
        assert_eq!(found, std::slice::from_ref(&expected), "{expected}");
        assert_eq!(found[0].field(), field, "{expected}");
    }
}

#[test]
fn the_mask_can_empty_the_band() {
    let found = problems(|s| s.min_elevation = Deg(85.0));
    assert_eq!(
        found,
        [SensorSpecProblem::EmptyBand {
            lower: 85.0,
            upper: 80.0,
            min_elevation: 85.0,
            band: true,
        }]
    );
    assert_eq!(
        found[0].to_string(),
        "the elevation band is empty: from 85 to 80 deg once the minimum elevation 85 deg is applied"
    );
}

#[test]
fn optical_sun_limit_is_within_90() {
    let found = problems(|s| {
        s.kind = SensorKind::Optical;
        s.sun_elevation_max = Some(Deg(95.0));
    });
    assert_eq!(found, [SensorSpecProblem::SunElevation(95.0)]);
}

#[test]
fn non_finite_values_are_named() {
    let cases: [(Change, &str); 8] = [
        (|s| s.latitude = Deg(f64::NAN), "latitude_deg"),
        (|s| s.longitude = Deg(f64::INFINITY), "longitude_deg"),
        (|s| s.altitude = Km(f64::NAN), "altitude_km"),
        (|s| s.min_elevation = Deg(f64::NAN), "min_elevation_deg"),
        (|s| s.max_range = Some(Km(f64::INFINITY)), "max_range_km"),
        (
            |s| s.azimuth = Some((Deg(f64::NAN), Deg(10.0))),
            "azimuth_deg",
        ),
        (
            |s| s.elevation = Some((Deg(0.0), Deg(f64::NEG_INFINITY))),
            "elevation_deg",
        ),
        (
            |s| {
                s.kind = SensorKind::Optical;
                s.sun_elevation_max = Some(Deg(f64::NAN));
            },
            "sun_elevation_max_deg",
        ),
    ];
    for (change, field) in cases {
        let found = problems(change);
        assert_eq!(found.len(), 1, "{field}: {found:?}");
        assert!(
            matches!(found[0], SensorSpecProblem::NonFinite { field: f, .. } if f == field),
            "{field}: {found:?}"
        );
    }
}

#[test]
fn every_problem_is_reported() {
    let found = problems(|s| {
        s.latitude = Deg(100.0);
        s.max_range = Some(Km(-3.0));
        s.azimuth = Some((Deg(10.0), Deg(10.0)));
    });
    let fields: Vec<&str> = found.iter().map(SensorSpecProblem::field).collect();
    assert_eq!(fields, ["latitude_deg", "max_range_km", "azimuth_deg"]);
}

#[test]
fn sensor_kind_names_parse() {
    for kind in [SensorKind::Radar, SensorKind::Optical] {
        assert_eq!(kind.to_string(), kind.name());
        assert_eq!(kind.name().parse::<SensorKind>(), Ok(kind));
    }
    let err = "Radar".parse::<SensorKind>().unwrap_err();
    assert_eq!(
        err.to_string(),
        "unknown sensor kind 'Radar', expected radar or optical"
    );
}
