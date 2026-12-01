# Running scenarios

A scenario file describes a simulation: the period, the catalog, the truth
model, the engine settings and the sensors. `argus run` simulates it and
writes a run directory; `argus report` rebuilds a run's reports from that
directory or compares two runs.

The commands below are written as `argus …`. Build the binary with
`cargo install --locked --path crates/argus-cli`, or replace `argus` with
`cargo run --release -p argus-cli --`. Run them from the repository root,
since the example paths are relative.

## Before the first run

`argus run` needs the pinned ephemeris and constants kernels and an
Earth-orientation snapshot in the data directory, even for a scenario that
uses the bundled catalog sample:

```sh
argus data fetch pinned
argus data fetch earth-orientation
```

Without them, `argus run` stops with the missing file and the command that
fetches it. A scenario that names a catalog snapshot also needs that
snapshot (`argus data fetch catalog`). `argus scenario check` and
`argus report` need no data directory.

## Scenario files

Scenarios are TOML, format version 1 ([ADR 0009](../adr/0009-scenario-format-toml.md),
[specification](../spec.md) §3.3). Two examples ship in `assets/scenarios/`:

- `baseline.toml`: the public network over one day from
  2026-11-30T00:00:00 UTC, with the bundled catalog sample (100 objects)
  and numerical truth;
- `plus-australia.toml`: the same scenario plus one radar near Exmouth,
  Western Australia.

A scenario has these tables. Tables marked optional may be left out;
every table rejects unknown fields.

```toml
schema_version = 1                  # required, and must be 1
name = "baseline"                   # names the default output directory
seed = 42                           # seed of every random choice in a run
start = "2026-11-30T00:00:00 UTC"   # a time hifitime can parse
duration = "1d"                     # a whole number and one unit: s, m, h or d

[catalog]
snapshot = "sample"                 # "sample", or a snapshot file name in the data directory
# sha256 = "…"                      # optional, snapshot files only; checked when given

[population]                        # optional; no table means every object
classes = ["LEO", "GEO"]            # ESA orbit classes
norad = [25544]                     # NORAD ids
limit = 1000                        # at most this many, lowest NORAD ids first

[truth]
model = "numerical"                 # or "sgp4"

[engine]                            # optional; the values shown are the defaults
window = "1h"
step = { leo = "20s", meo = "120s", geo = "600s" }
peak_search = true

[network]                           # optional
include = ["../networks/public.toml"]   # relative to this file
exclude = ["eglin-fps85"]               # ids of included sensors to drop

[[sensor]]                          # optional; any number
id = "exmouth-radar"
kind = "radar"                      # or "optical"
latitude_deg = -21.82               # geodetic, within ±90
longitude_deg = 114.17              # east, within -180 to 360
altitude_km = 0.0                   # above the WGS 84 ellipsoid
min_elevation_deg = 10.0            # elevation mask, -5 to 90
max_range_km = 2000.0               # optional; no limit when absent
azimuth_deg = [270.0, 90.0]         # optional sector, clockwise from the first bound to the second
elevation_deg = [5.0, 90.0]         # optional elevation band
# sun_elevation_max_deg = -12.0     # optical only; the default is -12
source = "https://…"                # optional attribution
```

Details:

- **Durations** (`duration`, `window`, the steps) are a positive whole
  number followed by `s`, `m`, `h` or `d`, with no space: `"20s"`, `"36h"`,
  `"7d"`. Fractions and compound forms such as `"1h30m"` are rejected.
- **Population.** `classes` and `norad` both apply when both are given; the
  selected objects are sorted by NORAD id and `limit` keeps the first ones.
  NORAD ids not in the catalog are ignored. The orbit classes are those of
  ESA's Space Environment Report (`LEO`, `MEO`, `GEO`, `NSO`, `LMO`, `HEO`
  and the others), computed from the catalog elements.
- **Truth model.** `numerical` integrates the force model from SGP4 states
  at the run start; `sgp4` propagates the catalog elements directly.
- **Engine.** The population is propagated in windows of `window`; inside a
  window, visibility is sampled with a step chosen by mean motion (`leo`
  above 11.25 rev/day, `geo` at or below 1.1 rev/day, `meo` in between),
  pass boundaries are bisected to 1 s, and the peak search finds short
  passes that fall between samples
  ([ADR 0013](../adr/0013-visibility-sampling.md)). Every step must be at
  most a day and divide the window. These settings change the results, so they are part of the
  scenario and its hash and are not command-line options.
- **Sensors.** A radar sees a target above its elevation mask, within its
  range, its azimuth sector and its elevation band. An optical sensor also
  needs a dark site (Sun elevation at most `sun_elevation_max_deg`, default
  −12°) and a sunlit target (outside the cylindrical Earth shadow). An
  azimuth sector runs clockwise, so `[270.0, 90.0]` covers the northern
  half; `[0.0, 360.0]` is the full circle.
- **Sensor ids** must be unique across the scenario and its networks. The
  sensors are sorted by id after the includes, `exclude` and the inline
  sensors are applied; a sensor's position in that list is its index.
- The **scenario hash** is the SHA-256 of the resolved scenario's canonical
  JSON. Comments, formatting and the split into network files do not
  change it.

`argus scenario check` loads the scenario as `argus run` does, without the
data directory, and checks:

- the TOML syntax, `schema_version = 1` in the scenario and in every
  network file, and no unknown or missing keys in any table;
- `start`: a time hifitime can parse, within the range of a file time
  (about 1608 to 2192);
- `duration`, `window` and the steps: a positive whole number and a unit;
  every step is at most a day and divides the window, the checks the engine
  applies;
- `[catalog]`: `snapshot` is `"sample"` or a plain file name (no path);
  `sha256`, if given, is 64 hexadecimal digits and is not used with the
  sample;
- `[population]`: every class is an ESA orbit class code, `classes` and
  `norad` are not empty lists, and `limit` is positive;
- `[network]`: every include can be read (relative to the including
  file), no network file has a `[network]` table of its own, and every
  `exclude` names an included sensor, once;
- sensor ids are unique across the scenario and its networks, and at least
  one sensor is left;
- each sensor's values, with the checks the sensor models apply when
  `argus run` builds them: every number finite; latitude within ±90° and
  longitude within −180° to 360°; `min_elevation_deg` within −5° to 90°;
  `max_range_km` positive; `azimuth_deg` bounds within 0° to 360° and not
  the same direction (zero width), `[0.0, 360.0]` being the full circle;
  `elevation_deg` bounds within ±90°, and something visible between the
  higher of the mask and the band's lower bound and the band's upper bound;
  `sun_elevation_max_deg` within ±90° and only on optical sensors.

It does not check that a catalog snapshot exists or matches its `sha256`,
or that the data files are present; `argus run` does.

## Networks

A network file holds only `schema_version = 1` and `[[sensor]]` tables. A
scenario includes it from `[network]`; a network file cannot include
another. Two networks ship in `assets/networks/`:

- `public.toml`: twelve sensors at publicly documented sites of the US
  Space Surveillance Network (nine radars, three GEODSS telescopes). It is
  a coarse educational model built only from public sources; values
  without a published figure are marked `# assumed` in the file.
- `test.toml`: the 20 fictitious radars of the performance gate
  ([ADR 0016](../adr/0016-performance-gate.md)).

`assets/networks/README.md` lists the sources and assumptions.

## Checking a scenario

```sh
argus scenario check assets/scenarios/baseline.toml
```

```text
ok: baseline, 12 sensors, 2026-11-30T00:00:00Z to 2026-12-01T00:00:00Z
```

A problem is reported in the file where it is, with the offending value
underlined. A misspelt key, value, `exclude` id or orbit class gets the
closest valid one as help (``help: did you mean `duration`?``):

```text
  x invalid duration `1.5d`: expected a whole number followed by s, m, h or d, with no space
    ,-[scenarios/my.toml:10:12]
  9 | start = "2026-11-30T00:00:00 UTC"
 10 | duration = "1.5d"
    :            ^^^|^^
    :               `-- not a duration
 11 |
    `----
  help: write a positive whole number and a unit (s, m, h or d), such as "7d", "36h" or "20s"
```

## Running

```sh
argus run assets/scenarios/baseline.toml --out runs/baseline
```

```text
run directory: runs/baseline
objects: 100 (0 rejected)
passes: 3746
seen: 98.0 % of objects
```

Informational lines (the scenario summary and the wall time) go to
standard error; `--quiet` drops them. On a terminal, a progress line
(`simulating: window 12 of 168, 0:04 elapsed, about 0:52 left`) is redrawn
in place on standard error and cleared at the end; it is not shown with
`--quiet` or when standard error is not a terminal.

Before simulating, `argus run` checks that the Earth-orientation data and
the ephemeris cover the whole period, and stops otherwise:

```text
  x the scenario period 2028-06-01T00:00:00Z to 2028-06-01T01:00:00Z is not covered by the Earth-orientation data (2000-01-01T00:00:00Z to 2027-02-23T23:59:59Z)
  help: fetch newer Earth-orientation data with `argus data fetch earth-orientation`, or move the scenario's `start` earlier
```

- `--out DIR` names the run directory. Without it, the run goes to
  `runs/<name>-<UTC time the command started, YYYYMMDDTHHMMSSZ>`, relative to the
  current directory, where `<name>` is the scenario name in lowercase ASCII
  letters and digits joined by `-`.
- An existing output directory is refused. `--force` replaces it, but only
  if it is empty, is an Argus run directory (it holds `run.json`) or holds
  only what a failed run left, and never if it is the current directory
  or contains it. A file, or a directory `--force` would not replace, is
  refused with or without `--force`. The whole directory
  is removed first, including any `compare-*` comparisons that
  `argus report` wrote into it.
- `--threads N` sets the number of worker threads (default: one per CPU).
  The results do not depend on it.

## The run directory

| File | Content | Same on every run |
|---|---|---|
| `run.json` | Argus version, the resolved scenario with its SHA-256, the catalog file name and SHA-256, the names and SHA-256 of the data files used | yes |
| `objects.parquet` | one row per object, by NORAD id: `norad`, `name`, `class` (ESA code), `rejected_reason` | yes |
| `passes.parquet` | one row per pass, by start time, NORAD id and sensor: `norad`, `sensor_id`, `start_tai_ns`, `end_tai_ns`, `max_elevation_deg`, `t_max_elevation_tai_ns`, `min_range_km`, `start_truncated`, `end_truncated` | yes |
| `metrics.json` | the metrics below | yes |
| `report.md`, `report.html` | the report: coverage per orbit class, sensor use and gap-count histograms; the HTML page is self-contained | yes |
| `timings.json` | wall time, thread count, CPU model, operating system | no |

Times in the Parquet files are TAI nanoseconds since the hifitime
reference epoch (1900-01-01 TAI) as `i64`. `start_truncated` marks a pass
already in progress at the run start; `end_truncated` one still in
progress at the run end, or whose object was rejected during it. Paths are
not recorded, only file names. Reports show UTC to the second.

The same scenario, data and Argus version give byte-identical files on any
number of threads, except `timings.json`
([ADR 0007](../adr/0007-deterministic-parallel-simulation.md),
[ADR 0018](../adr/0018-run-directory-format.md)); CI checks this on Linux,
Windows and macOS. Each file is written to a temporary file and renamed
into place, so a reader never sees a half-written file. Reading
`run.json` back verifies the scenario's SHA-256 against its contents.

## Metrics

The metrics are computed from `objects.parquet` and `passes.parquet` alone
([ADR 0019](../adr/0019-metrics-crate.md)), for each orbit class present
and for all objects. Passes are clipped to the run period. Rejected objects
(those that drop out, for example by re-entering) count in every
denominator; their passes before rejection count.

- **Seen:** the share of objects with at least one pass.
- **Fewer than two passes:** the share of objects with fewer than two
  passes after overlapping and touching passes of the object, across all
  sensors, are merged into one.
- **Visible time:** the mean over objects of the time at least one sensor
  sees the object, as a share of the run period.
- **Gaps.** A gap is a stretch of the run period in which no sensor sees
  an object, after its passes are merged: the stretch from the run start
  to the first pass, those between passes, and the one from the last pass
  to the run end, each counted only if it is longer than zero. An object
  never seen has one gap, the whole period. With `N` objects in the class
  and a run period `T`:
  - **Mean wait** (`mean_wait_s`): Σ g² / (2 · N · T) over every gap `g`
    of every object of the class. It is the mean, over a random instant of
    the period and a random object, of the time until some sensor next sees
    the object; a gap that runs to the end of the period is counted up to
    the end. It is the headline figure for how quickly the network gets
    back to an object.
  - **Max gap** (`max_gap_median_s`, `max_gap_p95_s`): each object's
    longest gap, then the nearest-rank median and 95th percentile over the
    objects (the value of rank ⌈p/100 · N⌉).
  - **Time in gaps over 1 h and 6 h** (`gap_over_1h_share`,
    `gap_over_6h_share`): the summed length of the gaps longer than 3 600 s
    (21 600 s), divided by N · T.

  Adding a pass never makes any of these worse, so one more sensor can only
  lower or keep them. They are 0 for a class with no objects or an empty
  period; a class absent from the run does not appear.
- **Gap count by length** (`gap_lengths`): the gaps between consecutive
  merged passes only (not the stretches at the run edges), pooled over the
  objects: their number, the longest, and a histogram with fixed bins with
  lower edges 0, 60, 300, 900, 1 800, 3 600, 7 200, 14 400, 28 800 and
  86 400 s, the last open-ended, so that two runs are comparable. It counts
  gaps, not waiting time: a new sensor that splits one 90 min gap into two
  of 45 min raises the count of shorter gaps while the wait drops. `null`
  when the class has no gaps between passes.
- **Sensor use:** per sensor, the number of passes and the busy time (the
  union of its passes) with its share of the period.

In `metrics.json` shares are fractions (0.98) and durations are seconds.
The reports show percentages, durations down to the smallest non-zero unit
(`1 h 25 min 43 s`, `2 h`, `1 d`), counts grouped in threes with a narrow
no-break space (`2 063`) and the minus sign `−`. All objects (`all`) come
first, then the orbit classes, whose codes a glossary line spells out.

## Reports and comparisons

```sh
argus report runs/baseline
```

recomputes the metrics from the Parquet files and rewrites the run's
`metrics.json`, `report.md` and `report.html`. For an unchanged run they
come out byte-identical.

```sh
argus run assets/scenarios/plus-australia.toml --out runs/plus-australia
argus report runs/baseline --compare runs/plus-australia
```

compares run A (`runs/baseline`) with run B (`runs/plus-australia`) and
writes `comparison.json`, `report.md` and `report.html` into
`runs/baseline/compare-plus-australia`. `--out DIR` writes them elsewhere;
those three files are replaced and other files in the directory are left
alone. A run directory (one with `run.json`) is refused as `--out`, since
its reports would no longer match its `metrics.json`.

The comparison has one row per metric: for all objects and for each orbit
class in either run the seen share, the fewer-than-two share, the visible
time share, the mean wait, the median and 95th percentile of the max gap
and the time in gaps over 1 h and over 6 h, then the pass count of each
sensor in either run. In `comparison.json` each row names its `scope`
(`"all"`, `{"class": "LEO"}` or `{"sensor": "<id>"}`) and its `metric` (the
field name in `metrics.json`, such as `mean_wait_s`, or `passes`) and holds
A, B, the difference B − A (`delta`) and the relative difference
100 · (B − A) / A in percent (`delta_pct`). A class or sensor missing from
one run is `null` on that side, and so are `delta` and `delta_pct`;
`delta_pct` is also `null` when A is 0 and for shares, whose difference is
already in percentage points.

The report opens with a headline for all objects: the mean wait, the time
in gaps over 1 h and the seen share, each in A and B with the difference
and the word better, worse or no change (lower is better for waits, gaps
and the fewer-than-two share, higher for the seen and visible shares; a
difference that rounds to zero at the shown precision is no change). The
full tables mark every row the same way; pass counts are neither better
nor worse. `argus report --compare` prints the headline to standard output
after the output directory, one line per metric:

```text
comparison written to runs/baseline/compare-plus-australia
Mean wait (all objects): A 1 h 12 min 51 s, B 1 h 10 min 37 s, Δ −2 min 13 s, better
Time in gaps > 1 h (all objects): A 62.8 %, B 52.4 %, Δ −10.4 pp, better
Seen (all objects): A 98.0 %, B 98.0 %, Δ 0.0 pp, no change
```

The reports show `null` as `—`. The paired gap-count histograms, labelled
with the run names (`A baseline`, `B plus-australia`), follow the tables.

Before comparing, `argus report` warns on standard error, and at the top of
both reports, when the runs used different catalogs (by SHA-256), start
times, durations, engine settings, truth models, population filters, data
files (by name and SHA-256) or Argus versions: differences in the results
may then come from the inputs rather than the network.
