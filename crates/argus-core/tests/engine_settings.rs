//! `[engine]` checks shared by scenario loading and the engine.

use argus_core::scenario::{EngineField, EngineSettings, EngineSettingsProblem as P};
use argus_core::units::Seconds;

fn problems(change: impl FnOnce(&mut EngineSettings)) -> Vec<P> {
    let mut settings = EngineSettings::default();
    change(&mut settings);
    settings.validate().err().unwrap_or_default()
}

#[test]
fn defaults_are_valid() {
    assert_eq!(EngineSettings::default().validate(), Ok(()));
    // Millisecond steps that divide the window, and a step of a whole day.
    assert_eq!(
        problems(|s| {
            s.window = Seconds(0.06);
            s.step_leo = Seconds(0.001);
            s.step_meo = Seconds(0.02);
            s.step_geo = Seconds(0.06);
        }),
        []
    );
    assert_eq!(
        problems(|s| {
            s.window = Seconds(2.0 * 86_400.0);
            s.step_geo = Seconds(86_400.0);
        }),
        []
    );
}

#[test]
fn durations_must_be_positive() {
    for value in [0.0, -20.0, f64::NAN, f64::INFINITY] {
        let found = problems(|s| s.step_leo = Seconds(value));
        assert_eq!(found.len(), 1, "{value}: {found:?}");
        assert!(
            matches!(found[0], P::NotPositive { field: EngineField::StepLeo, value: v } if v.to_bits() == value.to_bits()),
            "{value}: {found:?}"
        );
    }
    // A bad window hides the multiple checks it would fail.
    assert_eq!(
        problems(|s| s.window = Seconds(-1.0)),
        [P::NotPositive {
            field: EngineField::Window,
            value: -1.0
        }]
    );
}

#[test]
fn durations_must_be_whole_milliseconds() {
    assert_eq!(
        problems(|s| s.step_meo = Seconds(0.000_5)),
        [P::NotWholeMs {
            field: EngineField::StepMeo,
            value: 0.000_5
        }]
    );
    assert_eq!(
        problems(|s| s.window = Seconds(3_600.000_1)),
        [P::NotWholeMs {
            field: EngineField::Window,
            value: 3_600.000_1
        }]
    );
}

#[test]
fn steps_are_at_most_a_day() {
    // The review case: a 2-day window and GEO step.
    let found = problems(|s| {
        s.window = Seconds(2.0 * 86_400.0);
        s.step_geo = Seconds(2.0 * 86_400.0);
    });
    assert_eq!(
        found,
        [P::StepTooLong {
            field: EngineField::StepGeo,
            value: 172_800.0
        }]
    );
    assert_eq!(
        found[0].to_string(),
        "GEO step 172800 s is longer than a day"
    );
}

#[test]
fn window_is_a_multiple_of_every_step() {
    let found = problems(|s| {
        s.window = Seconds(3480.0);
    });
    let fields: Vec<_> = found.iter().map(P::field).collect();
    assert_eq!(fields, [EngineField::StepGeo], "{found:?}");
    let found = problems(|s| {
        s.step_leo = Seconds(7.0);
        s.step_meo = Seconds(7.0);
    });
    assert_eq!(
        found,
        [
            P::NotMultiple {
                field: EngineField::StepLeo,
                window: 3600.0,
                step: 7.0
            },
            P::NotMultiple {
                field: EngineField::StepMeo,
                window: 3600.0,
                step: 7.0
            },
        ]
    );
    assert_eq!(
        found[0].to_string(),
        "window 3600 s is not a whole multiple of the LEO step 7 s"
    );
}

#[test]
fn fields_name_their_scenario_keys() {
    let keys: Vec<_> = [EngineField::Window]
        .into_iter()
        .chain(EngineField::STEPS)
        .map(EngineField::key)
        .collect();
    assert_eq!(keys, ["window", "step.leo", "step.meo", "step.geo"]);
}
