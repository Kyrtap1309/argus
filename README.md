# Argus

Simulator of a ground-based space surveillance network, in Rust: radars and
optical telescopes observe Earth-orbiting objects, produce measurements,
determine orbits and maintain a catalog.

> **Status:** Milestone M0 — workspace skeleton. Nothing simulates yet; see
> the [milestones](docs/spec.md#9-milestones).

## Goals

1. Answer network-design questions such as *"what does an extra radar in
   Australia buy us?"* with measurable metrics.
2. Close the full loop: **network → measurements → orbit determination →
   catalog quality**, including discovery of uncatalogued objects.
3. Be visibly excellent engineering: crate boundaries enforced in CI,
   bit-reproducible runs, a validation report, benchmarks with targets,
   cross-platform releases and a browser demo.

## Workspace

| Crate | Responsibility |
|---|---|
| `argus-core` | domain types, time and units, core traits, replay format types |
| `argus-astro` | adapters over ANISE, hifitime, sgp4; force models; propagator |
| `argus-sensors` | radar and optical models, detection, noise, biases |
| `argus-catalog` | IOD, batch least squares, UKF/EKF, association, tasking, object life cycle |
| `argus-engine` | deterministic discrete-event simulation |
| `argus-io` | scenario files, CCSDS, Parquet, replay files, reports, data manifest |
| `argus-cli` | the `argus` command line |
| `argus-gui` | Bevy player and editor |
| `xtask` | repository automation (`cargo xtask check-deps`) |

Which crate may depend on which is fixed in the
[specification](docs/spec.md#31-workspace) and enforced by
`cargo xtask check-deps` ([ADR 0010](docs/adr/0010-enforce-crate-dependency-rule.md)).

## Building

Requires Rust 1.100 or later (MSRV 1.100).

```sh
cargo build --workspace
cargo test --workspace
cargo run -p argus-cli -- --help
cargo xtask check-deps          # crate dependency rule
cargo deny check                # licences, advisories, sources (cargo install --locked cargo-deny)
mdbook build                    # documentation book (cargo install --locked mdbook)
```

## Documentation

- [Specification](docs/spec.md)
- [Architecture decision records](docs/adr/)
- [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md)

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT licence](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in this work by you, as defined in the Apache-2.0
licence, shall be dual licensed as above, without any additional terms or
conditions.
