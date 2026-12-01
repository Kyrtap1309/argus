# Validation

## Astrodynamics (M1a)

The M1a astrodynamics is checked against published reference values and
analytic results. Every row below is an automated test in
`crates/argus-astro/tests/`; the result column is the value the test prints,
measured with the pinned data: `de440s.bsp`, `pck11.pca` and the
Earth-orientation kernel `earth_000101_270224_261128.bpc` (NAIF's
`earth_latest_high_prec.bpc` as of 2026-11-29).

| Case | Reference | Tolerance | Result |
|---|---|---|---|
| SGP4 verification vectors, 33 cases, AFSPC mode (`sgp4.rs`) | Vallado et al. 2006, *Revisiting Spacetrack Report #3*, vectors as shipped with the `sgp4` crate | 1e-6 km and 1e-9 km/s per component | all 666 states within tolerance; both expected propagation errors reproduced |
| TEME → GCRF → ITRF (`frames.rs`) | Vallado, *Fundamentals of Astrodynamics and Applications*, Example 3-15 | 0.02 km per component | GCRF residual (+0.000722, +0.000691, −0.001242) km, norm 0.001594 km; ITRF residual (−0.000006, +0.000533, −0.000661) km, norm 0.000849 km |
| Two-body vs Kepler, 7000 km circular orbit at 51.6°, 10 periods (`numerical.rs`) | analytic Kepler orbit | 1e-3 km | final position error 3.463e-6 km |
| J2 node regression, 7000 km, e = 0.001, i = 51.6°, 10 days (`numerical.rs`) | secular rate −3/2·n·J2·(R⊕/p)²·cos i (Montenbruck & Gill, *Satellite Orbits*) | 1 % | fitted −4.484682°/day against −4.481298°/day, relative error 7.552e-4 |
| Energy conservation, zonal J2–J6 with a fixed pole, 1 day, hourly samples (`numerical.rs`) | specific energy including the zonal potential is constant | 1e-9 relative | largest relative change 1.278e-10 |
| Sun direction at 2026-11-29T00:00 UTC (`numerical.rs`) | *Astronomical Almanac* low-precision solar coordinates | 1° | ANISE GCRF RA 244.531°, Dec −21.373°: 0.371° from the almanac (RA 244.924°, Dec −21.435°, of date), mostly the precession since J2000 (about 0.35°) |
| Visibility kernel vs ANISE look angles, 200 random sites and LEO/GEO targets (`population.rs`) | ANISE `azimuth_elevation_range_sez` | identical visible/not-visible decision | all 200 cases agree |

### Method

The reference values are cited from the sources in the table, not
re-derived: the SGP4 vectors are the Vallado et al. 2006 set distributed with
the `sgp4` crate, and the frame example is copied verbatim from Vallado
Example 3-15. The analytic checks compare the numerical propagator
(`Dop853::default()`, rtol 1e-10, atol 1e-9) with closed-form results; the
energy check computes the energy and zonal potential with its own constants
and formulas, not the crate's. The SGP4 and frame residuals are per-component differences
(computed minus reference). The J2 rate is a least-squares fit over 60 s
samples against the analytic rate evaluated at the averaged osculating
elements. The visibility check is a property test: each random target is
placed by azimuth and elevation from a random site, half of them within 0.5°
of the elevation mask, and the fast visibility kernel must reach the same
decision as ANISE's look angles; cases within 1e-3° of the mask or 1e-6 km
of the range limit are excluded.
The integrator tolerances and the dense-output correction behind the energy
result are recorded in [ADR 0012](adr/0012-integrator.md).

Run the checks with the data in place (`argus data fetch pinned` and
`argus data fetch earth-orientation`):

```sh
ARGUS_REQUIRE_DATA=1 cargo test -p argus-astro -- --nocapture
```

## Passes and sensors (M1b)

Pass finding (ADR 0013) and the sensor models are checked against a
reference run with 1 s steps, against the propagator and ANISE, and against
cases with a known answer. The tests are in `crates/argus-astro/tests/passes.rs`,
`crates/argus-sensors/tests/geometry.rs` and the unit tests of
`crates/argus-astro/src/numerical/forces.rs`; the missed-pass measurement is
`cargo run --release -p xtask -- pass-loss`. Results were measured with the
same data as above.

| Case | Reference | Tolerance | Result |
|---|---|---|---|
| Pass boundaries, 20 LEO objects of the catalog sample, five test-network radars, 6 h (`passes.rs`) | the same run with every sample step 1 s | same passes; start and end within 1 s, peak elevation within 0.05°, shortest range within 1 km | 111 passes in both runs, every pair within tolerance |
| Missed passes, first 1 000 LEO objects of a Space-Track snapshot, 24 h, default steps with the peak search (`xtask pass-loss`, [ADR 0013](adr/0013-visibility-sampling.md)) | the same run with every sample step 1 s and the peak search | at most 0.1 % of the reference passes missed | test network (20 radars, no sectors): 0 of 92 031 missed, and 0 of 2 450 613 over all 28 800 LEO objects; public network: 158 of 57 175 missed (0.276 %), all at sectored radars and optical sensors; **the public network misses the target** |
| Hermite interpolation between samples, circular orbits, truth force model (`passes.rs`) | numerical propagation (`NumericalPropagator::truth()`) at a quarter, half and three quarters of the step | LEO 1 m, GEO 10 m | LEO (6 778 km, 51.6°) over 20 s: 4.662e-3 m; GEO (42 164 km) over 600 s: 0.4024 m |
| Earth rotation interpolated inside a window, from 2026-12-01T00:00 UTC (`passes.rs`) | ANISE GCRF → ITRF rotation at the same time | 1e-8 rad | 4.182e-10 rad after 300 s, 8.320e-10 rad after 600 s (5 mm at the Earth's surface) |
| Optical darkness, site on the equator, target 2 000 km overhead (`geometry.rs`) | the default limit: Sun elevation at most −12° | decision on each side of the limit | seen with the Sun at −13°, not seen at −11° |
| Earth shadow for optical targets (`forces.rs`) | cylinder of the Earth's equatorial radius behind the Earth, the solar radiation pressure shadow model | same decision as the force model | 1 000 seeded random points out to 45 000 km, half within 50 km of the cylinder: shadow and zero radiation pressure agree everywhere; points at 6 000 km and 6 500 km from the axis fall inside and outside |

### Method

The 1 s reference runs the same engine with every sample step set to 1 s,
so it checks sampling, interpolation, bisection and the peak search, not
the propagator. A pass and a reference pass match when they are of the same
object and sensor and overlap; in the `pass-loss` measurement they also
match when they are at most the 1 s boundary tolerance apart, which counts
grazing passes of zero length as found. The boundary test asserts its
tolerances and prints only the pass counts.

The missed-pass target of 0.1 % holds for radars without azimuth sectors:
the peak search recovers passes hidden between samples by the elevation
curve. Passes cut short by a sector edge, the range limit or darkness are
not searched for, so the public network, with seven sectored radars and
three optical sensors, misses 0.276 % at the 20 s LEO step (0.619 % at
40 s). ADR 0013 records the full tables, the snapshot hash and the
breakdown by sensor. A related test, `short_pass_between_samples_is_found`,
places a 9.4 s overhead pass between two 20 s samples: the peak search
finds it, and the run without it misses it.

The Hermite check needs no data: the force model runs with a fixed Sun,
Moon and pole. The rotation check interpolates the GCRF → ITRF rotation
about the pole of the window at the constant rate 7.292115146706979e-5
rad/s, as the population propagation does, and compares it with ANISE's
rotation for the same instant.

Run the M1b checks with:

```sh
ARGUS_REQUIRE_DATA=1 cargo test --release -p argus-astro --test passes -- --nocapture
cargo test -p argus-sensors --test geometry
cargo test -p argus-astro --lib shadow
cargo run --release -p xtask -- pass-loss
cargo run --release -p xtask -- pass-loss --scenario assets/scenarios/baseline.toml
```

`pass-loss` uses the latest Space-Track snapshot in the data directory
(`argus data fetch catalog --source spacetrack`), else the latest CelesTrak
one, else the bundled sample.
