# 0007. Deterministic simulation under parallelism

- **Status:** accepted
- **Date:** 2026-11-27

## Context

Runs must be reproducible (same scenario and seed ⇒ same result) while using
all cores via rayon, whose work stealing makes execution order
non-deterministic.

## Decision

- Discrete-event engine with seeded randomness.
- Every random stream is derived from the seed and stable identifiers
  (object, sensor, step) with a stream-capable RNG (e.g. `rand_chacha`); no
  shared RNG.
- Parallel phases are pure maps; tasking and association decisions happen in
  a fixed order in a sequential reduce.
- CI runs a scenario with 1 and N threads and requires byte-identical output.

## Consequences

- Bugs and results are reproducible; regression tests can snapshot outputs.
- Some potential parallelism in decision phases is given up for determinism.
