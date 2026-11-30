# Sensor networks

Network files hold only `schema_version = 1` and `[[sensor]]` entries. A
scenario includes them with `[network] include = [...]`, relative to the
scenario file.

## `public.toml`

Twelve sensors at publicly documented sites of the US Space Surveillance
Network: nine radars (Cobra Dane, the five Upgraded Early Warning Radars at
Beale, Cape Cod, Clear, Pituffik and Fylingdales, the AN/FPS-85 at Eglin,
PARCS at Cavalier and the Space Fence at Kwajalein) and the three GEODSS
telescope sites (Socorro, Maui, Diego Garcia).

**This is a coarse, approximate educational model, built only from public
information.** It is not an operational description of any sensor.

- Every sensor has a `source` URL to an official fact sheet. Comments in the
  file cite the sources of the other values (positions, ranges, coverage).
- Coordinates are rounded to 0.01°. Where a sensor's own position is not
  published, a nearby reference point (the station or island) is used, and
  the comment says so.
- Values without a public figure are marked `# assumed` with the reason.
  These include most elevation masks, the boresight of every azimuth sector
  (only the facing direction and total width are published), the PARCS
  sector width and the GEODSS elevation mask.
- Ranges are published maximum ranges for large targets; real detection
  depends on target size, which the model does not represent. The UEWRs use
  the lowest published figure (3000 miles, 4800 km).
- Not modelled: elevation ceilings, radar power and search budgets, weather,
  and the GEODSS altitude band.
- Some fact sheet sites refuse automated downloads; copies are kept by the
  Internet Archive (`https://web.archive.org/web/2026/<url>`).

The Exmouth (Western Australia) radar is deliberately left out: it is the
sensor that `scenarios/plus-australia.toml` adds.

## `test.toml`

The 20 fictitious sites of the benchmark gate (`xtask/src/bench_gate.rs`,
`SITES`), as radars `test-00` to `test-19` with a 10° mask and a 6000 km
range. `crates/argus-io/tests/assets.rs` checks the file against a copy of
those values; change both together. These are not real sensors.
