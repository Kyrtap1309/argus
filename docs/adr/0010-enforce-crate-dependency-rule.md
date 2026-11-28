# 0010. Enforce the crate dependency rule with an xtask

- **Status:** accepted
- **Date:** 2026-11-28

## Context

Spec §3.1 fixes which Argus crates may depend on which: the core depends on
nothing, the GUI player never depends on the physics stack, and so on. An
unchecked rule erodes with the first convenient import. cargo-deny bans can
forbid crates globally but cannot express a per-crate allow-list over
internal edges.

## Decision

`cargo xtask check-deps` reads `cargo metadata --no-deps` and checks every
normal and build dependency between workspace members against the table in
`xtask/src/rules.rs`. Every member except the tooling crate `xtask` needs a
rule, whatever its name, so a helper crate cannot carry a forbidden edge
around the check.

- Optional and target-specific dependencies count; dev-dependencies do not.
- Edges are keyed by package name, so renaming a dependency does not hide it.
- A member without a rule is itself a violation.
- A rule can allow a dependency *only as optional*. `argus-gui` may depend on
  `argus-engine` only that way, for the native editor feature (ADR 0003); a
  plain dependency, which would put the physics stack into the player, fails.

CI runs the check on every push and pull request.

## Consequences

- Architecture boundaries fail the build instead of a review comment.
- Every new crate needs a rule, added in the same change.
- Tests may use any internal crate through dev-dependencies.
