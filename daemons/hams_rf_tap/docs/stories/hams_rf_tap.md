# Stories: hams_rf_tap (HAM-0031)

## Anyone can watch what a node puts on the air

Alice's node has one radio. She lists a collector in `/etc/config/hams_node_rf_tap`. The node starts `hams_rf_tap`
([@ANCHOR: hams_rf_tap_main], [@ANCHOR: hams_rf_tap_args]), which opens a packet socket on the radio interface
([@ANCHOR: hams_rf_tap_open]) and reads copies of the IP packets ([@ANCHOR: hams_rf_tap_capture],
[@ANCHOR: hams_rf_tap_recv]). It connects out over the wired interface only ([@ANCHOR: hams_rf_tap_connect]) and sends
pcapng ([@ANCHOR: hams_rf_tap_header], [@ANCHOR: hams_rf_tap_packet_block]). Bob runs `nc collector 7374 | wireshark -k -i -`
and sees each packet with its time, Alice's call sign, the interface and the direction. The collector
([@ANCHOR: hams_rf_tap_collector_main]) takes node streams ([@ANCHOR: hams_rf_tap_collector_node]) and viewers
([@ANCHOR: hams_rf_tap_collector_viewer]), and copies each packet to every viewer ([@ANCHOR: hams_rf_tap_collector_send]).

## The internet is down for a while

Packets wait in a fixed amount of RAM ([@ANCHOR: hams_rf_tap_ring_push], [@ANCHOR: hams_rf_tap_ring_next]); nothing is
written to disk. A packet leaves a collector's queue only when that collector acknowledges it
([@ANCHOR: hams_rf_tap_stream]). When more arrives than fits, the oldest goes and the gap is counted in the stream, as
are copies the kernel dropped ([@ANCHOR: hams_rf_tap_lost]). Radio traffic is never delayed: the tap only reads copies.

Inside: each block and option is framed ([@ANCHOR: hams_rf_tap_block], [@ANCHOR: hams_rf_tap_option]); socket errors are
reported ([@ANCHOR: hams_rf_tap_check]); each address of a collector's name is tried ([@ANCHOR: hams_rf_tap_connect_one]); the
collector starts empty ([@ANCHOR: hams_rf_tap_collector_init]) from its command line ([@ANCHOR: hams_rf_tap_collector_cli]).

## A Winlink login is not given away

The digits of a Winlink `;PR:` response, and the hashes on a `;FW:` line, in a TCP or UDP payload are `X` in the copy, never in the traffic, and the packet says
so ([@ANCHOR: hams_rf_tap_redact], [@ANCHOR: hams_rf_tap_scan_mask], [@ANCHOR: hams_rf_tap_flow_mask],
[@ANCHOR: hams_rf_tap_ip_parts], [@ANCHOR: hams_rf_tap_adjust_checksum]).

## Data structures of `redact.rs`

#### `Scan` (struct) [@ANCHOR: hams_rf_tap_scan]
**Purpose.** Remembers how far into a `;PR:` or `;FW:` line a byte stream has got. It is one small number. The flow code rebuilds it from the kept bytes for every segment, so a segment sent again is masked the same way as the first time.

| Field | Meaning |
|---|---|
| `0` | The state: outside, part of a prefix, in the response digits, on a forwarding line, or in one of its hashes. |

#### `Flow` (struct) [@ANCHOR: hams_rf_tap_flow_struct]
**Purpose.** The last bytes of one direction of one TCP or UDP flow, or of one fragmented datagram, kept unmasked in memory so that a line cut between segments is still found. At most 512 bytes are kept for each, and at most 256 flows.

| Field | Meaning |
|---|---|
| `key` | The protocol, addresses and ports, or the fragment identification. |
| `start` | The position of the first kept byte, a TCP sequence number where there is one. |
| `bytes` | The kept bytes. |

#### `Parts` (struct) [@ANCHOR: hams_rf_tap_parts_struct]
**Purpose.** Where the parts of one captured IPv4 or IPv6 packet are, after its headers and IPv6 extension headers have been walked. It is used only while that packet's copy is being masked.

| Field | Meaning |
|---|---|
| `addresses` | Source and destination addresses. |
| `protocol` | What follows the IP headers. |
| `body`, `end` | Where that starts and ends in the packet. |
| `fragment` | The offset and identification, when the packet is a fragment. |

#### `Redactor` (struct) [@ANCHOR: hams_rf_tap_redactor_struct]
**Purpose.** The masking state of one radio interface. Each capture thread owns one, so no lock is taken between a packet being read and it being queued for the collectors.

| Field | Meaning |
|---|---|
| `flows` | The kept flows, the most recently used last. |
