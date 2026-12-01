# Example scenarios

Both scenarios run anywhere: they use the bundled catalog sample
(`snapshot = "sample"`, see `assets/catalog/README.md`) over one day from
2026-11-30 with numerical truth. They need no catalog download, only the
pinned kernels and an Earth-orientation snapshot:
`argus data fetch pinned` and `argus data fetch earth-orientation`.

- `baseline.toml`: the public network (`../networks/public.toml`).
- `plus-australia.toml`: the same scenario plus one inline radar,
  `exmouth-radar`, the C-band space surveillance radar at Naval
  Communication Station Harold E. Holt near Exmouth, Western Australia.

Only the sensors differ, so comparing the two runs shows what the Exmouth
radar adds. The sensor values are approximate and come from public sources
only; see `assets/networks/README.md`. The Exmouth radar's range and
elevation mask are not published and are stated assumptions.
