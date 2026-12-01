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
| `run.json` | Argus version, scenario and catalog hashes, seed; no timings | yes |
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

## Consequences

- A reader can recompute every metric from `objects.parquet` and
  `passes.parquet`, which `argus-metrics` does (ADR 0019).
- Changing a column, a sort order or the writer properties changes output
  bytes and needs a note here.
- `parquet` is used without Arrow (`default-features = false`, `snap` only)
  and builds for `wasm32-unknown-unknown`. On wasm32 its hasher (`ahash`)
  seeds itself at compile time through `const-random`, whose proc macro
  uses `tiny-keccak` (CC0-1.0, a public-domain dedication); `deny.toml`
  allows CC0-1.0 for that crate only.
