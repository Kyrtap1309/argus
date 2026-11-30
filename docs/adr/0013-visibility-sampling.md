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

## Amendments

- 2026-11-30: M1b decisions.
  - Between samples the state is interpolated by cubic Hermite from
    position and velocity at both ends; bisection to 1 s works on that
    interpolant, not on new propagation.
  - A peak search finds hidden passes that the samples miss. On an
    interval where neither end is visible but the elevation rate rises at
    the start and falls at the end, a golden-section search finds the
    elevation maximum; if it is visible, bisection gives the pass start and
    end. It is the mitigation for the miss that Task 5 measures, and is
    switched by `peak_search` in the scenario. Refining the peak inside a
    known pass is a separate step.
  - Sample steps are chosen by mean-motion band: LEO above 11.25 rev/day,
    GEO and above at or below 1.1 rev/day, MEO in between. The bands are
    independent of the ESA orbit class used in reports.
  - A pass open at the end of a window carries into the next, so passes
    are not split at window edges.
  - Window, per-band steps and `peak_search` live in the scenario `[engine]`
    section, not on the command line. They change output bytes, so they are
    hashed with the scenario (spec §3.3). Defaults: window 1 h, steps LEO
    20 s, MEO 120 s, GEO 600 s, boundary tolerance 1 s.
  - The measurement of missed short LEO passes is still due (M1b, Task 5).
