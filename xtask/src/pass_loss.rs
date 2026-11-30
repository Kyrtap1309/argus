//! How many passes coarse visibility sampling misses (ADR 0013).
//!
//! The same LEO population and sensors (the gate radars, or with
//! `--scenario` the sensors of a scenario file) run three times: **A** with
//! the default sample steps and no peak search, **B** with the default
//! steps and the peak search, and **R**, the reference, with every step
//! 1 s. A pass of R is matched by a configuration that has a pass of the
//! same object over the same sensor that overlaps it or is within the
//! boundary tolerance of it. Depending on B's
//! result, a fourth configuration **C** tries a doubled LEO step (B misses
//! at most 0.1 %) or a halved one (B misses more than 1 %).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use argus_astro::numerical::NumericalPropagator;
use argus_astro::{EngineConfig, Environment, Population, SampleSteps};
use argus_core::pass::Pass;
use argus_core::scenario::PopulationFilter;
use argus_core::sensor::Sensor as _;
use argus_core::units::Seconds;
use argus_io::data::{SnapshotKind, latest_snapshot, resolve_dir};
use argus_sensors::AnySensor;

use crate::bench_gate::{
    MAX_RANGE_KM, MIN_ELEVATION_DEG, SITES, cpu_model, environment, sensors, start, workspace_root,
};

/// The default number of LEO objects.
pub const DEFAULT_OBJECTS: usize = 1_000;
/// The default run length (h).
pub const DEFAULT_HOURS: u32 = 24;
/// The share of reference passes (%) a configuration may miss and still
/// count as lossless.
pub const LOSSLESS_PCT: f64 = 0.1;
/// The share of reference passes (%) above which the LEO step is halved.
pub const TOO_LOSSY_PCT: f64 = 1.0;
/// An unmatched pass whose highest elevation is within this of the mask
/// (deg) counts as elevation-limited.
const ELEVATION_MARGIN_DEG: f64 = 1.0;
/// An unmatched pass whose shortest range is within this of the range
/// limit (km) counts as range-limited.
const RANGE_MARGIN_KM: f64 = 100.0;
/// The most unmatched passes of B listed one by one.
const LIST_MAX: usize = 50;

/// What to run, from the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// How many LEO objects (the first ones by NORAD id).
    pub objects: usize,
    /// How many hours, in 1 h windows.
    pub hours: u32,
    /// The catalog to use instead of the default one.
    pub catalog: Option<PathBuf>,
    /// A scenario whose sensors replace the gate radars.
    pub scenario: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            objects: DEFAULT_OBJECTS,
            hours: DEFAULT_HOURS,
            catalog: None,
            scenario: None,
        }
    }
}

impl Options {
    /// Parses the arguments after `pass-loss`.
    ///
    /// # Errors
    ///
    /// A message naming the unknown or invalid argument.
    pub fn parse(args: &[&str]) -> Result<Self, String> {
        let mut options = Self::default();
        let mut rest = args.iter();
        while let Some(&arg) = rest.next() {
            let mut value = || {
                rest.next()
                    .copied()
                    .ok_or_else(|| format!("{arg} needs a value"))
            };
            match arg {
                "--catalog" => options.catalog = Some(PathBuf::from(value()?)),
                "--scenario" => options.scenario = Some(PathBuf::from(value()?)),
                "--objects" => {
                    let n = value()?;
                    match n.parse::<usize>() {
                        Ok(n) if n > 0 => options.objects = n,
                        _ => return Err(format!("--objects needs a positive integer, not '{n}'")),
                    }
                }
                "--hours" => {
                    let n = value()?;
                    match n.parse::<u32>() {
                        Ok(n) if n > 0 => options.hours = n,
                        _ => return Err(format!("--hours needs a positive integer, not '{n}'")),
                    }
                }
                other => return Err(format!("unknown argument '{other}' to pass-loss")),
            }
        }
        Ok(options)
    }
}

/// Why the command refuses to run, if it does: the wall times mean nothing
/// in a `debug` build, and the 1 s reference would take hours.
#[must_use]
pub fn refuse_debug(debug: bool) -> Option<String> {
    debug.then(|| {
        "pass-loss needs an optimised build; run `cargo run --release -p xtask -- pass-loss`"
            .to_owned()
    })
}

/// Whether two passes are of the same object over the same sensor and
/// either overlap or are at most `slack` apart.
fn overlaps(a: &Pass, b: &Pass, slack: Seconds) -> bool {
    a.norad == b.norad
        && a.sensor == b.sensor
        && a.start <= b.end + slack.0
        && b.start <= a.end + slack.0
}

/// The indices, in `reference`, of the passes that no pass of `candidate`
/// of the same object and sensor overlaps or comes within `slack` of.
///
/// The slack is the boundary tolerance: a grazing pass that both find as
/// a single instant may be placed up to a tolerance apart, and is still
/// the same pass.
#[must_use]
pub fn unmatched(reference: &[Pass], candidate: &[Pass], slack: Seconds) -> Vec<usize> {
    let mut by_pair: BTreeMap<_, Vec<&Pass>> = BTreeMap::new();
    for pass in candidate {
        by_pair
            .entry((pass.norad, pass.sensor))
            .or_default()
            .push(pass);
    }
    reference
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            by_pair
                .get(&(r.norad, r.sensor))
                .is_none_or(|passes| !passes.iter().any(|c| overlaps(r, c, slack)))
        })
        .map(|(k, _)| k)
        .collect()
}

/// A pass's length in seconds.
fn duration_s(pass: &Pass) -> f64 {
    (pass.end - pass.start).to_seconds()
}

/// Whether an orbit of `rev_per_day` gets the LEO step. Asks
/// [`SampleSteps::for_mean_motion`] so the band edge has one definition.
fn is_leo(rev_per_day: f64) -> bool {
    let probe = SampleSteps {
        leo: Seconds(1.0),
        meo: Seconds(2.0),
        geo: Seconds(3.0),
    };
    probe.for_mean_motion(rev_per_day).0 < 1.5
}

/// The catalog to read: `--catalog`, else the latest Space-Track snapshot,
/// else the latest CelesTrak one, else the bundled sample.
fn catalog_path(options: &Options, data_dir: &Path) -> Result<PathBuf, String> {
    if let Some(path) = &options.catalog {
        return Ok(path.clone());
    }
    for kind in [
        SnapshotKind::CatalogSpaceTrack,
        SnapshotKind::CatalogCelestrak,
    ] {
        if let Some(snapshot) = latest_snapshot(data_dir, kind).map_err(|e| e.to_string())? {
            return Ok(snapshot.path);
        }
    }
    Ok(workspace_root().join("assets/catalog/celestrak-sample.json"))
}

/// One configuration's result.
struct Run {
    name: &'static str,
    what: String,
    engine: EngineConfig,
    passes: Vec<Pass>,
    samples: u64,
    rejected: usize,
    wall_s: f64,
}

/// Runs the population over `hours` 1 h windows with `engine` and returns
/// every pass.
fn run_config(
    env: &Environment,
    elements: &[sgp4::Elements],
    sensors: &[AnySensor],
    engine: &EngineConfig,
    hours: u32,
) -> Result<(Vec<Pass>, u64, usize, f64), String> {
    engine.validate().map_err(|e| e.to_string())?;
    let truth = NumericalPropagator::truth();
    let started = Instant::now();
    let mut pop = Population::from_elements(env, elements, start(), &engine.steps);
    let mut passes = Vec::new();
    let mut samples = 0;
    let mut t1 = start();
    for _ in 0..hours {
        let t0 = t1;
        t1 = t0 + engine.window.0;
        let out = pop
            .advance(env, &truth, t1, sensors, engine)
            .map_err(|e| format!("window {t0} to {t1}: {e}"))?;
        samples += out.stats.samples;
        passes.extend(out.closed);
    }
    let rejected = pop.rejected().len();
    passes.extend(pop.finish(t1));
    Ok((passes, samples, rejected, started.elapsed().as_secs_f64()))
}

/// The steps with every band at `step`.
const fn uniform(step: f64) -> SampleSteps {
    SampleSteps {
        leo: Seconds(step),
        meo: Seconds(step),
        geo: Seconds(step),
    }
}

/// Loads the data, runs A, B, R and, if B's result calls for it, C, and
/// prints the table.
///
/// # Errors
///
/// A message if this is a debug build, data is missing or a run fails.
pub fn run(options: &Options) -> Result<(), String> {
    if let Some(message) = refuse_debug(cfg!(debug_assertions)) {
        return Err(message);
    }
    let data_dir = resolve_dir(None).map_err(|e| e.to_string())?;
    let env = environment(&data_dir)?;
    let catalog_path = catalog_path(options, &data_dir)?;
    let catalog = argus_io::catalog::load(&catalog_path).map_err(|e| e.to_string())?;
    let elements = first_leo(&catalog.elements, options.objects);
    if elements.is_empty() {
        return Err(format!("{} holds no LEO objects", catalog_path.display()));
    }
    let (sensors, network) = choose_sensors(options, &env, &elements)?;
    let default = EngineConfig::default();
    let go = |name: &'static str, what: &str, engine: EngineConfig| -> Result<Run, String> {
        eprintln!("pass-loss: running {name} ({what})");
        let (passes, samples, rejected, wall_s) =
            run_config(&env, &elements, &sensors, &engine, options.hours)?;
        Ok(Run {
            name,
            what: what.to_owned(),
            engine,
            passes,
            samples,
            rejected,
            wall_s,
        })
    };
    let mut runs = vec![
        go(
            "A",
            "default steps, no peak search",
            EngineConfig {
                peak_search: false,
                ..default
            },
        )?,
        go(
            "B",
            "default steps, peak search",
            EngineConfig {
                peak_search: true,
                ..default
            },
        )?,
        go(
            "R",
            "every step 1 s, the reference",
            EngineConfig {
                steps: uniform(1.0),
                peak_search: true,
                ..default
            },
        )?,
    ];
    let b_pct = share_pct(&runs[2].passes, &runs[1].passes, default.tolerance);
    let leo = default.steps.leo.0;
    let c_leo = if b_pct <= LOSSLESS_PCT {
        Some(2.0 * leo)
    } else if b_pct > TOO_LOSSY_PCT {
        Some(leo / 2.0)
    } else {
        None
    };
    if let Some(c_leo) = c_leo {
        let engine = EngineConfig {
            steps: SampleSteps {
                leo: Seconds(c_leo),
                ..default.steps
            },
            peak_search: true,
            ..default
        };
        match engine.validate() {
            Ok(()) => runs.push(go(
                "C",
                &format!("LEO step {c_leo} s, peak search"),
                engine,
            )?),
            Err(e) => eprintln!("pass-loss: skipping C: {e}"),
        }
    }
    print!(
        "{}",
        report(
            options,
            &Setup {
                catalog_path: &catalog_path,
                sha256: &catalog.sha256,
                objects: elements.len(),
                network: &network,
                sensors: &sensors,
            },
            &runs
        )
    );
    Ok(())
}

/// The sensors of the scenario at `path`, built by the engine as a run
/// would build them. The scenario's population filter is dropped: the
/// population stays pass-loss's own.
fn scenario_sensors(
    path: &Path,
    env: &Environment,
    elements: &[sgp4::Elements],
) -> Result<Vec<AnySensor>, String> {
    let mut scenario = argus_io::scenario::load(path).map_err(|e| e.to_string())?;
    scenario.population = PopulationFilter::default();
    let prepared = argus_engine::build(&scenario, elements, env)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(prepared.sensors)
}

/// The first `n` LEO objects of `elements`.
fn first_leo(elements: &[sgp4::Elements], n: usize) -> Vec<sgp4::Elements> {
    elements
        .iter()
        .filter(|e| is_leo(e.mean_motion))
        .take(n)
        .cloned()
        .collect()
}

/// The sensors to measure with and a description of them: the scenario's
/// with `--scenario`, else the gate radars.
fn choose_sensors(
    options: &Options,
    env: &Environment,
    elements: &[sgp4::Elements],
) -> Result<(Vec<AnySensor>, String), String> {
    Ok(match &options.scenario {
        Some(path) => (
            scenario_sensors(path, env, elements)?,
            path.display().to_string(),
        ),
        None => (
            sensors(env, SITES.len())?,
            format!("the {} gate radars", SITES.len()),
        ),
    })
}

/// The elevation mask (deg) and range limit (km) of `sensor`.
fn limits(sensor: &AnySensor) -> (f64, f64) {
    let range = match sensor {
        AnySensor::Radar(radar) => radar.max_range(),
        AnySensor::Optical(optical) => optical.max_range(),
    };
    (sensor.min_elevation().0, range.0)
}

/// What a report describes besides the runs.
struct Setup<'a> {
    catalog_path: &'a Path,
    sha256: &'a str,
    objects: usize,
    /// Where the sensors come from.
    network: &'a str,
    sensors: &'a [AnySensor],
}

/// The share (%) of `reference`'s passes that `candidate` misses.
#[expect(clippy::cast_precision_loss, reason = "pass counts are far below 2^52")]
fn share_pct(reference: &[Pass], candidate: &[Pass], slack: Seconds) -> f64 {
    if reference.is_empty() {
        return 0.0;
    }
    100.0 * unmatched(reference, candidate, slack).len() as f64 / reference.len() as f64
}

/// The printed result: setup, the table, and B's unmatched passes.
fn report(options: &Options, setup: &Setup<'_>, runs: &[Run]) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "pass-loss: {} LEO objects (first by NORAD id), {} sensors ({}), {} h from {}",
        setup.objects,
        setup.sensors.len(),
        setup.network,
        options.hours,
        start(),
    );
    let _ = writeln!(
        out,
        "catalog: {} (sha256 {})",
        setup.catalog_path.display(),
        setup.sha256
    );
    let _ = writeln!(
        out,
        "CPU: {}, {} rayon threads\n",
        cpu_model().unwrap_or_else(|| "unknown".to_owned()),
        rayon::current_num_threads()
    );
    let Some(reference) = runs.iter().find(|r| r.name == "R") else {
        return out;
    };
    let slack = reference.engine.tolerance;
    let _ = writeln!(
        out,
        "A pass of R is matched by a pass of the same object and sensor that overlaps it \
         or is within the {} s boundary tolerance of it.\n",
        slack.0
    );
    out.push_str(
        "| config | steps LEO/MEO/GEO (s) | peak search | samples | passes | unmatched | unmatched % | shortest unmatched (s) | extra | rejected | wall (s) |\n",
    );
    out.push_str("|---|---|---|--:|--:|--:|--:|--:|--:|--:|--:|\n");
    for run in runs {
        let missed = unmatched(&reference.passes, &run.passes, slack);
        let extra = unmatched(&run.passes, &reference.passes, slack).len();
        let shortest = missed
            .iter()
            .map(|&k| duration_s(&reference.passes[k]))
            .min_by(f64::total_cmp)
            .map_or_else(|| "-".to_owned(), |d| format!("{d:.1}"));
        let _ = writeln!(
            out,
            "| {} ({}) | {}/{}/{} | {} | {} | {} | {} | {:.3} | {} | {} | {} | {:.2} |",
            run.name,
            run.what,
            run.engine.steps.leo.0,
            run.engine.steps.meo.0,
            run.engine.steps.geo.0,
            if run.engine.peak_search { "on" } else { "off" },
            run.samples,
            run.passes.len(),
            missed.len(),
            share_pct(&reference.passes, &run.passes, slack),
            shortest,
            extra,
            run.rejected,
            run.wall_s,
        );
    }
    if let Some(b) = runs.iter().find(|r| r.name == "B") {
        out.push_str(&b_unmatched(setup, &reference.passes, &b.passes, slack));
    }
    out
}

/// B's unmatched passes of `reference`: how many are near the elevation
/// mask or the range limit, how many per sensor, and, if few, each one.
fn b_unmatched(setup: &Setup<'_>, reference: &[Pass], b: &[Pass], slack: Seconds) -> String {
    let mut out = String::new();
    let missed = unmatched(reference, b, slack);
    let (mut elevation, mut range, mut both) = (0, 0, 0);
    let mut per_sensor: BTreeMap<u16, usize> = BTreeMap::new();
    for &k in &missed {
        let p = &reference[k];
        *per_sensor.entry(p.sensor.0).or_default() += 1;
        let (mask, limit) = setup
            .sensors
            .get(usize::from(p.sensor.0))
            .map_or((MIN_ELEVATION_DEG, MAX_RANGE_KM), limits);
        let by_el = p.max_elevation.0 - mask <= ELEVATION_MARGIN_DEG;
        let by_range = limit - p.min_range.0 <= RANGE_MARGIN_KM;
        match (by_el, by_range) {
            (true, true) => both += 1,
            (true, false) => elevation += 1,
            (false, true) => range += 1,
            (false, false) => {}
        }
    }
    let other = missed.len() - elevation - range - both;
    let _ = writeln!(
        out,
        "\nB unmatched: {} total; elevation-limited (max elevation within \
         {ELEVATION_MARGIN_DEG} deg of the sensor's mask) {elevation}, range-limited (min \
         range within {RANGE_MARGIN_KM} km of its limit) {range}, both {both}, neither \
         {other}",
        missed.len()
    );
    if !per_sensor.is_empty() {
        let list: Vec<String> = per_sensor
            .iter()
            .map(|(&k, n)| {
                let name = setup
                    .sensors
                    .get(usize::from(k))
                    .map_or_else(|| k.to_string(), |s| s.id().0.clone());
                format!("{name} {n}")
            })
            .collect();
        let _ = writeln!(out, "B unmatched by sensor: {}", list.join(", "));
    }
    if !missed.is_empty() && missed.len() <= LIST_MAX {
        out.push_str(
            "\n| norad | sensor | start | duration (s) | max el (deg) | min range (km) |\n",
        );
        out.push_str("|--:|--:|---|--:|--:|--:|\n");
        for &k in &missed {
            let p = &reference[k];
            let _ = writeln!(
                out,
                "| {} | {} | {} | {:.1} | {:.2} | {:.0} |",
                p.norad.0,
                p.sensor.0,
                p.start,
                duration_s(p),
                p.max_elevation.0,
                p.min_range.0,
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use argus_core::id::NoradId;
    use argus_core::pass::SensorIndex;
    use argus_core::units::{Deg, Km};

    use super::*;

    fn pass(norad: u64, sensor: u16, start_s: f64, end_s: f64) -> Pass {
        let t0 = crate::bench_gate::start();
        Pass {
            norad: NoradId(norad),
            sensor: SensorIndex(sensor),
            start: t0 + start_s,
            end: t0 + end_s,
            max_elevation: Deg(20.0),
            t_max_elevation: t0 + f64::midpoint(start_s, end_s),
            min_range: Km(1000.0),
            start_truncated: false,
            end_truncated: false,
        }
    }

    #[test]
    fn matching_counts_overlaps() {
        let reference = [
            pass(1, 0, 100.0, 400.0),
            pass(1, 1, 100.0, 105.0),
            pass(2, 0, 1000.0, 1300.0),
        ];
        let candidate = [
            // Overlaps the first reference pass.
            pass(1, 0, 120.0, 380.0),
            // Same object and time as the second, other sensor: no match.
            pass(1, 0, 100.0, 105.0),
            // Overlaps the third at a single instant.
            pass(2, 0, 1300.0, 1310.0),
        ];
        let missed = unmatched(&reference, &candidate, Seconds(0.0));
        assert_eq!(missed, vec![1]);
        // The other way round every candidate pass overlaps one of the
        // same object and sensor, so none is extra.
        assert_eq!(
            unmatched(&candidate, &reference, Seconds(0.0)),
            Vec::<usize>::new()
        );
        assert_eq!(unmatched(&reference, &[], Seconds(0.0)), vec![0, 1, 2]);
    }

    #[test]
    fn grazing_passes_match_within_the_slack() {
        // A grazing pass found as a single instant by both, 0.6 s apart:
        // the same pass, to the 1 s boundary tolerance.
        let reference = [pass(7, 3, 2000.0, 2000.0)];
        let candidate = [pass(7, 3, 2000.6, 2000.6)];
        assert_eq!(unmatched(&reference, &candidate, Seconds(0.0)), vec![0]);
        assert_eq!(
            unmatched(&reference, &candidate, Seconds(1.0)),
            Vec::<usize>::new()
        );
        let far = [pass(7, 3, 2001.5, 2001.5)];
        assert_eq!(unmatched(&reference, &far, Seconds(1.0)), vec![0]);
    }

    #[test]
    fn options_parse() {
        assert_eq!(Options::parse(&[]), Ok(Options::default()));
        assert_eq!(
            Options::parse(&["--objects", "50", "--hours", "2", "--catalog", "c.json"]),
            Ok(Options {
                objects: 50,
                hours: 2,
                catalog: Some(PathBuf::from("c.json")),
                scenario: None,
            })
        );
        assert_eq!(
            Options::parse(&["--scenario", "s.toml"]),
            Ok(Options {
                scenario: Some(PathBuf::from("s.toml")),
                ..Options::default()
            })
        );
        assert!(Options::parse(&["--objects", "0"]).is_err());
        assert!(Options::parse(&["--hours"]).is_err());
        assert!(Options::parse(&["--bogus"]).is_err());
    }

    #[test]
    fn refuses_a_debug_build() {
        assert!(refuse_debug(true).is_some_and(|m| m.contains("--release")));
        assert_eq!(refuse_debug(false), None);
    }

    #[test]
    fn leo_band_matches_the_engine() {
        assert!(is_leo(15.0));
        assert!(!is_leo(11.25));
        assert!(!is_leo(2.0));
    }
}
