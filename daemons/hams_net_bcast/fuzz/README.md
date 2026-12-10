# hams_net_bcast fuzz targets

libFuzzer targets for the bytes this crate reads from neighbours, hubs and package files:

- `wire_decode`: broadcast `decode`/`encode` round trip with its certificate chain, `verify_envelope`, neighbour `decode_frame`
  round trip, `apply_delta`.
- `list_decode`: routing file (`attach` lines with an in-band member chain), hub list, grant list, hub-revoked list, hosts file,
  link configuration; what parses re-parses from its canonical form.
- `cert_chain_crl`: input cut at `\n#SEP\n` into roots, CRLs, intermediates (PEM), a message whose chain is the signer chain, then DER
  certificates (member chain; the first two are also the router and hub certificate of `accept_hub_router`). Exercises
  `CertStore::new` (CRL handling), `signer`, `member_key`, `cert_callsign`, `accept_hub_router`. Seed it with a real root, CRL and leaf.

Own workspace root, so normal builds never compile it. Run: `cd fuzz && cargo +nightly fuzz run <target> -- -max_total_time=1200`
(or `RUSTC_BOOTSTRAP=1 cargo fuzz run <target>` on the pinned stable). Keep corpora and `crash-*` files outside the repository until a
crash has a regression test.
