# Reading hams.com traffic in Wireshark

Someone monitoring the air opens a capture in stock Wireshark with our plug-ins (see `wireshark/README.md`) and reads callsigns, requests
and text instead of bytes. The plug-ins are tested against sample captures of test traffic, which are made as follows.

The UDP samples are written by Rust examples in `daemons/ham_quac` and `daemons/hams_net_bcast` (see the `ham_quac` story).
They use the small pcapng writer in `daemons/ham_quac/examples/support/pcapng.rs`, whose test and anchors are with `ham_quac`. The
QUAC sample runs the real client and server through a full opening, a file request, a text session, a change of address and a resumed
opening. The UDP 8444 sample holds every neighbour frame kind, the routing, grant, hub-list and CRL channels, the subscription and cookie
datagrams and the deprecation-list gossip lines.

The TCP samples come from `make_stream_samples.py`, which takes a free loopback port (`[@ANCHOR: wireshark_samples_free_port]`), records
a connection through a forwarder (`[@ANCHOR: wireshark_samples_forward]`) and writes it as pcapng
(`[@ANCHOR: wireshark_samples_write_pcapng]`, `[@ANCHOR: wireshark_samples_block]`): a login and command on our none-cipher Dropbear
(`[@ANCHOR: wireshark_samples_ssh]`) and a request over integrity-only TLS (`[@ANCHOR: wireshark_samples_tls]`).
