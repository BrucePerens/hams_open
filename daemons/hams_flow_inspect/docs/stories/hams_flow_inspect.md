# RF packet inspector (HAM-0023)

Reads the start of each flow toward RF on an allowed port from nftables NFQUEUE and drops what is not RFC 9150 TLS (8443), ssh with cipher none (2022) or plain HTTP and DNS (80, 53). Fails closed toward RF; never queues a packet that does not touch an RF interface. Specified in hams_com `ham_rfc/rfcs/HAM-0023-rf-packet-inspector.md`; the runbook is `docs/RUNBOOK.md`.

- [@ANCHOR: hams_flow_inspect_client_hello] A ClientHello is accepted only if its whole cipher-suite list is TLS_SHA256_SHA256 (0xC0B4) and TLS_SHA384_SHA384 (0xC0B5); TLS 1.2 NULL suites and every other suite are refused as soon as they are seen, and a hello not yet complete is "more".
- [@ANCHOR: hams_flow_inspect_server_hello] A ServerHello (or HelloRetryRequest) must select one of those two suites.
- [@ANCHOR: hams_flow_inspect_ssh_kexinit] An ssh start is the banner `SSH-2.0-` and then a KEXINIT whose client-to-server and server-to-client cipher lists are each exactly `none`; the lists are in the clear.
- [@ANCHOR: hams_flow_inspect_plain_start] A plain-port start must not begin with a TLS record or `SSH-`, and must not be `CONNECT `.
- [@ANCHOR: hams_flow_inspect_dns] A DNS datagram must be a well-formed one-question query header and not an ssh banner.
- [@ANCHOR: hams_flow_inspect_packet] The decision for one queued packet: follow the TCP flow's bytes in order (first 16384 per direction), drop on bad content, no state, out of order, fragments, unexpected ports and a full table; accept and mark when both directions passed (plain ports: the client's start); counted.
- [@ANCHOR: hams_flow_inspect_sweep] Undecided flows are forgotten after 30 s, passed flows after 10 s, bad flows after 60 s.
- [@ANCHOR: hams_flow_inspect_parse_queued] The packets in one nfnetlink_queue datagram: id, mark and the IP bytes.
- [@ANCHOR: ham_inspect:render_inspect_table] The nft table `inet hams_inspect` that queues flows touching `rf_ifaces` on the inspected ports, with no bypass, and copies the pass bit into the conntrack mark.
