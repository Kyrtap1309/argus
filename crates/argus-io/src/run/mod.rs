//! Run directories (spec §4): the files a run leaves behind.
//!
//! [`write_run`] writes
//!
//! - `run.json`, last, as the mark of a complete run: what was run
//!   ([`RunInfo`]), the simulated period and the sensors in resolved form,
//!   so a report needs no scenario files;
//! - `objects.parquet`: the population, one row per object, in NORAD id
//!   order;
//! - `passes.parquet`: every pass, in [`argus_core::pass::Pass::sort_key`]
//!   order;
//! - `timings.json`: wall time and hardware ([`Timings`]).
//!
//! [`crate::report::write_report`] later adds `metrics.json`, `report.md`
//! and `report.html`. [`write_run`] removes those three if an earlier run
//! left them, since they would describe other data.
//!
//! Every file is written to a temporary file in the same directory and then
//! renamed over its final name, so a reader never sees a half-written file.
//!
//! Every file but `timings.json` is a function of the run's inputs only, so
//! it is byte-identical across rewrites and thread counts (ADR 0007): no
//! timestamps, paths or host names, and Parquet's `created_by` is the
//! crate's fixed default. Times are `i64` TAI nanoseconds since J1900.
//!
//! [`write_run`] checks those orders and does not sort: out-of-order input
//! is a defect upstream and is reported as [`RunFileError::Unsorted`].
//! [`read_run`] reads the first three back.

pub(crate) mod json;
mod parquet;

use std::collections::BTreeSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use argus_core::Epoch;
use argus_core::id::NoradId;
use argus_core::run::{RunData, SensorRecord};
use serde::{Deserialize, Serialize};

use crate::scenario::Scenario;

/// The name of the run description.
pub const RUN_JSON: &str = "run.json";
/// The name of the population table.
pub const OBJECTS_PARQUET: &str = "objects.parquet";
/// The name of the pass table.
pub const PASSES_PARQUET: &str = "passes.parquet";
/// The name of the wall-time and hardware record.
pub const TIMINGS_JSON: &str = "timings.json";
/// The name of the metrics file, written by [`crate::report::write_report`].
pub const METRICS_JSON: &str = "metrics.json";
/// The name of the Markdown report, written by
/// [`crate::report::write_report`].
pub const REPORT_MD: &str = "report.md";
/// The name of the HTML report, written by [`crate::report::write_report`].
pub const REPORT_HTML: &str = "report.html";

/// The name of a comparison's metrics, written by
/// [`crate::report::write_compare_report`].
pub const COMPARISON_JSON: &str = "comparison.json";

/// Every file a run directory can hold.
pub const RUN_FILES: [&str; 7] = [
    RUN_JSON,
    OBJECTS_PARQUET,
    PASSES_PARQUET,
    TIMINGS_JSON,
    METRICS_JSON,
    REPORT_MD,
    REPORT_HTML,
];

/// Whether `name` is one of [`RUN_FILES`] or the temporary file an
/// interrupted write of one leaves behind.
#[must_use]
pub fn is_run_file(name: &str) -> bool {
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

/// The files derived from a run's results; [`write_run`] removes stale ones.
const DERIVED: [&str; 3] = [METRICS_JSON, REPORT_MD, REPORT_HTML];

/// What was run: everything but the results, the timings and the hardware.
#[derive(Debug, Clone, PartialEq)]
pub struct RunInfo {
    /// The version of Argus that made the run.
    pub argus_version: String,
    /// The resolved scenario.
    pub scenario: Scenario,
    /// The catalog file the population came from (a file name, not a path).
    pub catalog_file: String,
    /// The catalog file's SHA-256, lowercase hex.
    pub catalog_sha256: String,
    /// The name and SHA-256 of each pinned and Earth-orientation file used.
    pub data_files: Vec<(String, String)>,
}

/// How long a run took and on what. The only run file that may differ
/// between two runs of the same scenario.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timings {
    /// Wall-clock time of the run, in seconds.
    pub wall_s: f64,
    /// The number of worker threads.
    pub threads: usize,
    /// The CPU model, if known.
    pub cpu: Option<String>,
    /// The operating system.
    pub os: String,
}

impl Timings {
    /// The timings of a run on this machine.
    #[must_use]
    pub fn on_this_host(wall_s: f64, threads: usize) -> Self {
        Self {
            wall_s,
            threads,
            cpu: cpu_model(),
            os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        }
    }
}

/// The CPU model from `/proc/cpuinfo`, where readable.
#[must_use]
pub fn cpu_model() -> Option<String> {
    let info = fs::read_to_string("/proc/cpuinfo").ok()?;
    info.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.trim() == "model name")
        .map(|(_, value)| value.trim().to_owned())
        .filter(|model| !model.is_empty())
}

/// An error while writing or reading a run directory.
#[derive(Debug, thiserror::Error)]
pub enum RunFileError {
    /// The run directory cannot be created.
    #[error("cannot create run directory {}", path.display())]
    CreateDir {
        /// The directory.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// A file cannot be written.
    #[error("cannot write {}", path.display())]
    Write {
        /// The file.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// A stale file of an earlier run cannot be removed.
    #[error("cannot remove stale {}", path.display())]
    Remove {
        /// The file.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// A file cannot be read.
    #[error("cannot read {}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// A JSON file cannot be written or is not valid.
    #[error("{}: invalid JSON", path.display())]
    Json {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: serde_json::Error,
    },
    /// A Parquet file cannot be written or read.
    #[error("{}: Parquet error", path.display())]
    Parquet {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: ::parquet::errors::ParquetError,
    },
    /// A file is readable but its contents are not a valid run file.
    #[error("{}: {message}", path.display())]
    Invalid {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        message: String,
    },
    /// A pass names a sensor that `run.json` does not list.
    #[error("{}: unknown sensor id {id:?}", path.display())]
    UnknownSensor {
        /// The pass table.
        path: PathBuf,
        /// The sensor id.
        id: String,
    },
    /// The scenario in `run.json` does not match its stored hash: the file
    /// was edited or corrupted.
    #[error("{}: scenario sha256 {stored} does not match its contents ({computed})", path.display())]
    ScenarioHash {
        /// The run description.
        path: PathBuf,
        /// The hash stored in the file.
        stored: String,
        /// The hash of the stored scenario.
        computed: String,
    },
    /// A time does not fit a file time (`i64` TAI nanoseconds since J1900,
    /// about 1608 to 2192).
    #[error("time {time} is out of the range of i64 TAI nanoseconds since J1900")]
    TimeOutOfRange {
        /// The time.
        time: Epoch,
    },
    /// The objects are not in strictly increasing NORAD id order, or the
    /// passes not in strictly increasing [`argus_core::pass::Pass::sort_key`]
    /// order.
    #[error("{what} {index} and {} are out of order", index + 1)]
    Unsorted {
        /// `objects` or `passes`.
        what: &'static str,
        /// The position of the first element of the out-of-order pair.
        index: usize,
    },
    /// A pass's sensor index is not a position in the run's sensor list.
    #[error("a pass of {norad} has sensor index {index}, but the run has {count} sensors")]
    SensorIndex {
        /// The object of the pass.
        norad: NoradId,
        /// The sensor index.
        index: u16,
        /// The number of sensors.
        count: usize,
    },
}

/// Writes `objects.parquet`, `passes.parquet`, `timings.json` and, last,
/// `run.json` into `dir`, creating it if needed and replacing files of
/// those names. Each file is replaced atomically. A `run.json`,
/// `metrics.json`, `report.md` or `report.html` left by an earlier run is
/// removed first, so if writing fails part-way the directory has no
/// `run.json` and is not taken for a run.
///
/// # Errors
///
/// [`RunFileError`] if the objects or passes are out of order
/// ([`RunFileError::Unsorted`]), two sensors share an id, a time is out of
/// range, a pass names a sensor index beyond `data.sensors`, or a file
/// cannot be written.
pub fn write_run(
    dir: &Path,
    info: &RunInfo,
    data: &RunData,
    timings: &Timings,
) -> Result<(), RunFileError> {
    check_sorted(data)?;
    let run_json = dir.join(RUN_JSON);
    check_sensor_ids(&run_json, &data.sensors)?;
    fs::create_dir_all(dir).map_err(|source| RunFileError::CreateDir {
        path: dir.to_path_buf(),
        source,
    })?;
    // `run.json` marks a complete run: an earlier one goes first and the
    // new one is written last, so a failure part-way leaves a directory
    // that `read_run` refuses rather than one that mixes two runs.
    let run_json_bytes = json::run_json(&run_json, info, data)?;
    for name in std::iter::once(RUN_JSON).chain(DERIVED) {
        remove_stale(&dir.join(name))?;
    }
    let objects = dir.join(OBJECTS_PARQUET);
    write_file(&objects, parquet::objects(&objects, &data.objects)?)?;
    let passes = dir.join(PASSES_PARQUET);
    write_file(
        &passes,
        parquet::passes(&passes, &data.passes, &data.sensors)?,
    )?;
    let timings_json = dir.join(TIMINGS_JSON);
    write_file(&timings_json, json::timings_json(&timings_json, timings)?)?;
    write_file(&run_json, run_json_bytes)
}

/// Reads the run in `dir`: [`RunInfo`] and the [`RunData`] of `run.json`,
/// `objects.parquet` and `passes.parquet`. `timings.json` is not read.
///
/// # Errors
///
/// [`RunFileError`] if a file is missing, unreadable or invalid, the
/// scenario does not match its stored hash
/// ([`RunFileError::ScenarioHash`]), or a pass names a sensor id that
/// `run.json` does not list ([`RunFileError::UnknownSensor`]).
pub fn read_run(dir: &Path) -> Result<(RunInfo, RunData), RunFileError> {
    let run_json = dir.join(RUN_JSON);
    let (info, start, end, sensors) = json::read_run_json(&run_json, &read_file(&run_json)?)?;
    check_sensor_ids(&run_json, &sensors)?;
    let objects = parquet::read_objects(&dir.join(OBJECTS_PARQUET))?;
    let passes = parquet::read_passes(&dir.join(PASSES_PARQUET), &sensors)?;
    Ok((
        info,
        RunData {
            start,
            end,
            objects,
            sensors,
            passes,
        },
    ))
}

/// Checks the orders `run.json`'s readers rely on.
fn check_sorted(data: &RunData) -> Result<(), RunFileError> {
    let objects = data
        .objects
        .windows(2)
        .position(|w| w[0].norad >= w[1].norad);
    if let Some(index) = objects {
        return Err(RunFileError::Unsorted {
            what: "objects",
            index,
        });
    }
    let passes = data
        .passes
        .windows(2)
        .position(|w| w[0].sort_key() >= w[1].sort_key());
    if let Some(index) = passes {
        return Err(RunFileError::Unsorted {
            what: "passes",
            index,
        });
    }
    Ok(())
}

/// Checks that no two sensors share an id, so ids map back to indices.
fn check_sensor_ids(path: &Path, sensors: &[SensorRecord]) -> Result<(), RunFileError> {
    let mut seen = BTreeSet::new();
    for sensor in sensors {
        if !seen.insert(sensor.id.0.as_str()) {
            return Err(RunFileError::Invalid {
                path: path.to_path_buf(),
                message: format!("sensor id {:?} appears more than once", sensor.id.0),
            });
        }
    }
    Ok(())
}

/// Writes `bytes` to `path` atomically: into a temporary file next to it,
/// flushed to disk, then renamed over `path`. The temporary file is removed
/// if anything fails.
pub(crate) fn write_file(path: &Path, bytes: impl AsRef<[u8]>) -> Result<(), RunFileError> {
    let error = |source| RunFileError::Write {
        path: path.to_path_buf(),
        source,
    };
    let name = path.file_name().map_or_else(
        || std::ffi::OsString::from("file"),
        std::ffi::OsStr::to_os_string,
    );
    // `.<name>.<pid>.tmp`, as `is_run_file` expects.
    let mut temp_name = std::ffi::OsString::from(".");
    temp_name.push(&name);
    temp_name.push(format!(".{}.tmp", std::process::id()));
    let temp = path.with_file_name(temp_name);
    let result = (|| {
        let mut file = fs::File::create(&temp)?;
        file.write_all(bytes.as_ref())?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        // Best effort: the write error is the one worth reporting.
        let _ = fs::remove_file(&temp);
    }
    result.map_err(error)
}

/// Removes `path` if it exists.
fn remove_stale(path: &Path) -> Result<(), RunFileError> {
    match fs::remove_file(path) {
        Err(source) if source.kind() != std::io::ErrorKind::NotFound => Err(RunFileError::Remove {
            path: path.to_path_buf(),
            source,
        }),
        _ => Ok(()),
    }
}

fn read_file(path: &Path) -> Result<Vec<u8>, RunFileError> {
    fs::read(path).map_err(|source| RunFileError::Read {
        path: path.to_path_buf(),
        source,
    })
}

/// `time` as a file time: `i64` TAI nanoseconds since J1900.
fn tai_ns(time: Epoch) -> Result<i64, RunFileError> {
    crate::time::file_time(time).ok_or(RunFileError::TimeOutOfRange { time })
}
