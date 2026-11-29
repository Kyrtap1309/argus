# Catalog sample

`celestrak-sample.json` is a snapshot of 100 objects from
[CelesTrak](https://celestrak.org) GP data.

- Source: CelesTrak (celestrak.org), `https://celestrak.org/NORAD/elements/gp.php?GROUP=<group>&FORMAT=JSON`.
- Groups: `visual`, `gnss` and `geo`, each downloaded once.
- Fetched: 2026-11-29T20:06:34Z (UTC).
- Format: CCSDS OMM JSON, one array of OMM objects, sorted by `NORAD_CAT_ID`.
- Selection: the first objects by `NORAD_CAT_ID` in each group, 70 from
  `visual`, 15 from `gnss` and 15 from `geo`, with unique NORAD ids. The first
  70 `visual` objects do not include the ISS (25544), so the `visual` part is
  the first 69 by `NORAD_CAT_ID` plus the ISS.

The sample is used for tests and the demo; fetch current data with
`argus data fetch catalog`.
