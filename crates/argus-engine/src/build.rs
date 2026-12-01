//! From a scenario and catalog elements to a run ready to start.

use argus_astro::{AstroError, EngineConfig, Environment, Population, SampleSteps, Site};
use argus_core::Epoch;
use argus_core::id::NoradId;
use argus_core::orbit_class::{OrbitClass, classify, semi_major_axis_from_mean_motion};
use argus_core::run::{ObjectRecord, Rejection, SensorRecord};
use argus_core::scenario::{
    EngineSettings, PopulationFilter, Scenario, SensorKind, SensorSpec, TruthModel,
};
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Seconds};
use argus_sensors::{AnySensor, Optical, Radar, SensorError};

/// An error preparing or running a scenario, naming the scenario item at
/// fault.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// The `[engine]` settings do not make a valid configuration.
    #[error("scenario [engine] settings: {reason}")]
    Settings {
        /// What is wrong, included in the message.
        reason: AstroError,
    },
    /// A scenario sensor cannot be built.
    #[error("scenario sensor '{id}': {reason}")]
    Sensor {
        /// The sensor.
        id: SensorId,
        /// What is wrong, included in the message.
        reason: SensorError,
    },
    /// More sensors than a [`argus_core::pass::SensorIndex`] can number.
    #[error("the scenario has {count} sensors, more than 65 536")]
    TooManySensors {
        /// How many.
        count: usize,
    },
    /// The scenario duration is not a positive, finite number of seconds.
    #[error("scenario duration {seconds} s is not positive")]
    Duration {
        /// The duration (s).
        seconds: f64,
    },
    /// The population filter leaves no catalog object.
    #[error("the scenario [population] filter selects none of the {catalog} catalog objects")]
    EmptyPopulation {
        /// How many objects the catalog has.
        catalog: usize,
    },
    /// A window of the run failed.
    #[error("window {start} to {end}: {reason}")]
    Window {
        /// The window start.
        start: Epoch,
        /// The window end.
        end: Epoch,
        /// What failed, included in the message.
        reason: AstroError,
    },
}

/// A scenario ready to run: the population initialised at the start, the
/// sensors built, and the records of both.
#[derive(Debug, Clone)]
pub struct Prepared {
    /// The run start.
    pub start: Epoch,
    /// The run end.
    pub end: Epoch,
    /// How the true orbits are propagated.
    pub truth: TruthModel,
    /// The engine configuration, from the scenario's `[engine]` settings.
    pub config: EngineConfig,
    /// The selected objects, at `start`, without those SGP4 rejected.
    pub population: Population,
    /// The sensors, in the scenario's order (by id).
    pub sensors: Vec<AnySensor>,
    /// Every selected object, sorted by NORAD id, with those SGP4 rejected
    /// at the start marked.
    pub objects: Vec<ObjectRecord>,
    /// The sensors as recorded in the run.
    pub sensor_records: Vec<SensorRecord>,
}

impl Prepared {
    /// How many windows [`run`](crate::run) goes through, which is also
    /// how many [`Event::WindowStart`](crate::Event::WindowStart) it sends.
    #[must_use]
    pub fn window_count(&self) -> u64 {
        let mut count = 0;
        let mut t0 = self.start;
        while t0 < self.end {
            t0 = window_end(t0, self.config.window, self.end);
            count += 1;
        }
        count
    }
}

/// The end of the window that starts at `t0`: one `window` later, or the
/// run end if that comes first.
pub(crate) fn window_end(t0: Epoch, window: Seconds, end: Epoch) -> Epoch {
    (t0 + window.0).min(end)
}

/// The engine configuration of `settings`: the window, steps and peak
/// search from the scenario, and the boundary tolerance of
/// [`EngineConfig::default`], which scenarios do not set.
#[must_use]
pub fn engine_config(settings: &EngineSettings) -> EngineConfig {
    EngineConfig {
        window: settings.window,
        steps: SampleSteps {
            leo: settings.step_leo,
            meo: settings.step_meo,
            geo: settings.step_geo,
        },
        peak_search: settings.peak_search,
        ..EngineConfig::default()
    }
}

/// The orbit class of `elements`.
fn class_of(elements: &sgp4::Elements) -> OrbitClass {
    classify(
        semi_major_axis_from_mean_motion(elements.mean_motion),
        elements.eccentricity,
        Deg(elements.inclination),
    )
}

/// The objects of `elements` that `filter` selects, with their orbit
/// classes, sorted by NORAD id: those of the listed classes, then those of
/// the listed NORAD ids, then the first `limit` by NORAD id. Listed NORAD
/// ids missing from `elements` are ignored.
#[must_use]
pub fn select<'a>(
    filter: &PopulationFilter,
    elements: &'a [sgp4::Elements],
) -> Vec<(&'a sgp4::Elements, OrbitClass)> {
    let mut selected: Vec<(&sgp4::Elements, OrbitClass)> = elements
        .iter()
        .map(|e| (e, class_of(e)))
        .filter(|(_, class)| filter.classes.as_ref().is_none_or(|c| c.contains(class)))
        .filter(|(e, _)| {
            filter
                .norad
                .as_ref()
                .is_none_or(|ids| ids.contains(&NoradId(e.norad_id)))
        })
        .collect();
    selected.sort_by_key(|(e, _)| e.norad_id);
    if let Some(limit) = filter.limit {
        selected.truncate(limit);
    }
    selected
}

/// The sensor `spec` describes.
fn sensor(env: &Environment, spec: &SensorSpec) -> Result<AnySensor, SensorError> {
    let (id, limits) = (spec.id.clone(), spec.limits());
    let site = Site::new(id.0.clone(), spec.latitude, spec.longitude, spec.altitude)?;
    Ok(match spec.kind {
        SensorKind::Radar => AnySensor::Radar(Radar::new(env, id, site, limits)?),
        SensorKind::Optical => AnySensor::Optical(Optical::new(env, id, site, limits)?),
    })
}

/// Prepares `scenario` over the catalog `elements`: applies the population
/// filter ([`select`]), classifies the objects, initialises them at the
/// start (SGP4, then GCRF), builds the sensors and maps the `[engine]`
/// settings ([`engine_config`]). Objects SGP4 rejects at the start become
/// [`ObjectRecord`]s with `rejected` set. Names come from the elements.
///
/// # Errors
///
/// [`EngineError`] if the settings, the duration or a sensor is invalid,
/// there are more than 65 536 sensors, or the filter selects nothing.
pub fn build(
    scenario: &Scenario,
    elements: &[sgp4::Elements],
    env: &Environment,
) -> Result<Prepared, EngineError> {
    let config = engine_config(&scenario.engine);
    config
        .validate()
        .map_err(|reason| EngineError::Settings { reason })?;
    let seconds = scenario.duration.0;
    if !(seconds.is_finite() && seconds > 0.0) {
        return Err(EngineError::Duration { seconds });
    }
    let count = scenario.sensors.len();
    if count > usize::from(u16::MAX) + 1 {
        return Err(EngineError::TooManySensors { count });
    }
    let sensors = scenario
        .sensors
        .iter()
        .map(|spec| {
            sensor(env, spec).map_err(|reason| EngineError::Sensor {
                id: spec.id.clone(),
                reason,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let sensor_records = scenario
        .sensors
        .iter()
        .map(|spec| SensorRecord {
            id: spec.id.clone(),
            kind: spec.kind,
            latitude: spec.latitude,
            longitude: spec.longitude,
            altitude: spec.altitude,
        })
        .collect();

    let selected = select(&scenario.population, elements);
    if selected.is_empty() {
        return Err(EngineError::EmptyPopulation {
            catalog: elements.len(),
        });
    }
    let chosen: Vec<sgp4::Elements> = selected.iter().map(|(e, _)| (*e).clone()).collect();
    let population = Population::from_elements(env, &chosen, scenario.start, &config.steps);
    let mut objects: Vec<ObjectRecord> = selected
        .iter()
        .map(|(e, class)| ObjectRecord {
            norad: NoradId(e.norad_id),
            name: e.object_name.clone(),
            class: *class,
            rejected: None,
        })
        .collect();
    for (norad, reason) in population.rejected() {
        mark_rejected(&mut objects, *norad, reason);
    }
    Ok(Prepared {
        start: scenario.start,
        end: scenario.start + seconds,
        truth: scenario.truth,
        config,
        population,
        sensors,
        objects,
        sensor_records,
    })
}

/// Records why `norad` dropped out; `objects` is sorted by NORAD id. The
/// first reason stays.
pub(crate) fn mark_rejected(objects: &mut [ObjectRecord], norad: NoradId, reason: &Rejection) {
    if let Ok(k) = objects.binary_search_by_key(&norad, |o| o.norad) {
        objects[k].rejected.get_or_insert_with(|| reason.clone());
    }
}
