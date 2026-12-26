# Reading hams.com traffic in Wireshark

Someone monitoring the air opens a capture in stock Wireshark with our plug-ins (see `wireshark/README.md`) and reads callsigns, requests
and text instead of bytes. The plug-ins are tested against sample captures of test traffic, which are made as follows.

The UDP samples are written by Rust examples through a small pcapng writer: a section and interface header naming the stations
(`[@ANCHOR: wireshark_pcapng_new]`), one block per datagram (`[@ANCHOR: wireshark_pcapng_udp]`), saved to a file
(`[@ANCHOR: wireshark_pcapng_save]`), built from padded blocks (`[@ANCHOR: wireshark_pcapng_block]`) and options
(`[@ANCHOR: wireshark_pcapng_option]`).

The TCP samples come from `make_stream_samples.py`, which takes a free loopback port (`[@ANCHOR: wireshark_samples_free_port]`), records
a connection through a forwarder (`[@ANCHOR: wireshark_samples_forward]`) and writes it as pcapng
(`[@ANCHOR: wireshark_samples_write_pcapng]`, `[@ANCHOR: wireshark_samples_block]`): a login and command on our none-cipher Dropbear
(`[@ANCHOR: wireshark_samples_ssh]`) and a request over integrity-only TLS (`[@ANCHOR: wireshark_samples_tls]`).
