# hams_rf_tap

## Data structures

### `Collector` [@ANCHOR: hams_rf_tap_collector_class]

`collector.py`. The collector that merges the nodes' capture streams into one. `interfaces` maps each interface description block (callsign and interface name) to its number in the merged stream, and `viewers` is the set of connected viewer writers. A viewer with too much unsent data is skipped until it catches up.

### `Held` [@ANCHOR: hams_rf_tap_held]

`src/lib.rs`. The ring's contents, under its lock. `first` is the sequence number of the oldest packet still held, `bytes` the memory counted against the limit (each packet's data plus an overhead), and `packets` the packets in sequence order.

### `Ring` [@ANCHOR: hams_rf_tap_ring]

`src/lib.rs`. Packets held in RAM for the collectors, never more than `limit` bytes, the oldest dropped first. `held` is the locked contents and `added` wakes collectors waiting for a new packet. Each packet has a sequence number and each collector keeps its own position.

### `Packet` [@ANCHOR: hams_rf_tap_packet]

`src/lib.rs`. One captured packet. `iface` is the interface's index in the node's list, `micros` the time in microseconds since 1970 UTC, `outbound` whether this node sent it onto the radio, `lost` how many the kernel dropped just before it, `redacted` whether something in it was masked, and `data` the IP packet.

### `Config` [@ANCHOR: hams_rf_tap_config]

`src/main.rs`. The command line of the node's capture daemon. `callsign` identifies the node, `ifaces` the radio interfaces captured, `uplink` the non-radio interface the stream leaves by (it may not be one of the radio ones), `collectors` where to send it, and `buffer` the ring size in bytes.

### `Capture` [@ANCHOR: hams_rf_tap_struct_capture]

`src/net.rs`. A packet socket that gets a copy of what one interface receives and sends. `fd` is the socket and `lost` the running count of copies the kernel dropped because the reader fell behind. It only reads, so falling behind never holds up the radio traffic.
