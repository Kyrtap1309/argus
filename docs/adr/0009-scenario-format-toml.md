# 0009. Scenario files in versioned TOML with rich diagnostics

- **Status:** accepted
- **Date:** 2026-11-27

## Context

Scenarios (network, population, models, duration, seed) are written by hand
and must evolve over releases without silently breaking old files.

## Decision

Use TOML with a mandatory `schema_version`, deserialised with serde and
reported through `miette` diagnostics pointing to the exact line and column.

## Consequences

- Readable files and helpful errors, which is part of the CLI's user
  experience.
- Schema changes require a version bump and a migration or a clear error.
