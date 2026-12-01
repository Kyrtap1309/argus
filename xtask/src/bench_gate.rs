//! The performance gate: a full run, as `argus run` does it, of a
//! full-size population for a week over the 20 fictitious radars of the
//! test network. The wall time covers population initialisation, the
//! engine (numerical truth, 1 h windows, passes to 1 s), the run files, the
//! metrics and the report; data loading is excluded.
//!
//! The population is a catalog topped up to the target size with synthetic
//! copies of its own objects (mean anomaly and RAAN shifted by seeded
//! uniform offsets). Without `--threads` the gate runs itself twice as a
//! child process, with 8 and with 20 rayon threads.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use argus_astro::{Environment, Site};
use argus_core::Epoch;
use argus_core::scenario::{CatalogRef, Scenario};
use argus_core::sensor::SensorId;
use argus_core::units::{Deg, Km};
use argus_engine::Event;
use argus_io::data::{Manifest, SnapshotKind, latest_snapshot, locate, resolve_dir, sha256_file};
use argus_io::run::{RunInfo, Timings, write_run};
use argus_sensors::{AnySensor, FieldOfRegard, Radar};
use serde_json::{Value, json};

/// The population size of the full gate.
pub const FULL_OBJECTS: usize = 40_000;
/// The population size of `--quick`.
pub const QUICK_OBJECTS: usize = 1_000;
/// The sites of the full gate (all of [`SITES`]).
pub const FULL_SITES: usize = 20;
/// The sites of `--quick` (the first ones of [`SITES`]).
pub const QUICK_SITES: usize = 5;
/// The days the full gate covers.
pub const FULL_DAYS: u32 = 7;
/// The days `--quick` covers.
pub const QUICK_DAYS: u32 = 1;
/// The longest `--quick` may take, in seconds, before the gate fails.
pub const QUICK_LIMIT_S: f64 = 120.0;
/// The thread counts of the full gate when `--threads` is not given.
pub const DEFAULT_THREADS: [usize; 2] = [8, 20];
/// The seed of the synthetic offsets.
pub const SEED: u64 = 42;
/// NORAD id of the first synthetic copy; copy `j` gets `SYNTHETIC_BASE + j`.
/// Real catalog ids are below it.
pub const SYNTHETIC_BASE: u64 = 1_000_000;
/// The elevation mask of every site (deg).
pub const MIN_ELEVATION_DEG: f64 = 10.0;
/// The radar range of every site (km).
pub const MAX_RANGE_KM: f64 = 6_000.0;

/// The 20 fictitious sites (latitude, longitude in degrees): longitudes
/// every 18°, latitudes alternating +35° and −35°, all at sea level.
pub const SITES: [(f64, f64); 20] = [
    (35.0, -180.0),
    (-35.0, -162.0),
    (35.0, -144.0),
    (-35.0, -126.0),
    (35.0, -108.0),
    (-35.0, -90.0),
    (35.0, -72.0),
    (-35.0, -54.0),
    (35.0, -36.0),
    (-35.0, -18.0),
    (35.0, 0.0),
    (-35.0, 18.0),
    (35.0, 36.0),
    (-35.0, 54.0),
    (35.0, 72.0),
    (-35.0, 90.0),
    (35.0, 108.0),
    (-35.0, 126.0),
    (35.0, 144.0),
    (-35.0, 162.0),
];

/// The fix for a missing Space-Track snapshot.
const FETCH_SPACETRACK: &str = "argus data fetch catalog --source spacetrack";

/// What to run, from the command line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    /// The small CI configuration instead of the full gate.
    pub quick: bool,
    /// The catalog to use instead of the default one.
    pub catalog: Option<PathBuf>,
    /// Run once, in this process, with this many threads.
    pub threads: Option<usize>,
    /// Where to write the result (default `target/bench-gate/result.json`).
    pub out: Option<PathBuf>,
}

impl Options {
    /// Parses the arguments after `bench-gate`.
    ///
    /// # Errors
    ///
    /// A message naming the unknown or incomplete argument.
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
                "--quick" => options.quick = true,
                "--catalog" => options.catalog = Some(PathBuf::from(value()?)),
                "--out" => options.out = Some(PathBuf::from(value()?)),
                "--threads" => {
                    let n = value()?;
                    match n.parse::<usize>() {
                        Ok(n) if n > 0 => options.threads = Some(n),
                        _ => return Err(format!("--threads needs a positive integer, not '{n}'")),
                    }
                }
                other => return Err(format!("unknown argument '{other}' to bench-gate")),
            }
        }
        Ok(options)
    }

    /// The flags that give these options back (the inverse of [`Options::parse`]).
    #[must_use]
    pub fn to_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if self.quick {
            args.push("--quick".to_owned());
        }
        if let Some(catalog) = &self.catalog {
            args.extend(["--catalog".to_owned(), catalog.display().to_string()]);
        }
        if let Some(threads) = self.threads {
            args.extend(["--threads".to_owned(), threads.to_string()]);
        }
        if let Some(out) = &self.out {
            args.extend(["--out".to_owned(), out.display().to_string()]);
        }
        args
    }

    /// The configuration these options select.
    #[must_use]
    pub const fn config(&self) -> Config {
        if self.quick {
            Config {
                objects: QUICK_OBJECTS,
                sites: QUICK_SITES,
                days: QUICK_DAYS,
            }
        } else {
            Config {
                objects: FULL_OBJECTS,
                sites: FULL_SITES,
                days: FULL_DAYS,
            }
        }
    }
}

/// The size of one gate run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// The population size after the top-up.
    pub objects: usize,
    /// The number of sites, taken from the start of [`SITES`].
    pub sites: usize,
    /// The days propagated, in 1 h windows.
    pub days: u32,
}

/// `SplitMix64`: a tiny deterministic generator, identical on every platform.
#[derive(Debug, Clone)]
pub struct SplitMix64(u64);

impl SplitMix64 {
    /// A generator seeded with `seed`.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next 64 random bits.
    pub const fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A uniform value in `[0, 1)`.
    pub fn next_unit(&mut self) -> f64 {
        // 2^-53 is half of EPSILON.
        #[expect(
            clippy::cast_precision_loss,
            reason = "the top 53 bits are exact in an f64"
        )]
        let bits = (self.next_u64() >> 11) as f64;
        bits * f64::EPSILON / 2.0
    }
}

/// A catalog cut or topped up to `target` objects.
#[derive(Debug, Clone)]
pub struct TopUp {
    /// The elements: the catalog's first, then the synthetic copies.
    pub elements: Vec<sgp4::Elements>,
    /// How many of them came from the catalog.
    pub catalog: usize,
    /// How many are synthetic copies.
    pub synthetic: usize,
}

/// The first `target` objects of `catalog`, followed, if it has fewer, by
/// synthetic copies of its objects in turn. Copy `j` copies object
/// `j mod catalog.len()`, gets NORAD id [`SYNTHETIC_BASE`]` + j`, and has
/// its mean anomaly and RAAN shifted by uniform offsets in `[0°, 360°)`
/// drawn from [`SplitMix64`] seeded with [`SEED`].
///
/// An empty catalog gives an empty population.
#[must_use]
pub fn top_up(catalog: &[sgp4::Elements], target: usize) -> TopUp {
    let mut elements: Vec<_> = catalog.iter().take(target).cloned().collect();
    let real = elements.len();
    let mut rng = SplitMix64::new(SEED);
    if real > 0 {
        for j in 0..target - real {
            let mut copy = catalog[j % real].clone();
            copy.norad_id = SYNTHETIC_BASE + j as u64;
            copy.mean_anomaly = (copy.mean_anomaly + 360.0 * rng.next_unit()) % 360.0;
            copy.right_ascension = (copy.right_ascension + 360.0 * rng.next_unit()) % 360.0;
            elements.push(copy);
        }
    }
    let synthetic = elements.len() - real;
    TopUp {
        elements,
        catalog: real,
        synthetic,
    }
}

/// The gate start, 2026-12-01T00:00 UTC.
#[must_use]
pub fn start() -> Epoch {
    Epoch::from_gregorian_utc_at_midnight(2026, 12, 1)
}

/// The workspace root, the parent of the xtask crate.
pub(crate) fn workspace_root() -> &'static Path {
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask.parent().unwrap_or(xtask)
}

/// The workspace `target` directory: `CARGO_TARGET_DIR`, else `target` in
/// the workspace root.
fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| workspace_root().join("target"), PathBuf::from)
}

/// The default result file, `target/bench-gate/result.json`.
#[must_use]
pub fn default_out() -> PathBuf {
    target_dir().join("bench-gate").join("result.json")
}

/// The catalog to propagate: `--catalog`, else for `--quick` the bundled
/// sample, else the latest Space-Track snapshot.
fn catalog_path(options: &Options, data_dir: &Path) -> Result<PathBuf, String> {
    if let Some(path) = &options.catalog {
        return Ok(path.clone());
    }
    if options.quick {
        return Ok(workspace_root().join("assets/catalog/celestrak-sample.json"));
    }
    match latest_snapshot(data_dir, SnapshotKind::CatalogSpaceTrack) {
        Ok(Some(snapshot)) => Ok(snapshot.path),
        Ok(None) => Err(format!(
            "no Space-Track catalog snapshot in {}; run `{FETCH_SPACETRACK}` or pass --catalog <path>",
            data_dir.display()
        )),
        Err(e) => Err(e.to_string()),
    }
}

/// The CPU model from `/proc/cpuinfo`, if available.
pub(crate) fn cpu_model() -> Option<String> {
    let text = fs::read_to_string("/proc/cpuinfo").ok()?;
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.trim() == "model name")
        .map(|(_, value)| value.trim().to_owned())
}

/// Why the gate refuses to run, if it does: the full gate (not `--quick`)
/// times nothing meaningful in a `debug` build, so it names the release
/// command with the same flags instead.
#[must_use]
pub fn refuse_debug(options: &Options, debug: bool) -> Option<String> {
    if options.quick || !debug {
        return None;
    }
    let mut command = "cargo run --release -p xtask -- bench-gate".to_owned();
    for arg in options.to_args() {
        command.push(' ');
        command.push_str(&arg);
    }
    Some(format!(
        "the full gate needs an optimised build; run `{command}`"
    ))
}

/// Runs the gate as `options` say, writes the result file and prints the
/// table.
///
/// # Errors
///
/// A message if data is missing, a run fails, or `--quick` took longer
/// than [`QUICK_LIMIT_S`].
pub fn run(options: &Options) -> Result<(), String> {
    if let Some(message) = refuse_debug(options, cfg!(debug_assertions)) {
        return Err(message);
    }
    if options.catalog.is_none() && !options.quick {
        // Fail before starting any child process.
        let data_dir = resolve_dir(None).map_err(|e| e.to_string())?;
        catalog_path(options, &data_dir)?;
    }
    let result = match options.threads {
        Some(threads) => run_in_process(options, threads)?,
        None => run_children(options)?,
    };
    let out = options.out.clone().unwrap_or_else(default_out);
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?;
    fs::write(&out, text + "\n").map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    print!("{}", table(&result));
    println!("\nresult: {}", out.display());
    if options.quick {
        let runs = result["runs"].as_array().map_or(&[][..], Vec::as_slice);
        if let Some(slow) = runs
            .iter()
            .find(|r| r["wall_s"].as_f64().is_none_or(|s| s > QUICK_LIMIT_S))
        {
            return Err(format!(
                "--quick took {} s with {} threads, over the {QUICK_LIMIT_S} s limit",
                slow["wall_s"], slow["threads"]
            ));
        }
    }
    Ok(())
}

/// Runs the gate once per [`DEFAULT_THREADS`] entry, each in a child
/// process with `RAYON_NUM_THREADS` set, and merges their results.
fn run_children(options: &Options) -> Result<Value, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find the xtask binary: {e}"))?;
    let dir = target_dir().join("bench-gate");
    let mut merged: Option<Value> = None;
    for threads in DEFAULT_THREADS {
        let out = dir.join(format!("threads-{threads}.json"));
        let child_options = Options {
            threads: Some(threads),
            out: Some(out.clone()),
            ..options.clone()
        };
        let mut cmd = Command::new(&exe);
        cmd.arg("bench-gate")
            .args(child_options.to_args())
            // For the record only: the child builds its own pool from --threads.
            .env("RAYON_NUM_THREADS", threads.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        eprintln!("bench-gate: running with {threads} threads");
        let status = cmd
            .status()
            .map_err(|e| format!("cannot run {}: {e}", exe.display()))?;
        if !status.success() {
            return Err(format!("the {threads}-thread run failed ({status})"));
        }
        let text =
            fs::read_to_string(&out).map_err(|e| format!("cannot read {}: {e}", out.display()))?;
        let child: Value = serde_json::from_str(&text)
            .map_err(|e| format!("{}: invalid result: {e}", out.display()))?;
        match &mut merged {
            None => merged = Some(child),
            Some(total) => {
                let runs = child["runs"].as_array().cloned().unwrap_or_default();
                if let Some(all) = total["runs"].as_array_mut() {
                    all.extend(runs);
                }
            }
        }
    }
    merged.ok_or_else(|| "no runs".to_owned())
}

/// The test network file, relative to the workspace root.
pub const TEST_NETWORK: &str = "assets/networks/test.toml";

/// The gate scenario: the first `config.sites` sensors of the test network
/// ([`TEST_NETWORK`], loaded through the scenario code), `config.days`
/// days from [`start`], numerical truth, the default `[engine]` settings,
/// no population filter and `catalog` as the recorded catalog. The top-up
/// is not part of the scenario: the engine gets the topped-up elements.
///
/// # Errors
///
/// A message if the network file cannot be read or is invalid.
pub fn scenario(config: &Config, catalog: CatalogRef) -> Result<Scenario, String> {
    let network = workspace_root().join(TEST_NETWORK);
    let name = network
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("{} has no UTF-8 file name", network.display()))?;
    let source = format!(
        r#"schema_version = 1
name = "bench-gate"
seed = {SEED}
start = "2026-12-01T00:00:00 UTC"
duration = "{days}d"

[catalog]
snapshot = "sample"

[truth]
model = "numerical"

[network]
include = ["{name}"]
"#,
        days = config.days
    );
    // A scenario file next to the network, so the include resolves.
    let wrapper = network.with_file_name("bench-gate.toml");
    let mut scenario = argus_io::scenario::parse(&source, &wrapper, &|include: &Path| {
        fs::read_to_string(include)
    })
    .map_err(|e| format!("{}: {e:?}", network.display()))?;
    debug_assert_eq!(scenario.start, start());
    scenario.sensors.truncate(config.sites);
    scenario.catalog = catalog;
    scenario.sha256 = argus_io::scenario::canonical_sha256(&scenario).map_err(|e| e.to_string())?;
    Ok(scenario)
}

/// The last component of `path`.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// What one full run counted.
struct Counts {
    rejected: usize,
    samples: u64,
    passes: usize,
}

/// Loads the data, then on a pool of `threads` threads times the full run
/// as `argus run` does it: population initialisation and the engine with
/// a no-op event sink, then the run files, the metrics and the report,
/// written to a temporary directory.
fn run_in_process(options: &Options, threads: usize) -> Result<Value, String> {
    let config = options.config();
    let data_dir = resolve_dir(None).map_err(|e| e.to_string())?;
    let files = locate(&data_dir, &Manifest::bundled()).map_err(|e| e.to_string())?;
    let env = Environment::load(&files.de440s, &files.pck, &files.earth_orientation)
        .map_err(|e| e.to_string())?;
    let data_files = [&files.de440s, &files.pck, &files.earth_orientation]
        .into_iter()
        .map(|path| {
            Ok((
                file_name(path),
                sha256_file(path).map_err(|e| e.to_string())?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let catalog_path = catalog_path(options, &data_dir)?;
    let catalog = argus_io::catalog::load(&catalog_path).map_err(|e| e.to_string())?;
    let population = top_up(&catalog.elements, config.objects);
    if population.elements.is_empty() {
        return Err(format!("{} holds no objects", catalog_path.display()));
    }
    let catalog_ref = if options.quick && options.catalog.is_none() {
        CatalogRef::Sample
    } else {
        CatalogRef::Snapshot {
            file: file_name(&catalog_path),
            sha256: Some(catalog.sha256.clone()),
        }
    };
    let scenario = scenario(&config, catalog_ref)?;
    let sensors = scenario.sensors.len();
    let info = RunInfo {
        argus_version: env!("CARGO_PKG_VERSION").to_owned(),
        scenario,
        catalog_file: file_name(&catalog_path),
        catalog_sha256: catalog.sha256.clone(),
        data_files,
    };
    let out_dir =
        tempfile::tempdir().map_err(|e| format!("cannot create a temporary directory: {e}"))?;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .map_err(|e| format!("cannot start {threads} threads: {e}"))?;

    let started = Instant::now();
    let counts = pool.install(|| -> Result<Counts, String> {
        let prepared = argus_engine::build(&info.scenario, &population.elements, &env)
            .map_err(|e| e.to_string())?;
        let (data, stats) = argus_engine::run_with_stats(prepared, &env, &mut |_: &Event| {})
            .map_err(|e| e.to_string())?;
        let timings = Timings {
            wall_s: started.elapsed().as_secs_f64(),
            threads,
            cpu: cpu_model(),
            os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        };
        let metrics = argus_metrics::compute(&data);
        let report = argus_io::report::render(&info, &metrics);
        write_run(out_dir.path(), &info, &data, &timings).map_err(|e| e.to_string())?;
        argus_io::report::write_report(out_dir.path(), &metrics, &report)
            .map_err(|e| e.to_string())?;
        Ok(Counts {
            rejected: data.objects.iter().filter(|o| o.rejected.is_some()).count(),
            samples: stats.samples,
            passes: data.passes.len(),
        })
    })?;
    let wall_s = started.elapsed().as_secs_f64();
    Ok(json!({
        "quick": options.quick,
        "catalog_path": catalog_path.display().to_string(),
        "catalog_sha256": catalog.sha256,
        "scenario_sha256": info.scenario.sha256,
        "start": info.scenario.start.to_string(),
        "days": config.days,
        "network": "test",
        "sensors": sensors,
        "objects": population.elements.len(),
        "catalog": population.catalog,
        "synthetic": population.synthetic,
        "cpu": cpu_model(),
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        "runs": [{
            "threads": threads,
            "wall_s": (wall_s * 1000.0).round() / 1000.0,
            "rejected": counts.rejected,
            "samples": counts.samples,
            "passes": counts.passes,
        }],
    }))
}

/// The ephemeris, frame and Earth-orientation data in `data_dir`, loaded.
pub(crate) fn environment(data_dir: &Path) -> Result<Environment, String> {
    let files = locate(data_dir, &Manifest::bundled()).map_err(|e| e.to_string())?;
    Environment::load(&files.de440s, &files.pck, &files.earth_orientation)
        .map_err(|e| e.to_string())
}

/// The first `count` sites of [`SITES`] as radars `test-00`, `test-01`, …
/// at sea level, with the gate's mask and range and no field-of-regard
/// limit.
///
/// # Errors
///
/// A message if a sensor cannot be built.
pub fn sensors(env: &Environment, count: usize) -> Result<Vec<AnySensor>, String> {
    SITES[..count.min(SITES.len())]
        .iter()
        .enumerate()
        .map(|(k, &(lat, lon))| {
            let name = format!("test-{k:02}");
            let site =
                Site::new(name.clone(), Deg(lat), Deg(lon), Km(0.0)).map_err(|e| e.to_string())?;
            Radar::new(
                env,
                SensorId(name),
                site,
                Deg(MIN_ELEVATION_DEG),
                Km(MAX_RANGE_KM),
                FieldOfRegard::ALL_SKY,
            )
            .map(AnySensor::Radar)
            .map_err(|e| e.to_string())
        })
        .collect()
}

/// The Markdown table of `result`: one row per run.
#[must_use]
pub fn table(result: &Value) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "bench-gate: full run of {} objects ({} catalog, {} synthetic), \
         {} sensors of the {} network, {} day(s) from {}, {} build",
        result["objects"],
        result["catalog"],
        result["synthetic"],
        result["sensors"],
        result["network"].as_str().unwrap_or("?"),
        result["days"],
        result["start"].as_str().unwrap_or("?"),
        result["build"].as_str().unwrap_or("?"),
    );
    let _ = writeln!(out, "CPU: {}", result["cpu"].as_str().unwrap_or("unknown"));
    out.push_str(
        "wall time: population initialisation, engine, run files, metrics and report \
         (data loading excluded)\n\n",
    );
    out.push_str("| threads | objects | rejected | samples | passes | wall (s) |\n");
    out.push_str("|--------:|--------:|---------:|--------:|-------:|---------:|\n");
    for run in result["runs"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {:.1} |",
            run["threads"],
            result["objects"],
            run["rejected"],
            run["samples"],
            run["passes"],
            run["wall_s"].as_f64().unwrap_or(f64::NAN),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use argus_core::scenario::{EngineSettings, PopulationFilter, TruthModel};

    use super::*;

    #[test]
    fn splitmix_is_deterministic_and_in_range() {
        let mut a = SplitMix64::new(SEED);
        let mut b = SplitMix64::new(SEED);
        for _ in 0..1000 {
            let x = a.next_unit();
            assert_eq!(x.to_bits(), b.next_unit().to_bits());
            assert!((0.0..1.0).contains(&x));
        }
        // Reference value of SplitMix64 for seed 0.
        assert_eq!(SplitMix64::new(0).next_u64(), 0xE220_A839_7B1D_CDAF);
    }

    #[test]
    fn top_up_fills_with_distinct_deterministic_copies() {
        let sample = workspace_root().join("assets/catalog/celestrak-sample.json");
        let catalog = argus_io::catalog::load(&sample)
            .unwrap_or_else(|e| panic!("{e}"))
            .elements;
        let n = catalog.len();
        let a = top_up(&catalog, 3 * n + 7);
        assert_eq!(
            (a.elements.len(), a.catalog, a.synthetic),
            (3 * n + 7, n, 2 * n + 7)
        );
        let ids: std::collections::BTreeSet<u64> = a.elements.iter().map(|e| e.norad_id).collect();
        assert_eq!(ids.len(), a.elements.len(), "NORAD ids are distinct");
        assert!(a.elements[n..].iter().all(|e| e.norad_id >= SYNTHETIC_BASE));
        let copy = &a.elements[n];
        assert_eq!(copy.inclination.to_bits(), catalog[0].inclination.to_bits());
        assert!((0.0..360.0).contains(&copy.mean_anomaly));
        assert!((0.0..360.0).contains(&copy.right_ascension));
        let b = top_up(&catalog, 3 * n + 7);
        assert!(a.elements.iter().zip(&b.elements).all(|(x, y)| {
            x.mean_anomaly.to_bits() == y.mean_anomaly.to_bits()
                && x.right_ascension.to_bits() == y.right_ascension.to_bits()
        }));
        let cut = top_up(&catalog, 10);
        assert_eq!(
            (cut.elements.len(), cut.catalog, cut.synthetic),
            (10, 10, 0)
        );
        assert_eq!(top_up(&[], 5).elements.len(), 0);
    }

    #[test]
    fn full_gate_refuses_a_debug_build() {
        let full = Options {
            catalog: Some(PathBuf::from("c.json")),
            threads: Some(8),
            ..Options::default()
        };
        assert_eq!(
            refuse_debug(&full, true).as_deref(),
            Some(
                "the full gate needs an optimised build; run \
                 `cargo run --release -p xtask -- bench-gate --catalog c.json --threads 8`"
            )
        );
        assert_eq!(refuse_debug(&full, false), None);
        let quick = Options {
            quick: true,
            ..Options::default()
        };
        assert_eq!(refuse_debug(&quick, true), None);
    }

    #[test]
    fn options_round_trip_through_args() {
        let o = Options {
            quick: true,
            catalog: Some(PathBuf::from("c.json")),
            threads: Some(3),
            out: Some(PathBuf::from("r.json")),
        };
        let args = o.to_args();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        assert_eq!(Options::parse(&args), Ok(o));
    }

    #[test]
    fn options_parse() {
        let o = Options::parse(&["--quick", "--threads", "4", "--catalog", "c.json"]);
        assert_eq!(
            o,
            Ok(Options {
                quick: true,
                catalog: Some(PathBuf::from("c.json")),
                threads: Some(4),
                out: None,
            })
        );
        assert!(Options::parse(&["--threads", "0"]).is_err());
        assert!(Options::parse(&["--threads"]).is_err());
        assert!(Options::parse(&["--bogus"]).is_err());
    }

    #[test]
    fn scenario_is_the_test_network_over_the_gate_period() {
        let full = scenario(&Options::default().config(), CatalogRef::Sample)
            .unwrap_or_else(|e| panic!("{e}"));
        let ids: Vec<&str> = full.sensors.iter().map(|s| s.id.0.as_str()).collect();
        let expected: Vec<String> = (0..FULL_SITES).map(|k| format!("test-{k:02}")).collect();
        assert_eq!(ids, expected);
        for (spec, &(lat, lon)) in full.sensors.iter().zip(&SITES) {
            assert_eq!((spec.latitude.0, spec.longitude.0), (lat, lon));
            assert_eq!(spec.min_elevation.0, MIN_ELEVATION_DEG);
            assert_eq!(spec.max_range.map(|r| r.0), Some(MAX_RANGE_KM));
        }
        assert_eq!(full.start, start());
        assert_eq!(full.duration.0, f64::from(FULL_DAYS) * 86_400.0);
        assert_eq!(full.truth, TruthModel::Numerical);
        assert_eq!(full.engine, EngineSettings::default());
        assert_eq!(full.population, PopulationFilter::default());
        assert_eq!(full.catalog, CatalogRef::Sample);
        assert_eq!(
            Some(full.sha256.clone()),
            argus_io::scenario::canonical_sha256(&full).ok()
        );

        let snapshot = CatalogRef::Snapshot {
            file: "c.json".to_owned(),
            sha256: Some("ab".to_owned()),
        };
        let quick = Options {
            quick: true,
            ..Options::default()
        };
        let quick = scenario(&quick.config(), snapshot.clone()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(quick.sensors.len(), QUICK_SITES);
        assert_eq!(quick.sensors[..], full.sensors[..QUICK_SITES]);
        assert_eq!(quick.duration.0, f64::from(QUICK_DAYS) * 86_400.0);
        assert_eq!(quick.catalog, snapshot);
        assert_ne!(quick.sha256, full.sha256);
        assert_eq!(
            Some(quick.sha256.clone()),
            argus_io::scenario::canonical_sha256(&quick).ok()
        );
    }

    #[test]
    fn table_has_one_row_per_run() {
        let result = json!({
            "objects": 40000,
            "catalog": 33015,
            "synthetic": 6985,
            "sensors": 20,
            "network": "test",
            "days": 7,
            "start": "2026-12-01T00:00:00 UTC",
            "build": "release",
            "cpu": "Some CPU",
            "runs": [
                {"threads": 8, "rejected": 35, "samples": 1_044_023_184_u64,
                 "passes": 123_456, "wall_s": 61.234},
                {"threads": 20, "rejected": 35, "samples": 1_044_023_184_u64,
                 "passes": 123_456, "wall_s": 40.04},
            ],
        });
        assert_eq!(
            table(&result),
            "bench-gate: full run of 40000 objects (33015 catalog, 6985 synthetic), \
             20 sensors of the test network, 7 day(s) from 2026-12-01T00:00:00 UTC, release build\n\
             CPU: Some CPU\n\
             wall time: population initialisation, engine, run files, metrics and report \
             (data loading excluded)\n\
             \n\
             | threads | objects | rejected | samples | passes | wall (s) |\n\
             |--------:|--------:|---------:|--------:|-------:|---------:|\n\
             | 8 | 40000 | 35 | 1044023184 | 123456 | 61.2 |\n\
             | 20 | 40000 | 35 | 1044023184 | 123456 | 40.0 |\n"
        );
    }

    #[test]
    fn sites_follow_the_table_rule() {
        for (k, &(lat, lon)) in SITES.iter().enumerate() {
            let k = f64::from(u8::try_from(k).unwrap_or(u8::MAX));
            assert!((lon - (-180.0 + 18.0 * k)).abs() < 1e-12);
            assert!((lat.abs() - 35.0).abs() < 1e-12);
        }
        assert!(SITES.windows(2).all(|w| (w[0].0 + w[1].0).abs() < 1e-12));
    }
}
