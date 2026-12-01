# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Product specification and architecture decision records 0001–0010 with an index.
- Cargo workspace with the eight `argus-*` crates and shared lints.
- `argus` binary answering `--version` and `--help`.
- `cargo xtask check-deps` enforcing the crate dependency rule.
- `cargo-deny` licence, advisory and source policy.
- mdBook documentation, README, contributing guide.
- GitHub Actions CI with SHA-pinned actions, Dependabot, and actionlint,
  zizmor, typos and taplo checks.
- Architecture decision records 0011–0015: catalog sources and snapshots,
  integrator, visibility sampling, units and frames in types, TLS root
  certificate licence exception.
- `argus data fetch pinned|earth-orientation|catalog` and `argus data verify`:
  pinned ephemeris and constants kernels checked against the data manifest,
  dated Earth-orientation and catalog snapshots (CelesTrak or Space-Track)
  within each provider's request limits.
- Time, units and reference frames (TEME, GCRF, ITRF) in the type system;
  frame transforms and look angles through ANISE.
- SGP4 propagation in AFSPC compatibility mode.
- Numerical propagation with DOP853 and a truth force model (zonal J2–J6,
  Harris–Priester drag, Sun and Moon, solar radiation pressure).
- Parallel population propagation in lockstep windows with a visibility
  kernel, deterministic across thread counts.
- `argus propagate`: GCRF states and optional look angles for one catalog
  object, with SGP4 or the truth model.
- `cargo xtask bench-gate` and a CI job that runs the tests against
  downloaded data.
- Validation page with the checks against published references.
- Architecture decision record 0016: the performance gate result (40k
  objects, 7 days, 120.8 s on 8 threads for the full M1b run). Numerical
  truth propagation stays the truth model for the whole population.
- Architecture decision records 0017–0019: discrete-event engine with a
  total event order, run directory format, metrics in their own crate.
- ESA orbit classes for catalog objects.
- Radar and optical sensor models: elevation mask, maximum range, azimuth
  sector and elevation band; optical sensors also need a dark site (Sun at
  most −12° by default) and a sunlit target.
- Pass finding: visibility sampled per mean-motion band (LEO 20 s, MEO
  120 s, GEO 600 s), cubic Hermite interpolation between samples, pass
  boundaries bisected to 1 s, and a peak search for passes that fall
  between samples. `cargo run --release -p xtask -- pass-loss` measures
  the passes missed against a 1 s reference; ADR 0013 records the results.
- Scenario format v1: versioned TOML with network includes and excludes,
  inline sensors, population filters and `[engine]` settings, checked with
  errors located in the offending file, and a SHA-256 over the resolved
  scenario. Sensor values (mask, range, sector, band, Sun limit, finite
  numbers) and `[engine]` settings are checked on load with the same
  checks the sensor models and the engine apply, so `argus scenario check`
  reports them at their line.
- Sensor networks `assets/networks/public.toml` (twelve publicly documented
  US Space Surveillance Network sites, approximate, with sources) and
  `assets/networks/test.toml` (the 20 benchmark radars), and the example
  scenarios `baseline.toml` and `plus-australia.toml`.
- `argus scenario check`: checks a scenario and its network files.
- `argus run`: simulates a scenario and writes a run directory (`run.json`,
  `objects.parquet`, `passes.parquet`, `metrics.json`, `report.md`,
  `report.html`, `timings.json`), byte-identical on any thread count except
  `timings.json`.
- `argus report`: rebuilds a run's metrics and reports from its files;
  `argus report --compare` compares two runs into `comparison.json` and a
  report that opens with a headline (mean wait, time in gaps over 1 h, seen
  share; better, worse or no change), prints that headline, marks a class
  or sensor missing from one run as `null` (`—`),
  and warns when their catalogs, periods, engine settings, truth models,
  population filters, data files or Argus versions differ.
- Coverage metrics per ESA orbit class (`argus-metrics`): seen share,
  share with fewer than two passes, visible time share; the gaps between
  passes, run edges included, as the mean wait to the next pass, the
  median and 95th percentile of each object's longest gap and the share
  of time in gaps over 1 h and 6 h; a histogram of gap counts by length;
  and sensor use.
- Usage guide for scenarios, runs and reports; validation rows for pass
  boundaries, missed passes, interpolation and the optical constraints.
- CI checks the bundled scenarios and compares the run files of 1 and 4
  threads on Linux, Windows and macOS.
- `argus run` shows a progress line (window, elapsed time, time left) on a
  terminal, and stops before simulating when the Earth-orientation data or
  the ephemeris do not cover the scenario period.
- Scenario errors suggest the closest key, value, `exclude` id or orbit
  class for a misspelt one, and say in words why a `start` does not parse.
- Clearer errors for `argus report` on a missing or non-run directory and
  for `argus run --out` naming a file or a directory `--force` would not
  replace.

[Unreleased]: https://github.com/Kyrtap1309/argus/commits/main
