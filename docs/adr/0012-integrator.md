# 0012. Integrator: differential-equations behind an `Integrator` trait

- **Status:** accepted
- **Date:** 2026-11-29

## Context

Truth propagation needs DOP853 with adaptive steps and dense output. ANISE
0.10.6 pins `nalgebra =0.35`. `ode_solvers` 0.6, the popular choice, depends
on `nalgebra 0.34`, which puts two incompatible `Vector6` types in the
build and forces array conversions at every call. `differential-equations`
0.7 depends on `nalgebra ^0.35` and adds event detection, but is young and
has a single maintainer. A home-grown DOP853 would re-implement a solved
problem.

## Decision

Use `differential-equations` (DOP853) behind an `Integrator` trait in
`argus-astro`. Validate it against the analytic two-body solution and the
analytic J2 secular rates.

## Consequences

- One `nalgebra` version across the workspace.
- If the crate proves unreliable, swapping to `ode_solvers` or an own DOP853
  touches one module; the validation tests carry over unchanged.
