//! `argus run`: simulate a scenario and write its run directory.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use argus_astro::Environment;
use argus_core::Epoch;
use argus_core::run::RunData;
use argus_io::catalog::Catalog;
use argus_io::data::{Manifest, locate};
use argus_io::run::{RUN_JSON, RunInfo, Timings, is_run_file, write_run};
use argus_io::scenario::Scenario;
use argus_io::time::utc;
use clap::Args;

use super::{Global, Out};
use crate::error::{CliError, CoverageData};
use crate::progress::Progress;

/// The directory that holds the default output directories.
const RUNS_DIR: &str = "runs";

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
    /// Replace `--out` if it exists. Only an empty directory, an Argus run
    /// directory (one with `run.json`) or what a failed run left is
    /// replaced, never the current directory or one containing it. The
    /// whole directory goes, including any `compare-*` comparisons that
    /// `argus report` wrote into it.
    #[arg(long)]
    force: bool,
}

/// Runs `argus run …`: loads the scenario and its catalog, simulates it,
/// and writes the run files, `metrics.json` and the reports.
///
/// # Errors
///
/// [`CliError::Scenario`] for an invalid scenario, [`CliError::OutExists`],
/// [`CliError::NotRunDir`] or [`CliError::OutIsFile`] if `--out` may not be
/// (re)placed, data and catalog errors naming the missing file and its fix,
/// [`CliError::NotCovered`] if the data do not cover the scenario period,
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
    let (catalog, catalog_file) = argus_io::catalog::resolve(&scenario.catalog, &data_dir)?;
    let files = locate(&data_dir, &Manifest::bundled())?;
    let data_files = files.hashes()?;
    if !global.quiet {
        eprintln!(
            "scenario {}: {}, {}; catalog {catalog_file}",
            scenario.name,
            super::scenario::sensor_count(&scenario),
            super::scenario::period(&scenario)
        );
    }
    let env = Environment::load(&files.de440s, &files.pck, &files.earth_orientation)?;
    check_coverage(&scenario, &env)?;

    // The line would garble a log, so it is drawn only on a terminal.
    let progress = !global.quiet && std::io::stderr().is_terminal();
    let started = Instant::now();
    let (data, threads) = simulate(&scenario, &catalog, &env, args.threads, progress)?;
    let wall_s = started.elapsed().as_secs_f64();

    let info = RunInfo {
        argus_version: env!("CARGO_PKG_VERSION").to_owned(),
        scenario,
        catalog_file,
        catalog_sha256: catalog.sha256,
        data_files,
    };
    let timings = Timings::on_this_host(wall_s, threads);
    let metrics = argus_metrics::compute(&data);
    let report = argus_io::report::render(&info, &metrics);

    replace_out(&out_dir, args.force)?;
    write_run(&out_dir, &info, &data, &timings)?;
    argus_io::report::write_report(&out_dir, &metrics, &report)?;

    let mut out = Out::new();
    out.line(format_args!("run directory: {}", out_dir.display()))?;
    out.line(format_args!(
        "objects: {} ({} rejected)",
        metrics.objects, metrics.rejected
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

/// Fails if the Earth-orientation data or the ephemeris do not cover the
/// whole scenario period, before anything is simulated.
fn check_coverage(scenario: &Scenario, env: &Environment) -> Result<(), CliError> {
    let start = scenario.start;
    let end = scenario.start + scenario.duration.0;
    // The ephemeris first: newer Earth-orientation data cannot fix a
    // period past the end of the ephemeris.
    for (data, (from, to)) in [
        (CoverageData::Ephemeris, env.ephemeris_span()),
        (CoverageData::EarthOrientation, env.earth_orientation_span()),
    ] {
        if start < from || end > to {
            return Err(CliError::NotCovered {
                data,
                period: super::scenario::period(scenario),
                covered: format!("{} to {}", utc(from), utc(to)),
                late: end > to,
            });
        }
    }
    Ok(())
}

/// Builds and runs the scenario on a pool of `threads` workers, or on the
/// global pool, with a progress line if `progress`; returns the results and
/// the pool size used.
fn simulate(
    scenario: &Scenario,
    catalog: &Catalog,
    env: &Environment,
    threads: Option<u16>,
    progress: bool,
) -> Result<(RunData, usize), CliError> {
    let go = || -> Result<(RunData, usize), CliError> {
        let prepared = argus_engine::build(scenario, &catalog.elements, env)?;
        let mut line = progress.then(|| Progress::start(prepared.window_count()));
        let data = argus_engine::run(prepared, env, &mut |event: &argus_engine::Event| {
            if let (Some(line), argus_engine::Event::WindowStart { .. }) = (&mut line, event) {
                line.window_done();
            }
        })?;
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

/// Refuses an existing `dir` that `--force` could not replace (a file, or
/// a directory that is neither empty nor a run directory), any other
/// existing `dir` without `force`, and the current directory or an ancestor
/// of it. Touches nothing.
fn check_out(dir: &Path, force: bool) -> Result<(), CliError> {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return Ok(());
    };
    if meta.is_file() {
        return Err(CliError::OutIsFile(dir.to_path_buf()));
    }
    if !replaceable(dir) {
        return Err(CliError::NotRunDir(dir.to_path_buf()));
    }
    if !force {
        return Err(CliError::OutExists(dir.to_path_buf()));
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

/// Whether `dir` is a real directory (not a symbolic link) that is empty,
/// holds a `run.json`, or holds only what a failed run leaves behind:
/// plain files that [`is_run_file`] accepts.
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
        assert!(check_out(&dir.path().join("absent"), false).is_ok());
        assert!(matches!(
            check_out(dir.path(), false),
            Err(CliError::OutExists(_))
        ));
        for force in [false, true] {
            assert!(matches!(
                check_out(&dir.path().join("marker"), force),
                Err(CliError::OutIsFile(_))
            ));
            assert!(matches!(
                check_out(failed.path(), force),
                Err(CliError::NotRunDir(_))
            ));
        }
    }
}
