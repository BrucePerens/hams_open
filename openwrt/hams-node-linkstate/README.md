# hams-node-linkstate

OpenWrt/AREDN package of `hams_node_linkstate` (`daemons/hams_net_bcast`, HAM-0024): the Hamlink hub's link-state router. Off by default.

- `Makefile`: builds the binary with the host's cargo, `--features vendored` (OpenSSL built from source and linked statically), against the SDK's
  cross compiler. Same variables as `../hams-node-hosts`; for the mt7621: `RUST_TARGET=mipsel-unknown-linux-musl RUST_BUILD_STD=1`.
  An SDK without built `libgcc`/`libatomic` needs their `pkginfo/*.provides` files (see `../hams-node/README.md`).
- `files/etc/init.d/hams-node-linkstate`: procd; writes `/var/run/hams/linkstate.conf` from UCI (`list neighbour 'CALL ip:port dev [gateway]'`) at each start.
  Refuses to start without `me` or a neighbour.
- `option block`, `key`, `chain` and `list link 'CALL rf|tunnel [cost]'`: the hub publishes its own routing file, signed with the member
  certificate key, when its links change and at least every 24 hours. The package installs no key; without `option key` nothing is published.
- `option shadow on`: shadow run beside BIRD: the routes are computed and compared with `ip -6 route show proto bird` (differences logged), none installed.
- `files/etc/config/hams_node_linkstate`: the settings (`daemons/hams_net_bcast/src/linkconf.rs`). `files/etc/hams-node/hamlink-hubs`: the shipped, empty hub list.
  This package ships no trust files. The daemon reads what the node already keeps current: the roots, intermediates and CRL
  of `hams-node-ssh-none` (paths from `hams_node_ssh_none`, default `/etc/hams-ssh/`; filled by `hams-ssh-fetch` from `www.ham`: CA bundle,
  intermediates, the identity and relay CRLs from the `/bcast/` channels) and the relay issuer key pin `/etc/hams-node/relay_issuer_keys` shipped by
  `hams-node` (a pin, so not fetched). If `anchors.pem` is not there yet (`hams-node-ssh-none` stops before its refresh while the node has no key), the init script runs `hams-node-ssh-none refresh`, which writes it from the packaged CA bundle without the network. The daemon re-reads them every minute. No certificate is fetched or published ahead: a
  hub's certificate arrives in the chain of its routing messages and is checked to the anchors (only the anchors are roots; the intermediates help
  build the chain and may sign CRLs). With no CRL held nothing is revoked.

Verified 2026-12-09 (25.12.6 SDK ramips-mt7621, `--locked`): apk 1.9 MB, 4.9 MB MIPS32 PIE binary. Not run on a device. No x86_64 SDK on the dev box, so no x86_64 apk.
Tests: `python3 -m unittest discover -s openwrt/hams-node-linkstate/tests`.
