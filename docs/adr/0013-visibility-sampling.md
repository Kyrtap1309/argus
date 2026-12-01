# 0013. Visibility by lockstep windows, coarse sampling and bisection

- **Status:** accepted
- **Date:** 2026-11-29

## Context

Storing every state of 40k objects over 7 days at 60 s needs ~19 GB; the
reference machine gives WSL ~11 GB. Pass boundaries should be accurate to
about a second, and later tasking needs the state of the whole population
at a given time.

## Decision

The amendments below record how this decision was reached.

- Propagate all objects in lockstep over time windows (~1 h); compute
  visibility per window and keep only passes. A pass open at the end of a
  window carries into the next, so passes are not split at window edges.
- Sample visibility on a coarse step chosen by mean-motion band: LEO above
  11.25 rev/day 20 s, GEO and above at or below 1.1 rev/day 600 s, MEO in
  between 120 s. The bands only pick the step and are independent of the
  ESA orbit classes used in reports.
- Between samples, interpolate the state by cubic Hermite **in GCRF**,
  from position and velocity at both ends, and rotate it to ITRF with the
  GCRF→ITRF rotation at the earlier sample turned about the Earth's
  rotation axis at the Earth's rotation rate. Pass boundaries are refined
  by bisection on that interpolant, not by new propagation, to a fixed
  tolerance of 1 s.
- A peak search finds passes hidden between samples: on an interval where
  neither end is visible but the elevation rate rises at the start and
  falls at the end, a golden-section search finds the elevation maximum;
  if it is visible, bisection gives the pass start and end.
- The window, the per-band steps and `peak_search` are the scenario's
  `[engine]` keys (spec §3.3); they change output bytes, so they are
  hashed with the scenario and are not command-line options. Defaults:
  window 1 h, the steps above, peak search on. The boundary tolerance is
  not a scenario key: it is fixed at 1 s.

## Consequences

- Memory is independent of run length; the window loop matches the
  discrete-event engine and future tasking.
- Passes shorter than the coarse step can be missed. The peak search
  recovers passes hidden by elevation only, not by range, a sector or
  darkness. Against a 1 s reference (amendments), the default steps miss
  none with all-sky radars and 0.28 % with the public network, all at
  sectored radars and optical sensors.

## Amendments

- 2026-11-30: M1b decisions (Hermite interpolation, the peak search, the
  mean-motion bands, passes carried across windows, the `[engine]` keys);
  they are folded into the Decision above.
- 2026-11-30: passes missed by coarse sampling, measured.
  - `cargo run --release -p xtask -- pass-loss` runs one LEO population
    (mean motion above 11.25 rev/day, the first N by NORAD id) for 24 h
    from 2026-12-01T00:00 UTC over the 20 bench-gate radars (mask 10°,
    range 6 000 km, all-sky: no field-of-regard sectors; no optical
    sensors, so no lighting constraint), in configurations **A** (default
    steps, no peak search), **B** (default steps, peak search), **R**
    (every step 1 s, the reference) and **C** (B with the LEO step
    doubled, since B missed at most 0.1 %). A pass of R is matched by a
    pass of the same object and sensor that overlaps it or is within the
    1 s boundary tolerance of it:
    with strict overlap, six grazing passes (0 s long, peak 10.00°) that
    B and R both find, placed under 1 s apart, counted as misses. The
    matching is not one-to-one: a pass of R counts as found if any pass of
    the configuration matches it, and one pass may match several (two
    short passes of R that the configuration finds as one long pass both
    count as found). "Missed" is the number of passes of R with no match.
  - Catalog `catalog-spacetrack-20261129T2143Z.json`, SHA-256
    `50bc2afd7470b923d2b82f2e50347d987e0ce04a6d6fcaff665af80addfca567`.
    Intel Core i5-14600K, 20 rayon threads, WSL2 with ~11 GB, release
    build.
  - Default size, 1 000 LEO objects:

    | config | LEO/MEO/GEO step (s) | peak search | passes | missed | missed % | wall (s) |
    |---|---|---|--:|--:|--:|--:|
    | A | 20/120/600 | off | 92 017 | 14 | 0.015 | 0.20 |
    | B | 20/120/600 | on  | 92 031 | 0 | 0.000 | 0.19 |
    | R | 1/1/1      | on  | 92 031 | – | – | 0.96 |
    | C | 40/120/600 | on  | 92 031 | 0 | 0.000 | 0.19 |

    The shortest pass A missed lasts 2 s. These wall times are too short
    to rank B and C, so the run was repeated on every LEO object.
  - All 28 800 LEO objects of the snapshot (17 rejected at
    initialisation):

    | config | LEO/MEO/GEO step (s) | peak search | passes | missed | missed % | wall (s) |
    |---|---|---|--:|--:|--:|--:|
    | A | 20/120/600 | off | 2 450 084 | 529 | 0.022 | 16.5 |
    | B | 20/120/600 | on  | 2 450 613 | 0 | 0.000 | 16.5 |
    | R | 1/1/1      | on  | 2 450 613 | – | – | 37.1 |
    | C | 40/120/600 | on  | 2 450 613 | 0 | 0.000 | 13.4 |

    No configuration produced a pass that R does not have. An earlier run
    of the same size gave B 16.0 s and C 13.7 s.
  - Decision: the default LEO step becomes **40 s**. C misses no more
    than B (≤ 0.1 %) and is about 19 % faster at full LEO size. MEO and
    GEO steps, the window and the tolerance are unchanged; the other
    defaults of the M1b amendment above stand.
  - Re-run at 1 000 objects with the new default: A (40 s, no peak search)
    misses 37 of 92 031 passes (0.040 %, shortest 2 s), B misses none. The
    peak search is what makes 40 s safe; a scenario that turns it off
    should also shorten the LEO step. The command then offers an 80 s C,
    which also missed none at that size; it was not adopted because 80 s
    was not measured at full size.
  - Scope: the result covers radars without sectors only. The measurement
    is to be repeated with the public network (sectors, optical
    sensors and their lighting constraint); if configuration B (default
    steps, peak search) then misses more than 0.1 %, the LEO default
    reverts to 20 s.
- 2026-12-01: public-network re-measurement.
  - `cargo run --release -p xtask -- pass-loss --scenario
    assets/scenarios/baseline.toml` takes its sensors from the scenario
    through `argus_engine::build`, as a run builds them: the 12 sensors
    of `assets/networks/public.toml` (nine radars, seven of them with
    azimuth sectors, masks 3 to 20°, ranges 3 200 to 36 000 km; three
    GEODSS optical sensors, mask 20°, Sun at most −6°). Population, start,
    length and matching are as in the 2026-11-30 measurement: the first
    1 000 LEO objects of the same snapshot (SHA-256 `50bc2afd…ca567`),
    24 h from 2026-12-01T00:00 UTC, same machine, 20 rayon threads,
    release build.
  - With the 40 s LEO default:

    | config | LEO/MEO/GEO step (s) | peak search | passes | missed | missed % |
    |---|---|---|--:|--:|--:|
    | A | 40/120/600 | off | 56 745 | 379 | 0.663 |
    | B | 40/120/600 | on  | 56 770 | 354 | 0.619 |
    | R | 1/1/1      | on  | 57 175 | – | – |

    Of B's misses 219 peak within 1° of the sensor's mask, 49 come within
    100 km of its range limit, 12 both, 74 neither. The shortest lasts
    0 s (a single 1 s sample of R). No configuration produced a pass R
    does not have.
  - B misses more than 0.1 %, so, as the 2026-11-30 amendment required,
    **the LEO default reverts to 20 s** (`SampleSteps::default()`,
    `EngineSettings::default()`, spec §3.3 and §3.6). Re-run with it:

    | config | LEO/MEO/GEO step (s) | peak search | passes | missed | missed % |
    |---|---|---|--:|--:|--:|
    | A | 20/120/600 | off | 56 983 | 170 | 0.297 |
    | B | 20/120/600 | on  | 56 995 | 158 | 0.276 |
    | R | 1/1/1      | on  | 57 175 | – | – |

    B's misses: 128 near the mask, 20 near the range limit, 5 both, 5
    neither; by sensor Eglin 36, Beale 28, Cavalier 21, Cape Cod 19,
    Cobra Dane 18, Pituffik 13, Clear 3 and the GEODSS sites 6, 7 and 7.
    The two radars without a sector (Fylingdales, Space Fence) miss none,
    as the radars of the 2026-11-30 measurement did. Wall times (under
    0.3 s for A and B, 1.4 s for R) are too short to compare.
  - 20 s does not reach the 0.1 % target either. The misses are short
    passes bounded by a sector edge, the range limit or darkness, which
    the peak search does not look for: it only finds hidden elevation
    maxima. Going from 40 s to 20 s cut them by more than half; smaller
    steps were not measured. Recovering them needs a search on those
    boundaries too (not in M1b); until then, a run over the public
    network misses about 0.3 % of its passes, all at sectored radars and
    optical sensors.
