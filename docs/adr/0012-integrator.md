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

## Validation

2026-11-29, `crates/argus-astro/tests/numerical.rs`, `Dop853::default()`
(rtol 1e-10, atol 1e-9 km and km/s):

- **Two-body vs Kepler:** 7000 km circular orbit at 51.6°, 10 periods.
  Final position error 3.5e-6 km (limit 1e-3 km).
- **J2 node regression:** 7000 km, e = 0.001, i = 51.6°, 10 days, 60 s
  samples. Fitted RAAN rate −4.484682°/day against the analytic
  −3/2·n·J2·(R⊕/p)²·cos i = −4.481298°/day (from the averaged osculating
  a, e, i): relative error 7.6e-4 (limit 1%).
- **Energy:** zonal J2–J6 with a fixed pole, 1 day, hourly samples. Largest
  relative change in specific energy, zonal potential included: 1.3e-10
  (limit 1e-9).

`differential-equations` 0.7.0 evaluates DOP853's dense-output polynomial
with `s` and `1 − s` swapped in its correction part (`conpar`). Its
`t_eval` output was about 1000 times less accurate than the step points
(3.3e-6 against 5.0e-9 on a harmonic oscillator; 3.3e-8 relative energy
change in the energy check above). `Dop853` therefore collects outputs with
its own solout, which recovers the two affected coefficients from the
crate's interpolant and corrects it (error 6.2e-9 on the same oscillator).
This workaround is confined to `numerical/integrator.rs` and should be
removed once the crate is fixed.

## Amendments

- 2026-11-30: the dense-output bug is fixed upstream in
  [PR #115](https://github.com/Ryan-D-Gast/differential-equations/pull/115)
  ([issue #114](https://github.com/Ryan-D-Gast/differential-equations/issues/114)).
  Until a release carries it, `[patch.crates-io]` takes the crate from that
  commit in a fork, and the coefficient recovery above is gone. The solout
  stays, because the crate's `t_eval` output panics on an interpolation
  error and can drop the final time. Dense-output error on the oscillator:
  6.2e-9 (step points 5.0e-9). Once the fix is released, drop the patch and
  require that version.
- 2026-12-01: the fix is merged upstream as
  [6a0f1a0](https://github.com/Ryan-D-Gast/differential-equations/commit/6a0f1a0f22898131a9a143a9ec467908116599a6);
  the patch now takes upstream main at that commit instead of the fork and
  the workspace requires 0.7.1. That commit also stops `t_eval` dropping
  the final time; the solout stays for the interpolation panic. Once 0.7.1
  is on crates.io, drop the patch.
