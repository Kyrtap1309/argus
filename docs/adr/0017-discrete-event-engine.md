# 0017. Discrete-event engine with a total event order

- **Status:** accepted
- **Date:** 2026-11-30

## Context

M1b needs an engine that turns window-by-window visibility into passes. M3
to M5 add measurement, tracking and tasking events on the same timeline.
Output must be byte-identical for any thread count (ADR 0007), so the order
in which events are handled cannot depend on insertion order or scheduling.

## Decision

- The engine keeps an event queue ordered by
  `(tai_ns, kind_rank, norad, sensor_index)`. Every key is an integer, so
  the order is total and ties never fall back to insertion order.
- Time advances by window ticks (ADR 0013). A tick propagates the
  population in parallel, produces events and merges them into the queue in
  object order; handling is sequential.
- M1b events are `WindowStart`, `PassStart` and `PassEnd`.
- The queue exists now, although M1b could write passes directly, because
  later milestones add measurement and tasking events. Fixing the order
  early keeps those milestones deterministic by construction.

## Consequences

- New event kinds take a `kind_rank`, which is part of the output contract:
  changing a rank changes output bytes.
- Handling is sequential, so the queue is not a parallelism bottleneck only
  as long as handlers stay cheap; heavy work stays in the parallel window
  phase.
