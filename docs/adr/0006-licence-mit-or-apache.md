# 0006. Licence: MIT OR Apache-2.0

- **Status:** accepted
- **Date:** 2026-11-27

## Context

With nyx-space rejected (0002) there is no copyleft dependency. The audience
is companies that should be able to read and run the code without legal
concern.

## Decision

License Argus as `MIT OR Apache-2.0`, the Rust ecosystem convention.
`cargo-deny` enforces an allow-list of dependency licences (including
MPL-2.0 for ANISE and hifitime).

## Consequences

- No barrier for reviewers or reuse.
- Adding a copyleft dependency later requires a superseding ADR.
