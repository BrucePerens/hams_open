# hams-node-crl

OpenWrt/AREDN package of `hams_node_crl` (`daemons/hams_net_bcast`, HAM-0006 section 7.2): receives the certificate revocation lists by reliable broadcast from www.ham (UDP 8444) and writes the files `hams-node-ssh-none` checks certificates against. `hams-node-ssh-none` depends on it; it has no configuration of its own (`/etc/config/hams_node_ssh_none`: `enabled`, `crl`, and optionally `upstream`, default `www.ham:8444`). Every datagram it sends begins with the node owner's callsign (`/etc/hams-node/owner`); without one it is not started. The daily `hams-ssh-fetch` HTTP download stays as the catch-up, and the program runs it when a new version arrives without its file.

Tests: `python3 -m unittest discover -s openwrt/hams-node-crl/tests`; the program's own tests are in `daemons/hams_net_bcast/tests/integration/crl_sub.rs`.
