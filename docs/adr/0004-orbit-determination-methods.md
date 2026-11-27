# 0004. Orbit determination: IOD, batch least squares, UKF

- **Status:** accepted
- **Date:** 2026-11-27

## Context

Catalog maintenance needs orbits for new objects and sequential updates for
known ones, often after long observation gaps, with angles-only optical data
and radar data.

## Decision

- IOD: Gooding for angles-only, Gibbs / Herrick-Gibbs for radar positions.
- Batch weighted least squares with differential correction for new objects.
- UKF for sequential updates; EKF with STM kept as a comparison baseline.

## Consequences

- UKF avoids linearising the dynamics and tolerates long gaps better.
- The EKF baseline allows a documented comparison in the validation report.
- Filter consistency is verified by Monte Carlo NEES/NIS tests.
