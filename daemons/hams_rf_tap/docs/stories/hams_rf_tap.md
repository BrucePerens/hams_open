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

The digits of a Winlink `;PR:` response in a TCP or UDP payload are `X` in the copy, never in the traffic, and the packet says
so ([@ANCHOR: hams_rf_tap_redact], [@ANCHOR: hams_rf_tap_scan_mask], [@ANCHOR: hams_rf_tap_flow_mask],
[@ANCHOR: hams_rf_tap_ip_parts], [@ANCHOR: hams_rf_tap_adjust_checksum]).
