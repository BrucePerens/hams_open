# hams-hub-operator

OpenWrt/AREDN package of the hub operator's offline tools (`daemons/hams_net_bcast`, HAM-0026): `hams_hub_issue` and `hams_hub_grants`.

- `hams_hub_issue admit`: signs a 90-day router certificate with the hub certificate key (the one hams.com issued with policy `.2.5`) for the
  callsign the hub operator vouches for, from the router's CSR or public key, and grants the operator the next free /60 of the hub's own block
  in the grant list file. Works with no internet; add `--hub CALL --key KEY --chain CHAIN --server HOST:PORT` to publish the grant list as the next seq.
- `hams_hub_issue revoke`: adds a router certificate serial to `hamlink-hub-revoked` and optionally publishes it.
- `Makefile`: as `../hams-node-linkstate` (`--features vendored`, host cargo, SDK cross compiler). Not built on a device yet.
