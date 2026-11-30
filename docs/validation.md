# Validation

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

## Method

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
