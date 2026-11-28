# Contributing

## Commits

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/).
Types in use: `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `build`,
`ci`, `chore`. Scope by crate where it helps, e.g. `feat(cli): …`.
User-visible changes also get a line in [CHANGELOG.md](CHANGELOG.md) under
`[Unreleased]`.

## Before you push

Run the checks CI runs (`.github/workflows/ci.yml`):

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo xtask check-deps
cargo deny check
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
mdbook build
cargo +1.100 check --workspace --all-targets   # MSRV
typos && taplo fmt --check                     # spelling, TOML format
```

## Rules

- **New crate → new dependency rule.** Every workspace crate except `xtask` needs an entry
  in `xtask/src/rules.rs` that matches the specification
  ([ADR 0010](docs/adr/0010-enforce-crate-dependency-rule.md)).
- **Significant decision → ADR.** Record it in `docs/adr/` from
  `0000-template.md` and add it to `docs/SUMMARY.md`
  ([ADR 0001](docs/adr/0001-record-architecture-decisions.md)).
- **MSRV** is the stable Rust at the start of each milestone (now 1.100).
  Raise it only at a milestone boundary, in `rust-version` and the CI `msrv`
  job together, with a changelog entry.
