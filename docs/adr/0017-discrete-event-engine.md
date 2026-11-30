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

## Amendments

- 2026-12-01: kind ranks, fixed in M1b Task 8. `WindowStart` 0,
  `PassStart` 1, `PassEnd` 2. The plan first ranked `PassEnd` before
  `PassStart`, so that a pass ending and another starting at the same
  instant would never be open together. But a zero-length pass (a grazing
  pass the peak search finds as a single instant, or a pass that starts at
  the run end and is closed there) then had its end handled before its
  start. Two passes of the same object and sensor never touch, because
  contiguous visibility is one pass, so ranking starts first is always
  correct. A `WindowStart` at the same instant still comes first.
