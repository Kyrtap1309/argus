# 0014. Units and reference frames in the type system

- **Status:** accepted
- **Date:** 2026-11-29

## Context

Mixing degrees and radians, kilometres and metres, or states in different
reference frames are classic astrodynamics bugs. Full dimensional analysis
(`uom`) is safe but slows compilation, produces hard error messages and
fights `nalgebra`.

## Decision

- Thin unit newtypes at API boundaries (`Km`, `KmPerS`, `Deg`, `Rad`,
  `Seconds`); plain `f64` and `nalgebra` inside numerical code.
- States carry their frame as a phantom type parameter (`State<Teme>`,
  `State<Gcrf>`, `State<Itrf>`); transformations are functions from
  `State<A>` to `State<B>`. Conversion to ANISE's `Orbit` happens at the
  adapter boundary.

## Consequences

- Unit and frame mix-ups at module boundaries fail to compile.
- Numerical kernels stay readable; unit safety inside them relies on tests.
