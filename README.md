# Argus

[![CI](https://github.com/Kyrtap1309/argus/actions/workflows/ci.yml/badge.svg)](https://github.com/Kyrtap1309/argus/actions/workflows/ci.yml)
![MSRV 1.100](https://img.shields.io/badge/MSRV-1.100-blue)
![Licence: MIT OR Apache-2.0](https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue)

Simulator of a ground-based space surveillance network, in Rust: radars and
optical telescopes observe Earth-orbiting objects, produce measurements,
determine orbits and maintain a catalog — to answer questions such as
*"what does an extra radar in Australia buy us?"*

**Status: milestone M0, the workspace skeleton.** Nothing simulates yet:
`argus` prints its help and version, and `cargo xtask check-deps` enforces the
crate architecture. The 3D player and browser demo arrive in M2 — see the
[milestones](docs/spec.md#9-milestones).

## Documentation

- [Specification](docs/spec.md): goals, scope, architecture, milestones.
- [Architecture decision records](docs/adr/README.md).
- [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md).

## Building

MSRV: Rust 1.100.

```sh
cargo build --workspace
cargo test --workspace
cargo run -p argus-cli -- --help
cargo xtask check-deps          # crate dependency rule (ADR 0010)
```

Optional, also run in CI: `cargo deny check` (`cargo install --locked
cargo-deny`) and `mdbook build` (`cargo install --locked mdbook`).

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT licence](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in this work by you, as defined in the Apache-2.0
licence, shall be dual licensed as above, without any additional terms or
conditions.
