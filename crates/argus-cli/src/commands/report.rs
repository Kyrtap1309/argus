//! `argus report`: rebuild a run's reports, or compare two runs.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use argus_io::run::RUN_JSON;
use clap::Args;

use super::Out;
use crate::error::CliError;

/// `argus report …`.
#[derive(Debug, Args)]
pub(crate) struct ReportArgs {
    /// The run directory (A in a comparison).
    #[arg(value_name = "RUN_DIR")]
    run_dir: PathBuf,
    /// A second run directory (B) to compare with.
    #[arg(long, value_name = "RUN_DIR")]
    compare: Option<PathBuf>,
    /// Where to write the comparison (default: `<RUN_DIR>/compare-<name of
    /// the --compare directory>`). Its `comparison.json`, `report.md` and
    /// `report.html` are replaced; a run directory is refused.
    #[arg(long, value_name = "DIR", requires = "compare")]
    out: Option<PathBuf>,
}

/// Runs `argus report …`. The metrics are recomputed from the run's
/// Parquet files.
///
/// Without `--compare`, rewrites the run's `metrics.json`, `report.md` and
/// `report.html`. With it, writes `comparison.json`, `report.md` and
/// `report.html` into the output directory, replacing those three files
/// if they exist (they are regenerable), prints the headline differences
/// to stdout and the warnings about differing inputs to stderr. An output directory that is itself a run
/// directory (has `run.json`) is refused.
///
/// # Errors
///
/// [`CliError::RunFile`] if a run directory cannot be read or the output
/// cannot be written, [`CliError::CompareIntoRun`] if the comparison would
/// go into a run directory.
pub(crate) fn run(args: &ReportArgs) -> Result<ExitCode, CliError> {
    let (info_a, data_a) = argus_io::run::read_run(&args.run_dir)?;
    let metrics_a = argus_metrics::compute(&data_a);
    let mut out = Out::new();
    let Some(other) = &args.compare else {
        let report = argus_io::report::render(&info_a, &metrics_a);
        argus_io::report::write_report(&args.run_dir, &metrics_a, &report)?;
        out.line(format_args!("report written to {}", args.run_dir.display()))?;
        out.flush()?;
        return Ok(ExitCode::SUCCESS);
    };
    let out_dir = args
        .out
        .clone()
        .unwrap_or_else(|| args.run_dir.join(format!("compare-{}", base_name(other))));
    // A comparison written into a run directory would replace that run's
    // reports and leave its metrics.json describing something else.
    if out_dir.join(RUN_JSON).exists() {
        return Err(CliError::CompareIntoRun(out_dir));
    }
    let (info_b, data_b) = argus_io::run::read_run(other)?;
    let metrics_b = argus_metrics::compute(&data_b);
    let comparison = argus_metrics::compare(&metrics_a, &metrics_b);
    let report =
        argus_io::report::render_compare((&info_a, &metrics_a), (&info_b, &metrics_b), &comparison);
    for warning in &report.warnings {
        eprintln!("warning: {warning}");
    }
    argus_io::report::write_compare_report(&out_dir, &comparison, &report)?;
    out.line(format_args!("comparison written to {}", out_dir.display()))?;
    for line in argus_io::report::headline(&comparison) {
        out.line(format_args!("{line}"))?;
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

/// The last component of `dir`, resolving `.` and `..`; `other` if there is
/// none.
fn base_name(dir: &Path) -> String {
    let named = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    named(dir)
        .or_else(|| std::fs::canonicalize(dir).ok().as_deref().and_then(named))
        .unwrap_or_else(|| "other".to_owned())
}
