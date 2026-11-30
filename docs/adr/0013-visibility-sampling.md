# 0013. Visibility by lockstep windows, coarse sampling and bisection

- **Status:** accepted
- **Date:** 2026-11-29

## Context

Storing every state of 40k objects over 7 days at 60 s needs ~19 GB; the
reference machine gives WSL ~11 GB. Pass boundaries should be accurate to
about a second, and later tasking needs the state of the whole population
at a given time.

## Decision

- Propagate all objects in lockstep over time windows (~1 h); compute
  visibility per window and keep only passes.
- Sample visibility on a coarse step per regime (LEO 20 s, MEO 120 s, GEO
  and above 600 s), configurable in the scenario, and refine boundaries by
  bisection to 1 s.
- M1b adds a test that measures how many short LEO passes the 20 s step
  misses compared with a 1 s step, and records the result here.

## Consequences

- Memory is independent of run length; the window loop matches the
  discrete-event engine and future tasking.
- Passes shorter than the coarse step can be missed; the loss is not
  measured yet.
