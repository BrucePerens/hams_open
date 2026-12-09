# hams-node-linkstate

OpenWrt/AREDN package of `hams_node_linkstate` (`daemons/hams_net_bcast`, HAM-0024): the Hamlink hub's link-state router. Off by default.

- `Makefile`: builds the binary with the host's cargo, `--features vendored` (OpenSSL built from source and linked statically), against the SDK's
  cross compiler. Same variables as `../hams-node-hosts`; for the mt7621: `RUST_TARGET=mipsel-unknown-linux-musl RUST_BUILD_STD=1`.
  An SDK without built `libgcc`/`libatomic` needs their `pkginfo/*.provides` files (see `../hams-node/README.md`).
- `files/etc/init.d/hams-node-linkstate`: procd; writes `/var/run/hams/linkstate.conf` from UCI (`list neighbour 'CALL ip:port dev [gateway]'`) at each start.
  Refuses to start without `me` or a neighbour.
- `files/etc/config/hams_node_linkstate`: the settings (`daemons/hams_net_bcast/src/linkconf.rs`). `files/etc/hams-node/hamlink-hubs`: the shipped, empty hub list.
  The roots, CRLs, relay issuer keys and certificate bundle files are put in place by the node's certificate fetch, not by this package.

Verified 2026-12-09 (25.12.6 SDK ramips-mt7621, `--locked`): apk 1.9 MB, 4.9 MB MIPS32 PIE binary. Not run on a device. No x86_64 SDK on the dev box, so no x86_64 apk.
Tests: `python3 -m unittest discover -s openwrt/hams-node-linkstate/tests`.
