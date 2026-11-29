//! SGP4 propagation against the Vallado verification vectors shipped with the
//! `sgp4` crate (`tests/data/sgp4-verification.toml`, MIT, see
//! `tests/data/LICENSE-sgp4`).

use std::path::Path;

use argus_astro::{AstroError, Sgp4};
use argus_core::Duration;
use argus_core::id::NoradId;

/// One expected state of a verification case.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Expected {
    /// A state at `time` minutes after the element epoch (km, km/s, TEME).
    Ok {
        time: f64,
        position: [f64; 3],
        velocity: [f64; 3],
    },
    /// Propagation to `time` minutes must fail.
    Err { time: f64, error: String },
}

/// One verification case: a TLE and its expected states.
#[derive(serde::Deserialize)]
struct Case {
    line1: String,
    line2: String,
    states: Vec<Expected>,
}

/// The whole verification file.
#[derive(serde::Deserialize)]
struct Cases {
    list: Vec<Case>,
}

#[test]
fn vallado_verification_vectors() {
    let text = include_str!("data/sgp4-verification.toml");
    let cases: Cases = toml::from_str(text).unwrap();
    assert_eq!(cases.list.len(), 33);

    let mut ok_states = 0;
    let mut err_states = 0;
    for case in &cases.list {
        let elements =
            sgp4::Elements::from_tle(None, case.line1.as_bytes(), case.line2.as_bytes()).unwrap();
        let sgp4 = Sgp4::new(&elements).unwrap();
        assert_eq!(sgp4.norad(), NoradId(elements.norad_id));
        for expected in &case.states {
            match expected {
                Expected::Ok {
                    time,
                    position,
                    velocity,
                } => {
                    let t = sgp4.epoch() + Duration::from_seconds(time * 60.0);
                    let state = sgp4.state_at(t).unwrap();
                    assert_eq!(state.epoch, t);
                    for i in 0..3 {
                        let dr = (state.position_km[i] - position[i]).abs();
                        let dv = (state.velocity_km_s[i] - velocity[i]).abs();
                        assert!(
                            dr < 1.0e-6,
                            "NORAD {} t={time} min axis {i}: position off by {dr:e} km",
                            elements.norad_id
                        );
                        assert!(
                            dv < 1.0e-9,
                            "NORAD {} t={time} min axis {i}: velocity off by {dv:e} km/s",
                            elements.norad_id
                        );
                    }
                    ok_states += 1;
                }
                Expected::Err { time, error } => {
                    let t = sgp4.epoch() + Duration::from_seconds(time * 60.0);
                    match sgp4.state_at(t) {
                        Err(AstroError::Sgp4 { norad, message }) => {
                            assert_eq!(norad, NoradId(elements.norad_id));
                            println!("NORAD {norad} t={time} min ({error}): {message}");
                        }
                        other => panic!(
                            "NORAD {} t={time} min: expected SGP4 error ({error}), got {other:?}",
                            elements.norad_id
                        ),
                    }
                    err_states += 1;
                }
            }
        }
    }
    println!("{ok_states} states matched, {err_states} errors reproduced");
    assert!(ok_states > 0 && err_states > 0);
}

#[test]
fn iss_sample_state_is_leo() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog/celestrak-sample.json");
    let catalog = argus_io::catalog::load(&path).unwrap();
    let iss = catalog
        .elements
        .iter()
        .find(|e| e.norad_id == 25544)
        .expect("ISS in the sample catalog");
    let sgp4 = Sgp4::new(iss).unwrap();
    assert_eq!(sgp4.norad(), NoradId(25544));
    let state = sgp4.state_at(sgp4.epoch()).unwrap();
    let r = state.position_km.norm();
    println!("ISS |r| at epoch: {r:.3} km");
    assert!((6600.0..=6900.0).contains(&r), "|r| = {r} km");
}
