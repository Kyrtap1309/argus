# 0008. External data fetched against a checksummed manifest

- **Status:** accepted
- **Date:** 2026-11-27

## Context

Argus needs planetary ephemerides (e.g. `de440s.bsp`, ~32 MB), Earth
orientation data and a CelesTrak catalog snapshot. Committing them bloats the
repository; fetching during a run breaks reproducibility and offline use.

## Decision

`argus data fetch` downloads files into a local data directory and verifies
them against a versioned manifest with checksums committed to the repository.
Only a small frozen catalog snapshot for tests and the demo is committed.
CI caches the data directory. The WASM build uses no ephemeris files: the
player needs none, and the small interactive mode uses reduced analytic
models, documented as such.

## Consequences

- Lightweight repository, reproducible and offline-capable runs.
- One extra setup step for developers, documented in the README.
