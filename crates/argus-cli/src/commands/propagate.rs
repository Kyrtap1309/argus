//! `argus propagate`: one catalog object's GCRF positions over a window.

use std::path::Path;
use std::process::ExitCode;
use std::str::FromStr;

use argus_astro::numerical::{Body, EnvTable, NumericalPropagator};
use argus_astro::{Environment, Look, Sgp4, Site};
use argus_core::frame::{Gcrf, Teme};
use argus_core::state::State;
use argus_core::units::{Deg, Km};
use argus_core::{Duration, Epoch};
use argus_io::catalog::Catalog;
use argus_io::data::{Manifest, SnapshotKind, latest_snapshot, locate};
use clap::{Args, ValueEnum};

use super::{Global, Out};
use crate::error::CliError;

/// The catalog used when there is neither `--catalog` nor a snapshot: the
/// 100-object CelesTrak sample, built into the binary.
const SAMPLE_CATALOG: &[u8] = include_bytes!("../../../../assets/catalog/celestrak-sample.json");
/// How the bundled sample is named in messages.
const SAMPLE_NAME: &str = "the bundled 100-object sample";

/// Days from the element epoch beyond which SGP4 results are flagged:
/// LEO, where drag dominates the error, and everything else.
const STALE_DAYS_LEO: f64 = 30.0;
const STALE_DAYS_OTHER: f64 = 90.0;
/// Mean motion above which an orbit counts as LEO (rev/day).
const LEO_MIN_REV_PER_DAY: f64 = 11.25;
/// Below this geocentric radius the object has re-entered (km).
const REENTRY_RADIUS_KM: f64 = 6378.137 + 100.0;

/// The most rows one run prints.
const MAX_ROWS: u32 = 1_000_000;

/// `argus propagate …`.
#[derive(Debug, Args)]
pub(crate) struct PropagateArgs {
    /// The object's NORAD catalog number (25544 is the ISS).
    #[arg(long, value_name = "ID", value_parser = parse_norad, allow_hyphen_values = true)]
    norad: u64,
    /// An OMM JSON catalog [default: the latest Space-Track snapshot, else
    /// the latest CelesTrak snapshot, else a bundled 100-object sample].
    #[arg(long, value_name = "PATH")]
    catalog: Option<std::path::PathBuf>,
    /// The first output time, ISO 8601: `2026-11-29T10:00:00Z`, `2026-11-29`
    /// (midnight) or with an offset such as `+02:00`; no zone means UTC.
    #[arg(long, value_name = "UTC", value_parser = parse_utc)]
    from: Epoch,
    /// The last output time (UTC, ISO 8601); not before `--from`.
    #[arg(long, value_name = "UTC", value_parser = parse_utc)]
    to: Epoch,
    /// The output interval in seconds.
    #[arg(
        long,
        value_name = "SECS",
        default_value = "60",
        value_parser = parse_step,
        allow_hyphen_values = true
    )]
    step: f64,
    /// Add look angles from a ground site: geodetic latitude and longitude
    /// in degrees, height above the ellipsoid in km.
    #[arg(long, value_name = "LAT,LON,ALT_KM", value_parser = parse_site, allow_hyphen_values = true)]
    site: Option<Site>,
    /// The propagation model.
    #[arg(long, value_enum, default_value_t = Model::Sgp4)]
    model: Model,
    /// The output format; `csv` and `json` (one object per line) also
    /// carry the velocity.
    #[arg(long, value_enum, default_value_t = Format::Table)]
    format: Format,
    /// Do not warn when the window is far from the element epoch.
    #[arg(long)]
    allow_stale: bool,
}

/// How the rows are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    /// Aligned columns for reading.
    Table,
    /// Comma-separated values with a header line.
    Csv,
    /// JSON Lines: one object per row.
    Json,
}

/// How the object is propagated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Model {
    /// SGP4 at every output time.
    Sgp4,
    /// SGP4 to `--from`, then numerical integration with the truth force
    /// model (zonal J2–J6, drag, Sun, Moon, radiation pressure).
    Truth,
}

/// Runs `argus propagate …`.
///
/// # Errors
///
/// [`CliError::Usage`] for an empty or oversized window,
/// [`CliError::Catalog`] or [`CliError::UnknownNorad`] if the object cannot
/// be found, [`CliError::Data`] naming a missing data file,
/// [`CliError::Reentered`] if a state is below 100 km, and
/// [`CliError::Astro`] if SGP4 rejects the object or propagation fails.
pub(crate) fn run(args: &PropagateArgs, global: Global<'_>) -> Result<ExitCode, CliError> {
    let times = output_times(args.from, args.to, args.step)?;
    let dir = global.data_dir()?;
    let catalog = match &args.catalog {
        Some(path) => argus_io::catalog::load(path)?,
        None => default_catalog(&dir, global.quiet)?,
    };
    let elements = catalog
        .elements
        .iter()
        .find(|e| e.norad_id == args.norad)
        .ok_or_else(|| CliError::UnknownNorad {
            norad: args.norad,
            catalog: catalog.path.clone(),
        })?;

    // SGP4 runs before the data is loaded, so a rejected object is reported
    // as such even without a data directory.
    let sgp4 = Sgp4::new(elements)?;
    if !global.quiet {
        eprintln!(
            "catalog {}; NORAD {} elements from {}",
            catalog.path.display(),
            args.norad,
            utc(sgp4.epoch())
        );
    }
    if !args.allow_stale {
        warn_if_stale(sgp4.epoch(), elements.mean_motion, args.from, args.to);
    }
    let teme: Vec<State<Teme>> = match args.model {
        Model::Sgp4 => times
            .iter()
            .map(|t| sgp4.state_at(*t))
            .collect::<Result<_, _>>()?,
        Model::Truth => vec![sgp4.state_at(args.from)?],
    };

    let files = locate(&dir, &Manifest::bundled())?;
    let env = Environment::load(&files.de440s, &files.pck, &files.earth_orientation)?;
    let gcrf: Vec<State<Gcrf>> = teme
        .iter()
        .map(|s| env.transform::<Teme, Gcrf>(s))
        .collect::<Result<_, _>>()?;
    let states = match args.model {
        Model::Sgp4 => gcrf,
        Model::Truth => {
            let table = EnvTable::sample(&env, args.from, args.to)?;
            let propagator = NumericalPropagator::truth();
            let body = Body::from_bstar(elements.drag_term);
            propagator.propagate(&table, &gcrf[0], &body, &times)?
        }
    };
    if let Some(low) = states
        .iter()
        .find(|s| s.position_km.norm() < REENTRY_RADIUS_KM)
    {
        return Err(CliError::Reentered {
            norad: args.norad,
            at: utc(low.epoch),
        });
    }
    let looks: Option<Vec<Look>> = args
        .site
        .as_ref()
        .map(|site| states.iter().map(|s| env.look(site, s)).collect())
        .transpose()?;

    let mut out = Out::new();
    match args.format {
        Format::Table => print_table(&mut out, &states, looks.as_deref())?,
        Format::Csv | Format::Json => {
            print_records(&mut out, args.format, &states, looks.as_deref())?;
        }
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

/// `from`, `from + step`, … up to and including `to`.
fn output_times(from: Epoch, to: Epoch, step: f64) -> Result<Vec<Epoch>, CliError> {
    if to < from {
        return Err(CliError::Usage(format!(
            "`--to` ({}) is before `--from` ({})",
            utc(to),
            utc(from)
        )));
    }
    // A nanosecond of slack keeps `to` when the span is a whole number of steps.
    let intervals = ((to - from).to_seconds() + 1e-9) / step;
    if intervals >= f64::from(MAX_ROWS) {
        return Err(CliError::Usage(format!(
            "`--from` to `--to` at `--step {step}` gives more than {MAX_ROWS} rows; use a larger step"
        )));
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`intervals` is non-negative and below MAX_ROWS"
    )]
    let count = intervals.floor() as u64 + 1;
    Ok((0..count)
        .map(|k| {
            #[expect(clippy::cast_precision_loss, reason = "at most MAX_ROWS rows")]
            let offset = Duration::from_seconds(step * k as f64);
            from + offset
        })
        .collect())
}

/// The latest Space-Track snapshot, else the latest CelesTrak snapshot,
/// else the bundled sample (with a warning unless `quiet`).
///
/// Space-Track is preferred whatever the stamps, because it is the complete
/// catalog and CelesTrak's groups are a subset of it.
fn default_catalog(dir: &Path, quiet: bool) -> Result<Catalog, CliError> {
    for kind in [
        SnapshotKind::CatalogSpaceTrack,
        SnapshotKind::CatalogCelestrak,
    ] {
        if let Some(snapshot) = latest_snapshot(dir, kind)? {
            return Ok(argus_io::catalog::load(&snapshot.path)?);
        }
    }
    if !quiet {
        eprintln!(
            "warning: no catalog snapshot in {}; using {SAMPLE_NAME} (run `argus data fetch \
             catalog` for the full catalog)",
            dir.join("snapshots").display()
        );
    }
    Ok(argus_io::catalog::parse(
        SAMPLE_CATALOG,
        Path::new(SAMPLE_NAME),
    )?)
}

/// Warns on stderr when `from`..`to` lies far from the element epoch, where
/// SGP4's error grows to kilometres and beyond.
fn warn_if_stale(epoch: Epoch, rev_per_day: f64, from: Epoch, to: Epoch) {
    let limit = if rev_per_day > LEO_MIN_REV_PER_DAY {
        STALE_DAYS_LEO
    } else {
        STALE_DAYS_OTHER
    };
    let days = (from - epoch).abs().max((to - epoch).abs()).to_seconds() / 86_400.0;
    if days > limit {
        eprintln!(
            "warning: the window reaches {days:.0} days from the element epoch {}; SGP4 is \
             not accurate that far out (fetch a newer catalog, or pass --allow-stale)",
            utc(epoch)
        );
    }
}

/// Writes the header and one row per state.
fn print_table(
    out: &mut Out,
    states: &[State<Gcrf>],
    looks: Option<&[Look]>,
) -> Result<(), CliError> {
    let look_header = if looks.is_some() {
        format!(" {:>9} {:>9} {:>11}", "az_deg", "el_deg", "range_km")
    } else {
        String::new()
    };
    out.line(format_args!(
        "{:<24} {:>13} {:>13} {:>13}{look_header}",
        "time_utc", "x_km", "y_km", "z_km"
    ))?;
    for (i, s) in states.iter().enumerate() {
        let r = s.position_km;
        let look = looks.and_then(|l| l.get(i)).map_or_else(String::new, |l| {
            format!(
                " {:>9.3} {:>9.3} {:>11.3}",
                l.azimuth.0, l.elevation.0, l.range.0
            )
        });
        out.line(format_args!(
            "{:<24} {:>13.3} {:>13.3} {:>13.3}{look}",
            utc(s.epoch),
            r.x,
            r.y,
            r.z
        ))?;
    }
    Ok(())
}

/// Writes one CSV line or JSON object per state, with velocity and full
/// precision (mm, µm/s).
fn print_records(
    out: &mut Out,
    format: Format,
    states: &[State<Gcrf>],
    looks: Option<&[Look]>,
) -> Result<(), CliError> {
    let mut names = vec![
        "time_utc", "x_km", "y_km", "z_km", "vx_km_s", "vy_km_s", "vz_km_s",
    ];
    if looks.is_some() {
        names.extend(["az_deg", "el_deg", "range_km"]);
    }
    if format == Format::Csv {
        out.line(names.join(","))?;
    }
    for (i, s) in states.iter().enumerate() {
        let (r, v) = (s.position_km, s.velocity_km_s);
        let mut values = vec![
            format!("{:.6}", r.x),
            format!("{:.6}", r.y),
            format!("{:.6}", r.z),
            format!("{:.9}", v.x),
            format!("{:.9}", v.y),
            format!("{:.9}", v.z),
        ];
        if let Some(l) = looks.and_then(|l| l.get(i)) {
            values.extend([
                format!("{:.6}", l.azimuth.0),
                format!("{:.6}", l.elevation.0),
                format!("{:.6}", l.range.0),
            ]);
        }
        let time = utc(s.epoch);
        let line = if format == Format::Csv {
            format!("{time},{}", values.join(","))
        } else {
            let fields: Vec<String> = names[1..]
                .iter()
                .zip(&values)
                .map(|(name, value)| format!("\"{name}\":{value}"))
                .collect();
            format!("{{\"time_utc\":\"{time}\",{}}}", fields.join(","))
        };
        out.line(line)?;
    }
    Ok(())
}

/// `epoch` as `YYYY-MM-DDTHH:MM:SS.sssZ` (UTC, milliseconds truncated).
fn utc(epoch: Epoch) -> String {
    let (y, mo, d, h, mi, s, ns) = epoch.to_gregorian_utc();
    format!(
        "{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{:03}Z",
        ns / 1_000_000
    )
}

/// Parses an ISO 8601 time.
fn parse_utc(text: &str) -> Result<Epoch, String> {
    Epoch::from_str(text).map_err(|_| {
        "expected an ISO 8601 time such as 2026-11-29T10:00:00Z or 2026-11-29, with a valid \
         date and time"
            .to_owned()
    })
}

/// Parses a NORAD catalog number.
fn parse_norad(text: &str) -> Result<u64, String> {
    text.parse()
        .map_err(|_| "expected a NORAD catalog number, such as 25544 for the ISS".to_owned())
}

/// Parses a positive, finite number of seconds.
fn parse_step(text: &str) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(step) if step.is_finite() && step > 0.0 => Ok(step),
        _ => Err("expected a positive number of seconds, such as 60".to_owned()),
    }
}

/// Parses `lat,lon,alt_km`.
fn parse_site(text: &str) -> Result<Site, String> {
    let expected = || {
        format!(
            "expected lat,lon,alt_km (latitude and longitude in degrees, height in km), \
             e.g. 52.23,21.01,0.1; got `{text}`"
        )
    };
    let parts: Vec<f64> = text
        .split(',')
        .map(|p| p.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .map_err(|_| expected())?;
    let [latitude, longitude, altitude] = parts[..] else {
        return Err(expected());
    };
    Site::new("site", Deg(latitude), Deg(longitude), Km(altitude)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_is_inclusive() {
        let from = Epoch::from_gregorian_utc_hms(2026, 11, 29, 10, 0, 0);
        let to = from + Duration::from_seconds(600.0);
        assert_eq!(output_times(from, to, 300.0).unwrap().len(), 3);
        assert_eq!(output_times(from, to, 700.0).unwrap().len(), 1);
        assert_eq!(output_times(from, from, 60.0).unwrap(), [from]);
    }

    #[test]
    fn utc_keeps_milliseconds() {
        let t = parse_utc("2026-11-28T21:05:16.896192Z").unwrap();
        assert_eq!(utc(t), "2026-11-28T21:05:16.896Z");
    }

    #[test]
    fn site_accepts_negative_values() {
        let site = parse_site("-33.9,-18.4,0.05").unwrap();
        assert_eq!(
            (site.latitude(), site.longitude()),
            (Deg(-33.9), Deg(-18.4))
        );
        assert!(parse_site("0,400,0").is_err());
        assert!(parse_site("1,2").is_err());
        assert!(parse_site("91,0,0").is_err());
    }
}
