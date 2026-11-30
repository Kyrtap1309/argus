# 0001. Record architecture decisions

- **Status:** accepted
- **Date:** 2026-11-27

## Context

Argus is a portfolio project: the reasoning behind its design matters as much
as the code. Decisions must be traceable for reviewers and for future changes.

## Decision

Record every significant architectural decision as a short ADR in
`docs/adr/`, numbered sequentially, using `0000-template.md`. Until the
first release an accepted ADR may be amended in place, with a dated entry
under `## Amendments`; after it, ADRs are only edited to mark them
superseded.

## Consequences

- Reviewers can follow why the system looks the way it does.
- Reversing a decision requires a new ADR, which keeps changes deliberate.

## Amendments

- 2026-11-30: ADRs 0010, 0011, 0012 and 0016 were already amended in place
  before any release, so the rule now allows that until the first release.
