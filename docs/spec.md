# Argus — Product Specification

**Status:** accepted (2026-11-27)
**Scope:** whole product, milestones M0–M7

Argus is a simulator of a ground-based space surveillance network (SSN):
radars and optical telescopes that observe Earth-orbiting objects, produce
measurements, determine orbits and maintain a catalog. It is built in Rust
as a portfolio project whose primary purpose is to demonstrate software
engineering — architecture, determinism, testing, performance, delivery —
on a realistic aerospace problem.

Decisions behind this specification are recorded in the
[architecture decision records](adr/README.md).

## 1. Goals

1. Answer network-design questions such as *"what does an extra radar in
   Australia buy us?"* with measurable metrics.
2. Close the full loop: **network → measurements → orbit determination →
   catalog quality**, including discovery of uncatalogued objects.
3. Demonstrate engineering practice: crate boundaries enforced in CI,
   bit-reproducible runs, a validation report, benchmarks with targets,
   cross-platform releases and a browser demo.

### Non-goals

- High-fidelity astrodynamics research. Physics is deliberately moderate and
  pluggable behind traits; mature libraries are used wherever they exist.
- Multi-hypothesis tracking (MHT), PHD filters and other research-grade data
  association. Mentioned as a natural next step only.
- Publishing crates to crates.io (all crates are `publish = false`).
- Real-time operational use.

## 2. Domain scope

### 2.1 Sensors

Two sensor kinds behind a common `Sensor` trait; SLR and passive RF can be
added later without touching the engine.

| Sensor | Measurements | Detection model |
|---|---|---|
| Monostatic radar | range, range-rate, azimuth, elevation | radar equation, SNR ∝ RCS / R⁴, probabilistic detection, field of regard, max range |
| Optical telescope | right ascension, declination (angles only) | apparent magnitude from size, albedo and phase angle vs. limiting magnitude; target sunlit (cylindrical Earth shadow), observer in darkness (Sun elevation ≤ −12°, configurable per sensor) |

All sensors: elevation mask, per-station random weather (cloud cover for
optics), white noise, constant per-sensor biases, tropospheric refraction.

### 2.2 Object population

- **Catalogued:** GP element sets in CCSDS OMM (JSON), from CelesTrak groups
  by default (no login, partial catalog) or the full Space-Track catalog
  when credentials are set (ADR 0011). Each fetch is a dated, hashed
  snapshot; a scenario names its snapshot and a run records the hash.
- **Synthetic:** ~10k uncatalogued small debris objects drawn from
  configurable distributions. They exist only in the truth and are the targets
  of the discovery pipeline.

### 2.3 Dynamics

| | Truth model (default) | Filter model (default) |
|---|---|---|
| Gravity | zonal J2–J6 | J2 |
| Drag | Harris-Priester | exponential |
| Third body | Sun, Moon (ANISE ephemerides) | — |
| SRP | cannonball, Earth shadow | — |

- Initial truth states come from SGP4 at the run start, then are
  transformed to GCRF (ADR 0016).
- Integrator: DOP853 with adaptive step (`differential-equations`, ADR 0012).
- Both models are configurable per scenario; model mismatch is intentional
  and absorbed by filter process noise.
- SGP4 is also used for cheap pre-screening of visibility before precise
  propagation.
- **Performance gate (M1a):** truth propagation plus visibility for the
  Space-Track population topped up to 40k, on 8 and 20 threads. Met with
  the numerical truth model: 42 s on 8 threads (ADR 0016).
- **Performance gate (M1b):** the full run as `argus run` does it
  (population initialisation, the engine with pass bisection and the peak
  search, the run files, the metrics and the report) over the same
  population, the 20-radar test network and 7 days: 120.8 s on 8 threads,
  about 20 % of the §5 budget (ADR 0016).

### 2.4 Orbit determination

- Initial orbit determination: Gooding (angles-only), Gibbs / Herrick-Gibbs
  (radar positions).
- Batch weighted least squares with differential correction for new objects.
- Unscented Kalman filter (UKF) for sequential catalog updates.
- Extended Kalman filter (EKF) with STM as a comparison baseline.

### 2.5 Catalog maintenance

- **Association:** Mahalanobis gating + global nearest neighbour (Hungarian
  assignment).
- **Tasking:** per sensor, per step, greedy selection by information value
  (expected covariance reduction weighted by priority).
- **Discovery:** uncorrelated tracklets → IOD → tentative object → confirmed
  after N successful associations.

## 3. Architecture

### 3.1 Workspace

| Crate | Responsibility | May depend on |
|---|---|---|
| `argus-core` | domain types, time and units, traits (`Sensor`, `Propagator`, `Estimator`, `Tasker`), replay format types | — (no I/O, no GUI) |
| `argus-metrics` | metrics over run records (coverage, gaps between passes; later catalog quality) | core |
| `argus-astro` | adapters over ANISE, hifitime, sgp4; force models; propagator | core |
| `argus-sensors` | radar and optical models, detection, noise, biases | core, astro |
| `argus-catalog` | IOD, batch LS, UKF/EKF, association, tasking, object life cycle | core, astro |
| `argus-engine` | deterministic discrete-event simulation | core, astro, sensors, catalog, metrics |
| `argus-io` | scenario files, CCSDS (TDM, OEM, OPM), Parquet, replay files, reports, data manifest | core, metrics |
| `argus-cli` | command line: run, report, scenario check, propagate, data fetch/verify | all except gui |
| `argus-gui` | Bevy + bevy_egui player and editor | core, io, metrics (player); engine only for native interactive mode |

The dependency rule is checked automatically in CI. The GUI player never
depends on the physics stack, which keeps the WASM bundle small and makes
the player independently testable.

### 3.2 Determinism

Same scenario + same seed ⇒ byte-identical outputs, regardless of thread
count. The one exception is `timings.json`, which holds wall-clock timings
(§4).

- Every random stream is derived from the seed and stable identifiers
  (object, sensor, step) using a counter/stream-based RNG; no shared RNG.
- Parallel phases are pure maps; decisions (tasking, association) are made in
  a fixed order in a sequential reduce.
- CI runs the same scenario with 1 and N threads and compares output bytes.

### 3.3 Scenario files

TOML with a mandatory `schema_version`, deserialised with serde and
validated with `miette` diagnostics that point to the offending line and
column.

Format v1 (the example passes `argus scenario check`; a test checks it):

```toml
schema_version = 1
name = "baseline"
seed = 42
start = "2026-12-01T00:00:00 UTC"   # hifitime Epoch::from_str
duration = "7d"                      # a whole number and a unit s, m, h or d, no space: "36h", "20s"

[catalog]
snapshot = "sample"                  # or a snapshot file name in the data directory
# sha256 = "…"                       # snapshot files only; verified when given

[population]                         # optional
classes = ["LEO", "GEO"]
norad = [25544]
limit = 1000

[truth]
model = "numerical"                  # or "sgp4"

[engine]                             # optional; tuning, documented as such
window = "1h"
step = { leo = "20s", meo = "120s", geo = "600s" }
peak_search = true

[network]                            # optional
include = ["../networks/public.toml"]   # relative to the including file
exclude = ["fylingdales-uewr"]          # ids of included sensors

[[sensor]]                           # optional; any number
id = "exmouth-radar"
kind = "radar"                       # or "optical"
latitude_deg = -21.82                # within ±90
longitude_deg = 114.17               # east, within -180 to 360
altitude_km = 0.0
min_elevation_deg = 5.0              # -5 to 90
max_range_km = 5000.0                # optional, positive; no limit when absent
azimuth_deg = [270.0, 90.0]          # optional sector, clockwise, bounds 0 to 360
elevation_deg = [5.0, 90.0]          # optional band, bounds within ±90
# sun_elevation_max_deg = -12.0      # optical only, within ±90; default -12
source = "https://…"                 # optional attribution
```

- A network file has only `schema_version = 1` and `[[sensor]]` entries.
  Nested includes are an error.
- A scenario needs at least one sensor, from its networks or inline.
- Sensor order: included sensors in include order, then `exclude`, then
  inline sensors. The resolved list is sorted by `id`, and a sensor's index
  is its position in it.
- Sensor values are checked when the scenario is loaded, with the same
  checks the sensor models apply: every number finite, latitude within
  ±90°, longitude within −180° to 360°, elevation mask within −5° to 90°,
  a positive range, sector bounds within 0° to 360° and a sector of
  non-zero width, band bounds within ±90° and something visible between
  the mask (or the band's lower bound) and the band's upper bound, a Sun
  limit within ±90° and only on optical sensors.
- Every table rejects unknown fields; errors carry spans in the right file.
- The scenario hash (SHA-256 over the canonical JSON of the resolved
  scenario) ignores formatting and include layout.
- Engine settings change output bytes, so they live in the scenario, which
  is hashed, and not on the command line. They are checked when the
  scenario is loaded, with the engine's checks: every step at most a day and
  dividing the window. The pass-boundary tolerance is fixed at 1 s (§3.6).

### 3.4 External data

`argus data fetch` downloads pinned, checksummed files listed in a committed
manifest — `de440s.bsp`, `pck11.pca` and a frozen Earth orientation
kernel that tests use — plus dated, hashed snapshots of
the Earth orientation file `earth_latest_high_prec.bpc` (which also carries
UT1 and polar motion) and of the catalog (ADR 0011), into the platform data
directory (overridable with `--data-dir` / `ARGUS_DATA_DIR`). Downloads
respect provider limits. Only a ~100-object CelesTrak snapshot, attributed,
is committed for tests and the demo. CI caches the data directory.

### 3.5 Types and errors

- Units are newtypes at API boundaries (`Km`, `KmPerS`, `Deg`, `Rad`,
  `Seconds`); inner numerics use `f64` and `nalgebra` (ADR 0014).
- States carry their frame as a type parameter (`State<Teme>`,
  `State<Gcrf>`, `State<Itrf>`); mixing frames does not compile.
- Libraries return `thiserror` errors; the CLI reports with `miette`.

### 3.6 Visibility

Populations propagate in lockstep over time windows (~1 h), so memory stays
flat and only passes are kept. Visibility is sampled on a coarse step per
mean-motion band (LEO above 11.25 rev/day: 20 s; MEO: 120 s; GEO and above,
at or below 1.1 rev/day: 600 s). These bands only pick the step and are
independent of the ESA orbit classes used in reports. Between samples the
state is interpolated by cubic Hermite in GCRF, using position and velocity
at both ends, and rotated to ITRF with the Earth's rotation. Pass
boundaries are refined by bisection to 1 s, a fixed tolerance that is not
a scenario key. Where neither end of an interval is visible but the
elevation rate rises at the start and falls at the end, a peak search (golden section for the elevation maximum) finds
hidden passes that the samples miss (ADR 0013). A pass open at the end
of a window continues in the next, so a pass is recorded once. Geometric
sensor model: elevation mask, maximum range, azimuth/elevation field of
regard; optical sensors also need observer darkness and a sunlit target.
Orbit classes follow the full ESA space environment report classification.

## 4. Outputs and metrics

- Measurements: CCSDS TDM. Orbits: CCSDS OEM/OPM with covariance.
- A run directory (ADR 0018): `run.json` (Argus version, the full
  resolved scenario with its hash, the catalog and data-file hashes; no
  timings; written last, as the mark of a complete run),
  `objects.parquet`, `passes.parquet`, `metrics.json`, `report.md`,
  `report.html` (inline SVG charts) and `timings.json` (timings and
  hardware, the only non-deterministic file). The run format's Parquet
  crate is pure Rust (`snap`) and builds for WASM; `argus-io` as a whole
  does not yet, since data fetching links `ureq`, and M2 puts that behind
  a feature. Replay files for the GUI move to M2.
- A run report (HTML and Markdown) with:
  - coverage per ESA orbit class and for all objects: the share seen, the
    share with fewer than two passes, the visible time, and the gaps
    between passes (mean wait to the next pass, longest gap per object,
    time spent in gaps over 1 h and 6 h, gap counts by length);
  - catalog completeness over time;
  - catalog position error against truth;
  - covariance realism (NEES);
  - discovery latency of new objects;
  - sensor utilisation;
  - false associations.
- A comparison of two runs (`argus report A --compare B`): `comparison.json`
  with each metric in A and B, the difference and the relative difference
  (`null` where a run lacks the class or sensor), and a Markdown and HTML
  report with the two runs' inputs, warnings where they differ (catalog,
  period, engine settings, truth model, population filter, data files,
  Argus version), the tables side by side and paired gap histograms. It
  goes to `A/compare-<name of B>` unless `--out` says otherwise.

## 5. Performance targets

Measured by `cargo xtask bench-gate` (ADR 0016); the README shows the
result for 8 and 20 threads.

- Native: 30k catalogued + 10k synthetic objects, 20 sensors, 7 simulated
  days in under ~10 minutes on 8 cores. Until the synthetic population
  exists (M3), the gate stands in for it: the latest Space-Track snapshot
  topped up to 40,000 objects with phase-shifted copies of real objects
  (mean anomaly and RAAN offset, seed 42), and the 20 fictitious radars of
  the test network (`assets/networks/test.toml`).
- GUI: 60 FPS while displaying 40k objects (instanced rendering).

## 6. GUI

- Bevy + bevy_egui. 3D globe with orbits, sensor fields of view, tracking
  lines; egui panels and a metrics dashboard.
- **Player** (first): timeline with play/pause/seek and time scaling
  (×1 … ×10000) over a replay file.
- **Editor** (later): place and configure sensors, re-run in the background.
- Native is primary.
- WASM build on GitHub Pages: replay playback plus a small interactive
  scenario using reduced models (analytic Sun/Moon, simplified Earth
  orientation), documented as such.

## 7. Validation

Published as a validation report (case / tolerance / result):

- SGP4 verification vectors (Vallado 2006); Vallado textbook cases for frame
  transformations, IOD and Lambert.
- Cross-check of propagation and frames against Orekit (reference data
  generated once by a script and committed; requires a JDK at M7 only).
- Monte Carlo filter consistency (NEES / NIS).

## 8. Engineering practices

ADRs, `proptest`, `insta` snapshots, `cargo-fuzz` on CCSDS parsers,
`tracing`, `cargo-deny` (licences and advisories), a defined MSRV, mdBook
documentation, conventional commits with a changelog, CI on Linux, Windows
and macOS, binaries in GitHub Releases.

## 9. Milestones

Every milestone ends in a complete, demonstrable release.

| | Content |
|---|---|
| M0 | workspace skeleton, CI (tests, clippy, fmt, deny, dependency rule), mdBook, first ADRs |
| M1a | data manifest and fetch, catalog snapshots (CelesTrak, Space-Track), time and frames, SGP4 and numerical propagation, `argus propagate`, performance gate |
| M1b | discrete-event engine, geometric sensors and public/test networks, `argus run`, `report [--compare]`, `scenario check`, coverage and gap report |
| M2 | Bevy 3D player, WASM demo on GitHub Pages |
| M3 | detection physics, noise and biases, measurements, CCSDS TDM, synthetic population |
| M4 | IOD, batch LS, UKF/EKF, OEM with covariance, error and NEES metrics |
| M5 | catalog maintenance: association, tasking, discovery |
| M6 | network editing in the GUI with background re-runs |
| M7 | full validation report (Vallado, Orekit, Monte Carlo), releases, published benchmarks |

## 10. Licence

`MIT OR Apache-2.0`. Dependencies under MPL-2.0 (ANISE, hifitime) are
compatible; `cargo-deny` enforces the allowed licence list.
