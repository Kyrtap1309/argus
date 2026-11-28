# 0010. Enforce the crate dependency rule with an xtask

- **Status:** accepted
- **Date:** 2026-11-28

## Context

Spec §3.1 fixes which Argus crates may depend on which: the core depends on
nothing, the GUI player never depends on the physics stack, and so on. An
unchecked rule erodes with the first convenient import. cargo-deny bans can
only express the inverse ("E may be used only by these wrappers"), cannot
tell an opt-in optional dependency from a plain one, and leave new crates
unchecked by default. No maintained tool covers all three (surveyed
2026-11-28).

## Decision

`cargo xtask check-deps` reads `cargo metadata --no-deps` and checks every
path dependency of a workspace member against the table in
`xtask/src/rules.rs`.

- Every member except the tooling crate `xtask` needs exactly one rule,
  whatever its name; duplicate rules and rules for missing crates fail too.
- Normal and build dependencies count, including optional and
  target-specific ones; dev-dependencies do not.
- Edges are keyed by package name, so renaming a dependency does not hide it;
  a crates.io crate that shares a member's name is not an internal edge.
- A rule can allow a dependency *only as opt-in*: optional and not switched
  on by the `default` feature. `argus-gui` may depend on `argus-engine` only
  that way, for the native editor (ADR 0003).
- Product crates must not depend on `xtask`, and a path dependency on a crate
  outside the workspace is a violation, since it could carry a forbidden edge
  past the check.

CI runs the check on pushes to `main` and on pull requests.

## Consequences

- Architecture boundaries fail the build instead of a review comment.
- Every new crate needs a rule, added in the same change.
- Tests may use any internal crate through dev-dependencies.

## Amendments

- 2026-11-28: checks every member rather than `argus-*` names, adds opt-in
  rules, tooling targets, foreign path dependencies and rule-table checks,
  after the M0 review. Amended in place because the ADR had not yet shipped
  in a release.
