# 0005. Association by GNN with gating; greedy information-based tasking

- **Status:** accepted
- **Date:** 2026-11-27

## Context

Each step, measurements must be associated with catalog objects, sensors must
choose which objects to observe, and uncorrelated detections must lead to new
objects. Research-grade approaches (MHT, PHD) are separate projects in their
own right.

## Decision

- Association: Mahalanobis gating, then global nearest neighbour solved with
  the Hungarian algorithm.
- Tasking: per sensor and step, greedy choice by information value (expected
  covariance reduction weighted by priority).
- Discovery: uncorrelated tracklets → IOD → tentative → confirmed after N
  associations.
- MHT is explicitly out of scope and named as the next step.

## Consequences

- Achievable, explainable behaviour with measurable false-association and
  discovery-latency metrics.
- Dense or crossing-object scenarios will show GNN's known limitations,
  which the documentation states openly.
