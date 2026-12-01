# 0019. Metrics in their own core-only crate

- **Status:** accepted
- **Date:** 2026-11-30

## Context

Coverage and gap metrics are computed from run records, not from
physics. `argus report` and the GUI need them without linking the
astrodynamics stack (ADR 0003). M4 and M5 add catalog-quality metrics, which
should not be scattered over the engine and the report code.

## Decision

Metrics live in `argus-metrics`, which may depend only on `argus-core`. The
engine, `argus-io`, `argus-cli` and the GUI may depend on it; the dependency
rule (ADR 0010) enforces this. In M1b its users are `argus-io`, whose
reports render the metrics and comparisons, and `argus-cli`, whose `run`
and `report` commands compute them.

## Consequences

- A report can be rebuilt from a run directory with no physics, and the
  WASM player keeps a small dependency set.
- M4 and M5 metrics land in one place with one test setup.
- Metric inputs must be expressible in core types, which keeps the record
  format (ADR 0018) the single interface.
