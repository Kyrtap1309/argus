# Architecture decision records

Each significant decision is recorded here ([ADR 0001](0001-record-architecture-decisions.md));
new records start from `0000-template.md` in this directory.

| ADR | Decision | Status |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions | accepted |
| [0002](0002-astrodynamics-stack-anise-not-nyx.md) | Astrodynamics stack: ANISE + sgp4 + hifitime, not nyx-space | accepted |
| [0003](0003-bevy-gui-decoupled-from-physics.md) | Bevy GUI decoupled from the physics stack via replay files | accepted |
| [0004](0004-orbit-determination-methods.md) | Orbit determination: IOD, batch least squares, UKF | accepted |
| [0005](0005-association-and-tasking.md) | Association by GNN with gating; greedy information-based tasking | accepted |
| [0006](0006-licence-mit-or-apache.md) | Licence: MIT OR Apache-2.0 | accepted |
| [0007](0007-deterministic-parallel-simulation.md) | Deterministic simulation under parallelism | accepted |
| [0008](0008-external-data-manifest.md) | External data fetched against a checksummed manifest | accepted |
| [0009](0009-scenario-format-toml.md) | Scenario files in versioned TOML with rich diagnostics | accepted |
| [0010](0010-enforce-crate-dependency-rule.md) | Enforce the crate dependency rule with an xtask | accepted |
| [0011](0011-catalog-sources-and-snapshots.md) | Catalog sources and dated snapshots | accepted |
| [0012](0012-integrator.md) | Integrator: differential-equations behind an `Integrator` trait | accepted |
| [0013](0013-visibility-sampling.md) | Visibility by lockstep windows, coarse sampling and bisection | accepted |
| [0014](0014-units-and-frames-in-types.md) | Units and reference frames in the type system | accepted |
| [0015](0015-tls-root-certificates-licence.md) | Licence exception for TLS root certificates | accepted |
| [0016](0016-performance-gate.md) | Performance gate: numerical truth for the whole population | accepted |
| [0017](0017-discrete-event-engine.md) | Discrete-event engine with a total event order | accepted |
| [0018](0018-run-directory-format.md) | Run directory format | accepted |
| [0019](0019-metrics-crate.md) | Metrics in their own core-only crate | accepted |
