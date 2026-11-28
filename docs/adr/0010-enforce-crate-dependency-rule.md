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
normal and build dependency between `argus-*` workspace members against the
table in `xtask/src/rules.rs`.

- Optional and target-specific dependencies count; dev-dependencies do not.
- Edges are keyed by package name, so renaming a dependency does not hide it.
- An `argus-*` crate without a rule is itself a violation.

CI runs the check on every push and pull request.

## Consequences

- Architecture boundaries fail the build instead of a review comment.
- Every new crate needs a rule, added in the same change.
- Tests may use any internal crate through dev-dependencies.
