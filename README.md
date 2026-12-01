# Argus

[![CI](https://github.com/Kyrtap1309/argus/actions/workflows/ci.yml/badge.svg)](https://github.com/Kyrtap1309/argus/actions/workflows/ci.yml)
![MSRV 1.100](https://img.shields.io/badge/MSRV-1.100-blue)
![Licence: MIT OR Apache-2.0](https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue)

Simulator of a ground-based space surveillance network, in Rust: radars and
optical telescopes observe Earth-orbiting objects, produce measurements,
determine orbits and maintain a catalog — to answer questions such as
*"what does an extra radar in Australia buy us?"*

**Status: milestone M1b, engine and coverage.** `argus` fetches and
verifies the ephemeris, Earth-orientation and catalog data, propagates
catalog objects with SGP4 or a numerical force model, and simulates a
network of radars and optical telescopes described in a scenario file: it
finds every pass of every object over every sensor and reports coverage and
the gaps between passes, for one network or as a comparison of two. The checks
against published references and reference runs are on the
[validation](docs/validation.md) page. The 3D player and browser demo
arrive in M2 — see the [milestones](docs/spec.md#9-milestones).

## Example

The ISS from the bundled catalog sample, every 5 min for 10 min from its
element epoch, with look angles from Warsaw (`--site` is latitude and
longitude in degrees, height in km):

```sh
argus data fetch pinned
argus data fetch earth-orientation
argus propagate --norad 25544 --catalog assets/catalog/celestrak-sample.json \
  --from 2026-11-28T21:05:16.896192Z --to 2026-11-28T21:15:16.896192Z --step 300 --site 52.23,21.01,0.1
```

```text
time_utc                          x_km          y_km          z_km    az_deg    el_deg    range_km
2026-11-28T21:05:16.896Z     -6172.787     -2841.351        16.316    24.687   -61.510   11690.652
2026-11-28T21:10:16.896Z     -5229.674     -3949.672      1782.401     9.336   -54.778   10936.185
2026-11-28T21:15:16.896Z     -3692.891     -4609.604      3345.549   356.521   -47.449    9964.321
```

Positions are GCRF in km; `--format csv` or `--format json` adds the
velocity. Run it from the repository root, since the catalog path is
relative; without `--catalog` or a catalog snapshot, a built-in copy of the
sample is used. Data goes to the platform data directory
(`~/.local/share/argus` on Linux) unless `--data-dir` or `ARGUS_DATA_DIR`
says otherwise. Fetches respect the providers' limits; a second run
within 24 h reports the Earth-orientation snapshot as up to date. Build the
binary with
`cargo install --locked --path crates/argus-cli`, or replace `argus` with
`cargo run -p argus-cli --`.

## Network coverage in two commands

What does a radar in Western Australia add to the public network? Two
commands answer it: `argus run` simulates a scenario, and
`argus report --compare` compares two runs. The example scenarios in
`assets/scenarios/` differ only in that radar. They use the bundled
catalog sample (100 objects) over one day and need the pinned data and an
Earth-orientation snapshot (`argus data fetch pinned`, `argus data fetch earth-orientation`):

```sh
argus run assets/scenarios/baseline.toml --out runs/baseline
argus run assets/scenarios/plus-australia.toml --out runs/plus-australia
argus report runs/baseline --compare runs/plus-australia
```

Each run takes under a second on a desktop machine and writes its passes,
metrics and a Markdown and HTML report; the comparison goes to
`runs/baseline/compare-plus-australia/`. For a release build without
installing, replace `argus` with `cargo run --release -p argus-cli --`.
Selected rows from its `report.md`, A being the baseline and B the
baseline plus the radar (four rows for all objects, two for LEO and one
from the sensor table):

| Metric | A | B | Δ | Δ % |
| :--- | ---: | ---: | ---: | ---: |
| Seen | 98.0 % | 98.0 % | 0.0 pp | 0.0 % |
| Visible time | 27.5 % | 28.4 % | +0.9 pp | +3.4 % |
| Mean wait | 1 h 12 min 51 s | 1 h 10 min 37 s | -2 min 13 s | -3.1 % |
| Time in gaps > 1 h | 62.8 % | 52.4 % | -10.4 pp | -16.6 % |
| LEO mean wait | 30 min 06 s | 26 min 51 s | -3 min 15 s | -10.8 % |
| LEO time in gaps > 1 h | 67.6 % | 52.3 % | -15.2 pp | -22.5 % |
| `exmouth-radar` passes | — | 207 | — | — |

The radar sees no object that the network missed, but it adds 207 passes,
mostly of LEO objects. A gap is a stretch in which no sensor sees an
object, the stretches before its first and after its last pass included.
The mean wait, the expected time from a random moment until the next pass,
falls by 11 % for LEO, and the share of LEO object-time spent in gaps
longer than an hour falls from 67.6 % to 52.3 %: the new passes split LEO
gaps of one to two hours (813 of them in A, 622 in B) into gaps of 15 min
to 1 h. Nothing changes for GEO and NSO objects, which the radar's 2000 km
range does not reach. The report also has the max gap per object and
paired histograms of gap counts by length.
The [usage guide](docs/usage/run.md) describes the scenario format, the
run directory, the metrics and the comparison.

## Performance

A full run covers 40,000 objects (33,015 from a Space-Track snapshot plus
6,985 synthetic copies) with numerical truth, the 20 radars of the test
network and 7 days in 1 h windows. The wall time covers population
initialisation, the engine, the run files, the metrics and the report.
Hardware: Intel Core i5-14600K, Linux under WSL2, release build
([ADR 0016](docs/adr/0016-performance-gate.md)):

| threads | objects | rejected | samples | passes | wall (s) |
|--------:|--------:|---------:|--------:|-------:|---------:|
| 8 | 40000 | 35 | 1044023184 | 20711036 | 120.8 |
| 20 | 40000 | 35 | 1044023184 | 20711036 | 106.2 |

To reproduce, run `cargo run --release -p xtask -- bench-gate`. It needs
`argus data fetch catalog --source spacetrack`. The `cargo xtask` alias
builds in debug, which only the quick variant accepts: `cargo xtask bench-gate
--quick` runs the small CI variant on the bundled sample.

## Documentation

- [Specification](docs/spec.md): goals, scope, architecture, milestones.
- [Running scenarios](docs/usage/run.md): scenario format, networks,
  `argus run`, `argus report` and comparisons.
- [Validation](docs/validation.md): checks against published references.
- [Architecture decision records](docs/adr/README.md).
- [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md).

## Building

MSRV: Rust 1.100.

```sh
cargo build --workspace
cargo test --workspace
cargo run -p argus-cli -- --help
cargo xtask check-deps          # crate dependency rule (ADR 0010)
```

Optional, also run in CI: `cargo deny check` (`cargo install --locked
cargo-deny`) and `mdbook build` (`cargo install --locked mdbook`).

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT licence](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in this work by you, as defined in the Apache-2.0
licence, shall be dual licensed as above, without any additional terms or
conditions.
