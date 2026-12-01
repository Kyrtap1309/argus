# 0016. Performance gate: numerical truth for the whole population

- **Status:** accepted
- **Date:** 2026-11-29

## Context

The spec (§2.3, §5) sets this target: 30k catalogued plus 10k synthetic
objects, 20 sensors and 7 simulated days, in under about 10 minutes on 8
cores. If the truth propagator misses it, SGP4 becomes the truth model for
the background population, or the budget is revised.

`cargo xtask bench-gate` measures a stand-in for that workload:

- **Population.** It takes the latest Space-Track snapshot and tops it up to
  40,000 objects. Each synthetic copy has its mean anomaly and RAAN shifted
  by seeded uniform offsets (seed 42). Phase-shifted copies of real objects
  are allowed by spec §2.3, but they are not the eventual synthetic debris
  distribution. That distribution has more low-LEO, drag-heavy objects,
  which take more integration steps, so it may cost more per object.
- **Sites.** There are 20 fictitious sites, with longitudes every 18° and
  latitudes alternating ±35°. Each has a 10° elevation mask and a 6,000 km
  range.
- **Run.** It covers 7 days from 2026-12-01T00:00 UTC in 1 h lockstep windows
  (ADR 0013). It uses the truth force model (zonal J2–J6, Harris–Priester
  drag, Sun and Moon, SRP) with DOP853.
- **Visibility.** Visibility is sampled on the coarse steps only: LEO 20 s,
  MEO 120 s, GEO and above 600 s. Bisection of pass boundaries to 1 s is M1b,
  so the gate does not include it (it does since the 2026-12-01
  amendment).
- **Threads.** It runs itself again as a child process with 8 and with 20
  rayon threads. The wall time covers SGP4 initialisation and every window,
  not data loading.
- **Build.** It refuses to run without optimisation, so the command is
  `cargo run --release -p xtask -- bench-gate`.

Measured run:

- Catalog: `catalog-spacetrack-20261129T2143Z.json`, SHA-256
  `50bc2afd7470b923d2b82f2e50347d987e0ce04a6d6fcaff665af80addfca567`.
  It has 33,015 objects, topped up with 6,985 synthetic copies.
- Hardware: Intel Core i5-14600K, 14 cores (6 P + 8 E) and 20 hardware
  threads. WSL reports 20 logical CPUs and about 11 GB of RAM.
- System: Linux 6.6 under WSL2, rustc 1.100.1, release build.
- The spec budget is for 8 cores. On this hybrid P/E CPU under WSL2, 8
  rayon threads are a proxy for that: the scheduler decides which cores they
  run on. Bare metal, or 8 cores of one kind, may give different times.

| threads | objects | rejected | samples | visible | wall (s) |
|--------:|--------:|---------:|--------:|--------:|---------:|
| 8 | 40000 | 35 | 1044023184 | 522134969 | 39.8 |
| 20 | 40000 | 35 | 1044023184 | 522134969 | 27.4 |

In the table:

- `samples` are (object, sample time) pairs.
- `visible` are (object, site, sample time) triples with the object in view.
- `rejected` counts objects that SGP4 or the integrator dropped, or that
  re-entered. They are not replaced.

Both runs give identical counts, so the result does not depend on the
thread count (ADR 0007).

## Decision

Numerical truth propagation stays the truth model for the whole population.
On 8 threads the gate took 42 s, about 7 % of the 600 s budget, so the SGP4
fallback of §2.3 is not needed.

The 42 s figure is superseded: it is the propagation-and-sampling gate
after the first 2026-11-30 amendment (41.6 s; 39.8 s after the second, as
in the table above). The current figure is the full M1b run of the
2026-12-01 amendment: 120.8 s on 8 threads, about 20 % of the budget. The
decision stands on either.

## Consequences

- The background population uses the same force model as the tracked
  objects. Model mismatch remains only between the truth and filter models,
  as §2.3 intends.
- The margin has to cover the rest of the run: measurement generation,
  the filters and tasking. Since the 2026-12-01 amendment the gate times
  the full M1b run (pass-boundary bisection, the peak search, the run
  files, the metrics and the report), and the margin on 8 threads is
  about 5× (600 s / 120.8 s); the coarse-step-only gate before it had
  about 14×.
- Going from 8 to 20 threads gains only 1.5× for propagation and sampling,
  and 1.14× for the full run. The E-cores and hyper-threads add little.
  More threads will not make up for slower per-object work, so we
  recommend re-running the full gate when the force model or visibility
  changes. Nothing enforces this: CI runs only `bench-gate --quick`.
- The numbers belong to one machine and one snapshot. A re-run with a newer
  snapshot changes the counts but should stay within the same order of
  magnitude.

## Amendments

- 2026-11-30: re-run after the force model dropped `powf` and windows
  started from the previous window's step size; drag is now zero above
  1000 km and objects below 100 km are rejected. 79.2 s → 41.6 s on 8
  threads, 64.6 s → 28.5 s on 20.
- 2026-11-30: re-run with the patched integrator (ADR 0012), which no
  longer re-evaluates the interpolant to correct it. Same counts; 41.6 s →
  39.8 s on 8 threads, 28.5 s → 27.4 s on 20.
- 2026-11-30: the open question (SGP4 at the run start or at each element
  set's epoch) is closed in favour of the run start, and spec §2.3 now says
  so. Model mismatch between SGP4 and the numerical truth is intended, and
  integrating up to 30 days of element age buys nothing for the metrics.
- 2026-12-01: the gate now times the full run, as `argus run` does it
  (M1b). It builds a scenario in code: the test network
  (`assets/networks/test.toml`, the same 20 radars), the snapshot topped up
  to 40,000 as before, 7 days from 2026-12-01T00:00 UTC, numerical truth
  and the default `[engine]` settings (LEO step 20 s, ADR 0013). It runs
  the engine with a no-op event sink, then writes the run files, the
  metrics and the report to a temporary directory. The wall time covers
  population initialisation, the engine (now with pass boundaries bisected
  to 1 s and the peak search), the run files, the metrics and the report;
  data loading is still excluded. `passes` are passes, not visible
  samples. Same catalog and machine (Intel Core i5-14600K, 20 logical
  CPUs, Linux 6.6 under WSL2, rustc 1.100.1, release build):

  | threads | objects | rejected | samples | passes | wall (s) |
  |--------:|--------:|---------:|--------:|-------:|---------:|
  | 8 | 40000 | 35 | 1044023184 | 20711036 | 120.8 |
  | 20 | 40000 | 35 | 1044023184 | 20711036 | 106.2 |

  On 8 threads the full run takes 120.8 s, about 20 % of the 600 s budget,
  so the decision stands. The sample count and the rejections equal the
  earlier propagation-only runs. Going from 8 to 20 threads gains only
  1.14×, which suggests that more of the run is serial now (event
  release, file writing, metrics and report); the split was not measured.
