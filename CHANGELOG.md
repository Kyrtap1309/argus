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
  objects, 7 days, 42 s on 8 threads). Numerical truth propagation stays
  the truth model for the whole population.

[Unreleased]: https://github.com/Kyrtap1309/argus/commits/main
