//! `argus run`: simulate a scenario and write its run directory.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use argus_astro::Environment;
use argus_core::Epoch;
use argus_core::run::RunData;
use argus_io::catalog::Catalog;
use argus_io::data::{Manifest, locate, sha256_file};
use argus_io::run::{
    METRICS_JSON, OBJECTS_PARQUET, PASSES_PARQUET, REPORT_HTML, REPORT_MD, RUN_JSON, RunInfo,
    TIMINGS_JSON, Timings, write_run,
};
use argus_io::scenario::{CatalogRef, Scenario};
use clap::Args;

use super::{Global, Out};
use crate::error::CliError;

/// The directory that holds the default output directories.
const RUNS_DIR: &str = "runs";
/// The file name recorded for the bundled sample catalog.
const SAMPLE_FILE: &str = "celestrak-sample.json";
/// The data directory's snapshot subdirectory.
const SNAPSHOT_DIR: &str = "snapshots";

/// `argus run …`.
#[derive(Debug, Args)]
pub(crate) struct RunArgs {
    /// The scenario file (TOML).
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// The run directory to create (default:
    /// `runs/<scenario name>-<UTC start of execution, YYYYMMDDTHHMMSSZ>`).
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// The number of worker threads [default: one per CPU]. The results do
    /// not depend on it.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..))]
    threads: Option<u16>,
    /// Replace `--out` if it exists. Only an empty directory or an Argus
    /// run directory (one with `run.json`) is replaced, never the current
    /// directory or one containing it. The whole directory goes, including
    /// any `compare-*` comparisons that `argus report` wrote into it.
    #[arg(long)]
    force: bool,
}

/// Runs `argus run …`: loads the scenario and its catalog, simulates it,
/// and writes the run files, `metrics.json` and the reports.
///
/// # Errors
///
/// [`CliError::Scenario`] for an invalid scenario, [`CliError::OutExists`]
/// or [`CliError::NotRunDir`] if `--out` may not be (re)placed, data and
/// catalog errors naming the missing file and its fix,
/// [`CliError::Engine`] if the simulation fails and
/// [`CliError::RunFile`] if the run directory cannot be written.
pub(crate) fn run(args: &RunArgs, global: Global<'_>) -> Result<ExitCode, CliError> {
    let scenario = argus_io::scenario::load(&args.file)?;
    let out_dir = match &args.out {
        Some(dir) => dir.clone(),
        None => default_out(&scenario.name, now()?),
    };
    check_out(&out_dir, args.force)?;

    let data_dir = global.data_dir()?;
    let (catalog, catalog_file) = load_catalog(&scenario.catalog, &data_dir)?;
    let files = locate(&data_dir, &Manifest::bundled())?;
    let data_files = [&files.de440s, &files.pck, &files.earth_orientation]
        .into_iter()
        .map(|path| Ok((file_name(path), sha256_file(path)?)))
        .collect::<Result<Vec<_>, CliError>>()?;
    if !global.quiet {
        eprintln!(
            "scenario {}: {}, {}; catalog {catalog_file}",
            scenario.name,
            super::scenario::sensor_count(&scenario),
            super::scenario::period(&scenario)
        );
    }
    let env = Environment::load(&files.de440s, &files.pck, &files.earth_orientation)?;

    let started = Instant::now();
    let (data, threads) = simulate(&scenario, &catalog, &env, args.threads)?;
    let wall_s = started.elapsed().as_secs_f64();

    let info = RunInfo {
        argus_version: env!("CARGO_PKG_VERSION").to_owned(),
        scenario,
        catalog_file,
        catalog_sha256: catalog.sha256.clone(),
        data_files,
    };
    let timings = Timings {
        wall_s,
        threads,
        cpu: cpu_model(),
        os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
    };
    let metrics = argus_metrics::compute(&data);
    let report = argus_io::report::render(&info, &metrics);

    replace_out(&out_dir, args.force)?;
    write_run(&out_dir, &info, &data, &timings)?;
    argus_io::report::write_report(&out_dir, &metrics, &report)?;

    let rejected = data.objects.iter().filter(|o| o.rejected.is_some()).count();
    let mut out = Out::new();
    out.line(format_args!("run directory: {}", out_dir.display()))?;
    out.line(format_args!(
        "objects: {} ({rejected} rejected)",
        data.objects.len()
    ))?;
    out.line(format_args!("passes: {}", data.passes.len()))?;
    out.line(format_args!(
        "seen: {:.1} % of objects",
        100.0 * metrics.all.seen_share
    ))?;
    out.flush()?;
    if !global.quiet {
        eprintln!("simulated in {wall_s:.1} s on {threads} threads");
    }
    Ok(ExitCode::SUCCESS)
}

/// Builds and runs the scenario on a pool of `threads` workers, or on the
/// global pool; returns the results and the pool size used.
fn simulate(
    scenario: &Scenario,
    catalog: &Catalog,
    env: &Environment,
    threads: Option<u16>,
) -> Result<(RunData, usize), CliError> {
    let go = || -> Result<(RunData, usize), CliError> {
        let prepared = argus_engine::build(scenario, &catalog.elements, env)?;
        let data = argus_engine::run(prepared, env, &mut |_: &argus_engine::Event| {})?;
        Ok((data, rayon::current_num_threads()))
    };
    match threads {
        None => go(),
        Some(n) => {
            let threads = usize::from(n);
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .map_err(|e| CliError::Threads {
                    threads,
                    reason: e.to_string(),
                })?
                .install(go)
        }
    }
}

/// The scenario's catalog and the file name recorded for it in `run.json`.
///
/// # Errors
///
/// [`CliError::SnapshotName`] if the snapshot is not a plain file name,
/// [`CliError::MissingCatalogSnapshot`] if it is absent,
/// [`CliError::Catalog`] if it cannot be loaded and
/// [`CliError::CatalogHash`] if its SHA-256 differs from the scenario's.
fn load_catalog(catalog: &CatalogRef, data_dir: &Path) -> Result<(Catalog, String), CliError> {
    match catalog {
        CatalogRef::Sample => {
            let catalog = argus_io::catalog::bundled_sample()?;
            let name = catalog
                .path
                .file_name()
                .map_or_else(|| SAMPLE_FILE.to_owned(), |n| n.to_string_lossy().into());
            Ok((catalog, name))
        }
        CatalogRef::Snapshot { file, sha256 } => {
            // The scenario parser already refuses these; a scenario built
            // in code must not reach outside the snapshot directory either.
            if file.is_empty() || file.contains(['/', '\\']) || file == "." || file == ".." {
                return Err(CliError::SnapshotName(file.clone()));
            }
            let path = data_dir.join(SNAPSHOT_DIR).join(file);
            if !path.is_file() {
                return Err(CliError::MissingCatalogSnapshot(path));
            }
            let catalog = argus_io::catalog::load(&path)?;
            if let Some(expected) = sha256
                && !expected.eq_ignore_ascii_case(&catalog.sha256)
            {
                return Err(CliError::CatalogHash {
                    file: file.clone(),
                    expected: expected.clone(),
                    actual: catalog.sha256,
                });
            }
            Ok((catalog, file.clone()))
        }
    }
}

/// Refuses an existing `dir` without `force`, and with `force` one that is
/// neither empty nor a run directory, or that is the current directory or
/// an ancestor of it. Touches nothing.
fn check_out(dir: &Path, force: bool) -> Result<(), CliError> {
    if !dir.exists() && !dir.is_symlink() {
        return Ok(());
    }
    if !force {
        return Err(CliError::OutExists(dir.to_path_buf()));
    }
    if !replaceable(dir) {
        return Err(CliError::NotRunDir(dir.to_path_buf()));
    }
    // Removing the current directory (`--out .`) would delete its contents
    // and then fail on the directory itself, losing the old run.
    let canonical = std::fs::canonicalize(dir).map_err(|source| CliError::Replace {
        path: dir.to_path_buf(),
        source,
    })?;
    let cwd = std::env::current_dir()
        .and_then(std::fs::canonicalize)
        .map_err(|source| CliError::Replace {
            path: dir.to_path_buf(),
            source,
        })?;
    if cwd.starts_with(&canonical) {
        return Err(CliError::OutContainsCwd(dir.to_path_buf()));
    }
    Ok(())
}

/// The files a run directory can hold, as `write_run` and the reports
/// write them.
const RUN_FILES: [&str; 7] = [
    RUN_JSON,
    OBJECTS_PARQUET,
    PASSES_PARQUET,
    TIMINGS_JSON,
    METRICS_JSON,
    REPORT_MD,
    REPORT_HTML,
];

/// Whether `dir` is a real directory (not a symbolic link) that is empty,
/// holds a `run.json`, or holds only what a failed run leaves behind:
/// plain files named as run files or as their temporary files
/// (`.<run file>.<digits>.tmp`).
fn replaceable(dir: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    if dir.join(RUN_JSON).is_file() {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.into_iter().all(|entry| {
        entry.is_ok_and(|entry| {
            entry.file_type().is_ok_and(|t| t.is_file())
                && entry.file_name().to_str().is_some_and(is_run_file)
        })
    })
}

/// Whether `name` is a run file or the temporary file of one.
fn is_run_file(name: &str) -> bool {
    RUN_FILES.contains(&name)
        || name
            .strip_prefix('.')
            .and_then(|rest| rest.strip_suffix(".tmp"))
            .and_then(|rest| rest.rsplit_once('.'))
            .is_some_and(|(file, pid)| {
                RUN_FILES.contains(&file)
                    && !pid.is_empty()
                    && pid.bytes().all(|b| b.is_ascii_digit())
            })
}

/// Removes `dir` before the new run is written, if `--force` allows it.
/// Checked again here: the directory may have changed during the run.
fn replace_out(dir: &Path, force: bool) -> Result<(), CliError> {
    check_out(dir, force)?;
    if force && replaceable(dir) {
        std::fs::remove_dir_all(dir).map_err(|source| CliError::Replace {
            path: dir.to_path_buf(),
            source,
        })?;
    }
    Ok(())
}

/// `runs/<slug of name>-<YYYYMMDDTHHMMSSZ of now>`.
fn default_out(name: &str, now: Epoch) -> PathBuf {
    let (y, mo, d, h, mi, s, _) = now.to_gregorian_utc();
    Path::new(RUNS_DIR).join(format!(
        "{}-{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z",
        slug(name)
    ))
}

/// `name` made safe as a file name: lowercase ASCII letters and digits,
/// every other run of characters one `-`, no leading or trailing `-`;
/// `run` if nothing is left.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "run".to_owned()
    } else {
        out
    }
}

/// The last component of `path`.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// The CPU model from `/proc/cpuinfo`, where readable.
fn cpu_model() -> Option<String> {
    let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    info.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.trim() == "model name")
        .map(|(_, value)| value.trim().to_owned())
        .filter(|model| !model.is_empty())
}

/// The current time.
fn now() -> Result<Epoch, CliError> {
    Epoch::now().map_err(|e| CliError::Clock(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_is_file_system_safe() {
        assert_eq!(slug("baseline"), "baseline");
        assert_eq!(slug("Plus Australia (v2)"), "plus-australia-v2");
        assert_eq!(slug("--a__b--"), "a-b");
        assert_eq!(slug("../../etc"), "etc");
        assert_eq!(slug("Zażółć"), "za");
        assert_eq!(slug("ŁÓDŹ"), "d");
        assert_eq!(slug("żółć"), "run");
        assert_eq!(slug(""), "run");
    }

    #[test]
    fn default_out_is_name_and_utc_stamp() {
        let t = Epoch::from_gregorian_utc_hms(2026, 12, 1, 9, 5, 7);
        assert_eq!(
            default_out("My Run", t),
            Path::new("runs").join("my-run-20261201T090507Z")
        );
    }

    #[test]
    fn only_empty_or_run_directories_are_replaceable() {
        let dir = tempfile::tempdir().unwrap();
        assert!(replaceable(dir.path()));
        std::fs::write(dir.path().join("marker"), "").unwrap();
        assert!(!replaceable(dir.path()));
        std::fs::write(dir.path().join(RUN_JSON), "{}").unwrap();
        assert!(replaceable(dir.path()));
        assert!(!replaceable(&dir.path().join("marker")));
        // What a failed run leaves: run files and their temporary files.
        let failed = tempfile::tempdir().unwrap();
        for name in ["objects.parquet", ".passes.parquet.4242.tmp"] {
            std::fs::write(failed.path().join(name), "").unwrap();
        }
        assert!(replaceable(failed.path()));
        std::fs::create_dir(failed.path().join("timings.json")).unwrap();
        assert!(!replaceable(failed.path()), "a directory is not a run file");
        for name in [
            ".objects.parquet.tmp",
            ".objects.parquet.12a.tmp",
            ".other.json.1.tmp",
            "objects.parquet.1.tmp",
            "notes.txt",
        ] {
            assert!(!is_run_file(name), "{name}");
        }
        assert!(is_run_file(".run.json.7.tmp"));
        assert!(check_out(&dir.path().join("absent"), false).is_ok());
        assert!(matches!(
            check_out(dir.path(), false),
            Err(CliError::OutExists(_))
        ));
    }
}
