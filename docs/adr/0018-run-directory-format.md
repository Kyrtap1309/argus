# 0018. Run directory format

- **Status:** accepted
- **Date:** 2026-11-30

## Context

A run produces data that `argus report`, the GUI and comparisons read later,
and that CI compares byte for byte (ADR 0007). The files need a fixed
layout, a time representation without rounding, and a stable row order.

## Decision

A run directory holds:

| File | Content | Deterministic |
|---|---|---|
| `run.json` | Argus version; the full resolved scenario (seed, period, population filter, truth model, `[engine]` settings, sensors) with its SHA-256; the catalog file name and SHA-256; the name and SHA-256 of each data file used; no timings or paths | yes |
| `objects.parquet` | one row per object: NORAD id, name, orbit class and the fields metrics need | yes |
| `passes.parquet` | one row per pass | yes |
| `metrics.json` | computed metrics | yes |
| `report.md`, `report.html` | rendered report | yes |
| `timings.json` | wall times, thread count, hardware | no |

- Times in files are TAI nanoseconds since the hifitime TAI reference
  epoch, as `i64` (`Epoch::to_tai_duration().total_nanoseconds()`). Reports
  show UTC ISO 8601 to the second.
- Parquet is written through the low-level arrow-rs/parquet API with fixed
  writer properties (compression, row-group size, no creation timestamp),
  so equal data gives equal bytes.
- Sort orders are total: objects by NORAD id; passes by
  `(start_tai_ns, norad, sensor_index)`.
- Only `timings.json` may differ between runs. Replay files for the GUI
  move to M2.
- Every file is written to a temporary file in the same directory, flushed
  and renamed over its name, so a reader never sees a half-written file.
- `run.json` is the mark of a complete run. Writing a run first removes an
  earlier `run.json` and the derived `metrics.json`, `report.md` and
  `report.html` (they would describe other data), then writes
  `objects.parquet`, `passes.parquet` and `timings.json`, and `run.json`
  last. A run that fails part-way leaves no `run.json`, so `argus report`
  and `argus run --force` do not take the directory for a run. Reading
  `run.json` back checks the scenario against its stored SHA-256.
- `argus report RUN_DIR` recomputes `metrics.json`, `report.md` and
  `report.html` from the Parquet files. `argus report A --compare B` writes
  `comparison.json` (one row per scope and metric: the value in A and in
  B, `null` where a run lacks the class or sensor, the difference and the
  relative difference), `report.md` and `report.html` into `A/compare-<name of B>`
  by default, or `--out DIR`; a run directory is refused as the output.

## Consequences

- A reader can recompute every metric from `objects.parquet` and
  `passes.parquet`, which `argus-metrics` does (ADR 0019).
- Changing a column, a sort order or the writer properties changes output
  bytes and needs a note here.
- `parquet` is used without Arrow (`default-features = false`, `snap` only)
  and builds for `wasm32-unknown-unknown`, so the run format can be read in
  the browser. `argus-io` as a whole does not build for wasm32 yet: its
  data fetching links `ureq`. M2 puts that behind a cargo feature so the
  WASM player can use the run and report code. On wasm32 its hasher (`ahash`)
  seeds itself at compile time through `const-random`, whose proc macro
  uses `tiny-keccak` (CC0-1.0, a public-domain dedication); `deny.toml`
  allows CC0-1.0 for that crate only.
