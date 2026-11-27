# 0001. Record architecture decisions

- **Status:** accepted
- **Date:** 2026-11-27

## Context

Argus is a portfolio project: the reasoning behind its design matters as much
as the code. Decisions must be traceable for reviewers and for future changes.

## Decision

Record every significant architectural decision as a short ADR in
`docs/adr/`, numbered sequentially, using `0000-template.md`. ADRs are never
edited after acceptance except to mark them superseded.

## Consequences

- Reviewers can follow why the system looks the way it does.
- Reversing a decision requires a new ADR, which keeps changes deliberate.
