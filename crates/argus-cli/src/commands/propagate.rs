//! `argus propagate`: one catalog object's GCRF positions over a window.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;

use argus_astro::numerical::{Body, Dop853, EnvTable, ForceModel, NumericalPropagator};
use argus_astro::{Environment, Look, Sgp4, Site};
use argus_core::frame::{Gcrf, Teme};
use argus_core::state::State;
use argus_core::units::{Deg, Km};
use argus_core::{Duration, Epoch};
use argus_io::data::{Manifest, SnapshotKind, latest_snapshot, locate};
use clap::{Args, ValueEnum};

use super::{Global, Out};
use crate::error::CliError;

/// The catalog used when there is neither `--catalog` nor a snapshot,
/// relative to the current directory.
const SAMPLE_CATALOG: &str = "assets/catalog/celestrak-sample.json";

/// The most rows one run prints.
const MAX_ROWS: u32 = 1_000_000;

/// `argus propagate …`.
///
/// Prints a table of GCRF positions (km) from `--from` to `--to`
/// inclusive, every `--step` seconds; with `--site`, also the azimuth,
/// elevation and range from that site.
#[derive(Debug, Args)]
pub struct PropagateArgs {
    /// The object's NORAD catalog number.
    #[arg(long, value_name = "ID")]
    norad: u64,
    /// An OMM JSON catalog [default: the latest Space-Track snapshot, else
    /// the latest `CelesTrak` snapshot, else `assets/catalog/celestrak-sample.json`].
    #[arg(long, value_name = "PATH")]
    catalog: Option<PathBuf>,
    /// The first output time (UTC, ISO 8601, e.g. `2026-11-29T10:00:00Z`).
    #[arg(long, value_name = "UTC", value_parser = parse_utc)]
    from: Epoch,
    /// The last output time (UTC, ISO 8601); not before `--from`.
    #[arg(long, value_name = "UTC", value_parser = parse_utc)]
    to: Epoch,
    /// The output interval in seconds.
    #[arg(long, value_name = "SECS", default_value = "60", value_parser = parse_step)]
    step: f64,
    /// Add look angles from a ground site: geodetic latitude and longitude
    /// in degrees, height above the ellipsoid in km.
    #[arg(long, value_name = "LAT,LON,ALT_KM", value_parser = parse_site, allow_hyphen_values = true)]
    site: Option<Site>,
    /// The propagation model.
    #[arg(long, value_enum, default_value_t = Model::Sgp4)]
    model: Model,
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
/// [`CliError::NoCatalog`], [`CliError::Catalog`] or
/// [`CliError::UnknownNorad`] if the object cannot be found,
/// [`CliError::Data`] naming a missing data file and its fetch command, and
/// [`CliError::Astro`] if SGP4 rejects the object or propagation fails.
pub fn run(args: &PropagateArgs, global: Global<'_>) -> Result<ExitCode, CliError> {
    let times = output_times(args.from, args.to, args.step)?;
    let dir = global.data_dir()?;
    let catalog_path = match &args.catalog {
        Some(path) => path.clone(),
        None => default_catalog(&dir)?,
    };
    if !global.quiet {
        eprintln!("catalog {}", catalog_path.display());
    }
    let catalog = argus_io::catalog::load(&catalog_path)?;
    let elements = catalog
        .elements
        .iter()
        .find(|e| e.norad_id == args.norad)
        .ok_or_else(|| CliError::UnknownNorad {
            norad: args.norad,
            catalog: catalog_path.clone(),
        })?;

    // SGP4 runs before the data is loaded, so a rejected object is reported
    // as such even without a data directory.
    let sgp4 = Sgp4::new(elements)?;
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
            let propagator = NumericalPropagator {
                model: ForceModel::truth(),
                integrator: Dop853::default(),
            };
            let body = Body::from_bstar(elements.drag_term);
            propagator.propagate(&table, &gcrf[0], &body, &times)?
        }
    };
    let looks: Option<Vec<Look>> = args
        .site
        .as_ref()
        .map(|site| states.iter().map(|s| env.look(site, s)).collect())
        .transpose()?;

    let mut out = Out::new();
    print_table(&mut out, &states, looks.as_deref())?;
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
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let count = intervals.floor() as u64 + 1;
    Ok((0..count)
        .map(|k| {
            #[allow(clippy::cast_precision_loss)]
            let offset = Duration::from_seconds(step * k as f64);
            from + offset
        })
        .collect())
}

/// The latest Space-Track snapshot, else the latest `CelesTrak` snapshot,
/// else the bundled sample in the current directory.
///
/// Space-Track is preferred whatever the stamps, because it is the complete
/// catalog and `CelesTrak`'s groups are a subset of it.
fn default_catalog(dir: &Path) -> Result<PathBuf, CliError> {
    for kind in [
        SnapshotKind::CatalogSpaceTrack,
        SnapshotKind::CatalogCelestrak,
    ] {
        if let Some(snapshot) = latest_snapshot(dir, kind)? {
            return Ok(snapshot.path);
        }
    }
    let sample = PathBuf::from(SAMPLE_CATALOG);
    if sample.is_file() {
        Ok(sample)
    } else {
        Err(CliError::NoCatalog {
            snapshots: dir.join("snapshots"),
            sample,
        })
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

/// `epoch` as `YYYY-MM-DDTHH:MM:SS.sssZ` (UTC, milliseconds truncated).
fn utc(epoch: Epoch) -> String {
    let (y, mo, d, h, mi, s, ns) = epoch.to_gregorian_utc();
    format!(
        "{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{:03}Z",
        ns / 1_000_000
    )
}

/// Parses an ISO 8601 UTC time.
fn parse_utc(text: &str) -> Result<Epoch, String> {
    Epoch::from_str(text)
        .map_err(|e| format!("expected an ISO 8601 UTC time like 2026-11-29T10:00:00Z ({e})"))
}

/// Parses a positive, finite number of seconds.
fn parse_step(text: &str) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(step) if step.is_finite() && step > 0.0 => Ok(step),
        _ => Err("expected a positive number of seconds".to_owned()),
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
    if !(-90.0..=90.0).contains(&latitude) || !longitude.is_finite() || !altitude.is_finite() {
        return Err(expected());
    }
    Ok(Site {
        name: "site".to_owned(),
        latitude: Deg(latitude),
        longitude: Deg(longitude),
        altitude: Km(altitude),
    })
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
        assert_eq!((site.latitude, site.longitude), (Deg(-33.9), Deg(-18.4)));
        assert!(parse_site("1,2").is_err());
        assert!(parse_site("91,0,0").is_err());
    }
}
