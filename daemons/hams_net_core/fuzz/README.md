# hams_net_core fuzz targets

libFuzzer targets for the bytes this crate reads from the network or a neighbour:

- `deprecation_gossip`: `DeprecationList::apply`, `accept_gossip` and `gossip_reply` on arbitrary documents and reply text (the
  signature check is replaced by one that accepts every signature of the right shape, so the parsing behind it is reached).
- `signed_list_verify`: `verify_list`, `parse_utc` and `unhex` (the signed site whitelist).
- `directory_answers`: `parse_lookup`, `parse_hubs` and `Prefix60::parse`.
- `dane_tlsa_answer`: `parse_tlsa` on a DNS answer, `tlsa_query` on a host name.
- `whitelist_policy`: `Whitelist::parse` and the host and path checks on request text.
- `login_respond`: `login::respond` on a request target.

Build and run as in `../../radiod_client/fuzz/README.md`: `cd fuzz && cargo +nightly fuzz run <target> -- -max_total_time=120`.
