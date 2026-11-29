# 0015. Licence exception for TLS root certificates

- **Status:** accepted
- **Date:** 2026-11-29

## Context

`argus data fetch` needs HTTPS. Pure-Rust clients (`ureq` with `rustls`)
bundle Mozilla's root certificates through `webpki-roots`, licensed
CDLA-Permissive-2.0, which is not on the allow-list of ADR 0006. The
alternatives are the platform verifier, whose behaviour differs by OS, or
`native-tls`, which brings C dependencies.

## Decision

Allow CDLA-Permissive-2.0 in `deny.toml` as an exception for the
`webpki-roots` crate only, with this ADR as the reason. The project licence
and the general allow-list stay unchanged.

## Consequences

- Identical TLS behaviour on Linux, Windows and macOS with no C toolchain.
- Any other crate under CDLA-Permissive-2.0 still fails `cargo deny`.
