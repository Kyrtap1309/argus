# 0002. Astrodynamics stack: ANISE + sgp4 + hifitime, not nyx-space

- **Status:** accepted; the integrator choice is superseded by
  [0012](0012-integrator.md)
- **Date:** 2026-11-27

## Context

The project should showcase software engineering rather than re-implement
astrodynamics. nyx-space 2.6 was evaluated as the base library (source of
2.6.0 inspected). It provides numerical propagation, STM, EKF, batch least
squares, ground stations and a tracking-arc simulator. However:

- it is AGPL-3.0, with an additional dual-licensed `premium` feature enabled
  by default;
- it has no UKF, no initial orbit determination, no RA/Dec measurements, no
  detection physics, no SGP4;
- it does not officially build for wasm32 (open issue, blocked by native
  `zstd` in its parquet dependency);
- it is designed for a single spacecraft: `TrackingArcSim` schedules many
  stations against one trajectory, whereas an SSN schedules few sensors
  against tens of thousands of competing objects;
- it has essentially one maintainer and breaking changes within 2.x.

## Decision

Use focused libraries: `anise` (frames, ephemerides, Earth orientation, MPL-2.0),
`hifitime` (time scales, MPL-2.0), `sgp4` (MIT), `nalgebra`, `rayon`, and
`ode_solvers` (DOP853) for integration. Argus owns a thin force model
(zonal harmonics, drag, third body, SRP) and the estimators, all behind
traits in `argus-core` and implemented in `argus-astro` / `argus-catalog`.

## Consequences

- Free choice of a permissive licence (see 0006); full WASM capability.
- Argus writes a few hundred lines of propagator and filter code; everything
  else is libraries.
- Fidelity is moderate and replaceable; a different backend can be added
  behind the same traits.
