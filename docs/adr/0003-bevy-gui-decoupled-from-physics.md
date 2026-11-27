# 0003. Bevy GUI decoupled from the physics stack via replay files

- **Status:** accepted
- **Date:** 2026-11-27

## Context

The product needs a graphical interface that impresses aerospace reviewers
and runs in a browser without installation. Options were egui only (2D),
Bevy + bevy_egui (3D globe), or a web frontend with CesiumJS. Bevy's API
changes often.

## Decision

Use Bevy + bevy_egui in a dedicated `argus-gui` crate. The player depends only
on `argus-core` and `argus-io` and plays replay files produced by native runs.
Only the native interactive editor depends on `argus-engine`.

## Consequences

- A 3D globe with sensor fields of view and tracking lines; native and WASM
  builds.
- Bevy churn is confined to one crate; the core never depends on Bevy.
- The WASM bundle stays small; the player is testable without physics.
- The replay format becomes a versioned contract between engine and GUI.
