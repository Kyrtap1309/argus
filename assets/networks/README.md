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
- **Cobra Dane's sector is an assumption.** Its 136° width is published,
  its boresight is not: the fact sheet says only that it faces west, so
  the sector is centred on 270°. Uncited secondary descriptions have it
  facing Kamchatka (a bearing of about 308° from Shemya); no reliable
  source was found to adopt that.
- **The Space Fence range (36 000 km) is an assumption** taken from a
  magazine's description of a beach-ball-sized object at that distance,
  not from an official figure.
- **GEODSS Sun limit −6°.** The GEODSS fact sheets say the telescopes
  "primarily operate between civil sunset and civil sunrise", which is the
  Sun 6° below the horizon (civil twilight), so the GEODSS sites set
  `sun_elevation_max_deg = -6.0` instead of the −12° default (nautical
  twilight). That is the published operating window, not a measured
  sky-brightness limit.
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
