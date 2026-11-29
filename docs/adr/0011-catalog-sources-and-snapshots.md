# 0011. Catalog sources and dated snapshots

- **Status:** accepted
- **Date:** 2026-11-29

## Context

The spec needs a full catalog (~30k objects). CelesTrak publishes GP data
per group without login but has no whole-catalog query and points bulk users
to Space-Track, which needs a free account and restricts redistribution.
Since 2026-07 new objects (numbers ≥ 100000) exist only in OMM formats; TLE
cannot carry them. Catalog data changes every ~2 h, so a manifest cannot pin
its checksum in advance. CelesTrak answers repeat downloads before the next
update with HTTP 403 and firewalls clients after repeated errors.

## Decision

- Format: CCSDS OMM as JSON, parsed by the `sgp4` crate.
- Default source: a union of CelesTrak groups. Optional source: the full
  Space-Track GP catalog when `SPACETRACK_IDENTITY` and
  `SPACETRACK_PASSWORD` are set. Credentials are never written to disk,
  logs or run outputs.
- `argus data fetch catalog` writes a dated snapshot with its SHA-256
  (`catalog-<source>-<UTC timestamp>.json`). Scenarios name a snapshot; runs
  record its hash in `run.json`.
- Clients cache, wait for the provider's update interval, stop at the first
  non-200 response and send the neutral User-Agent `argus/<version>`.
- Only a ~100-object CelesTrak snapshot, attributed, is committed. No
  Space-Track data is committed.

## Consequences

- Runs are reproducible from a named snapshot without pinning live data.
- The demo works without an account; full scale needs Space-Track.
- Snapshots may hold different object counts; reports state the source.
