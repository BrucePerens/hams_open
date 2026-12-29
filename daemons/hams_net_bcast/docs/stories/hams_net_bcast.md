# Hamlink reliable broadcast (shared crate)

The part of the reliable-broadcast design (`docs/design/hams-net-reliable-broadcast.md` in hams_shared, sections 1.2 and 2.2) that the relay and the node packages share. No networking: the caller resolves the signing certificate (chain, CRL) into a `Signer`, supplies the clock and does the HTTP fetches. Decisions D1 to D11 are built to the recommended answers.

- [@ANCHOR: hams_net_bcast_channel_id] A channel id is `SHA-256("hams-bcast-v1\0" || namespace || 0x00 || name)[0..16]`.
- [@ANCHOR: hams_net_bcast_message] A message carries channel, namespace and name, `seq`, `issued_at`, publisher callsign, the SHA-256 of the whole new file, a one-byte `delta_format` (0 whole file or head, 1 zstd patch-from), the signing certificate's fingerprint, the payload and the signature.
- [@ANCHOR: hams_net_bcast_signing_bytes] The publisher signs every field but the signature, with the SHA-256 of the payload in its place; the presented certificate chain is not signed (it is bound by the fingerprint).
- [@ANCHOR: hams_net_bcast_encode] Fixed wire layout, strings and signature with 2-byte lengths, payload with a 4-byte length; a message that presents its signer's certificate chain adds a count byte and each certificate with a 2-byte length after the payload (a message without one is byte for byte the old form).
- [@ANCHOR: hams_net_bcast_decode] A short message, trailing bytes, a payload above 64 KiB, or a chain with no certificate, an empty one, more than 4, or above 4096 bytes is refused.
- [@ANCHOR: hams_net_bcast_signer_certificate] The first certificate of a message's chain is its signer's only when its SHA-256 is the message's certificate fingerprint; the receiver checks it to its pinned roots and CRLs, so no certificate is fetched or published beforehand.
- [@ANCHOR: hams_net_bcast_signer] The signing certificate as the caller resolved it: serial, validity and P-256 key.
- [@ANCHOR: hams_net_bcast_issuer_signer] A pinned relay issuer key as the signer of `hams.com` channels: the fingerprint of its SubjectPublicKeyInfo and the key, valid for all time.
- [@ANCHOR: hams_net_bcast_reject] The reasons a message is dropped.
- [@ANCHOR: hams_net_bcast_verify_envelope] The signature is checked first, then the channel hash, the certificate validity at `issued_at`, and `issued_at` no more than 24 hours ahead of the receiver (skipped for a CRL message).
- [@ANCHOR: hams_net_bcast_seq_accept] `seq` is kept per channel and certificate serial: the same serial needs a higher `seq`; a different serial is accepted only with a later `notBefore` (a rotated certificate), and an older certificate is refused.
- [@ANCHOR: hams_net_bcast_seq_retain] The table keeps only the channels `keep` accepts; a node that stops following a hub forgets its `seq`, so the same version is fetched again if the hub returns to the list.
- [@ANCHOR: hams_net_bcast_apply_delta] A zstd patch-from is applied to the held bytes with the window capped at 8 MiB and the output at 1 MiB.
- [@ANCHOR: hams_net_bcast_action] The outcome of a message: dropped, a verified new file to store, or a fetch of the whole file.
- [@ANCHOR: hams_net_bcast_receive] Envelope, then seq, then the delta (format 1, only on exactly `seq - 1`) or whole file, then the hash. A gap, a missing base, an unknown format, a head or a hash mismatch becomes a fetch.
- [@ANCHOR: hams_net_bcast_file_matches] A whole file, rebuilt or fetched, must hash to the announced SHA-256 and be at most 1 MiB.
- [@ANCHOR: hams_net_bcast_channel_id_type] `ChannelId`: the 16 bytes of a channel id.
- [@ANCHOR: hams_net_bcast_cursor] `Cur`: a read position over the wire bytes (the unread rest); every read is length-checked.
- [@ANCHOR: hams_net_bcast_seen] `Seen`: what a node stored for a channel: the signing certificate's serial and `notBefore`, and the highest accepted `seq`.
- [@ANCHOR: hams_net_bcast_seq_table] `SeqTable`: one `Seen` per channel.
- [@ANCHOR: hams_net_bcast_held] `Held`: the version a subscriber holds, its `seq` and its bytes.
- [@ANCHOR: hams_net_bcast_cursor_take] `Cur::take`: the next n bytes, `None` if fewer remain.
- [@ANCHOR: hams_net_bcast_cursor_arr] `Cur::arr`: the next N bytes as a fixed array.
- [@ANCHOR: hams_net_bcast_cursor_u16] `Cur::u16`: a big-endian 2-byte length.
- [@ANCHOR: hams_net_bcast_cursor_string] `Cur::string`: a length-prefixed UTF-8 string.

The zstd command line (`--patch-from`) and the Rust `zstd` crate are tested against each other in both directions (`tests/integration/bcast.rs`).

## Host tables (`src/hosts.rs`, design note `docs/design/hams-net-host-tables.md`, sections 1 and 2)

- [@ANCHOR: hams_net_hosts_owner_of] A host name's owner is the label immediately left of `.ham`.
- [@ANCHOR: hams_net_hosts_owner_label] A callsign's owner label is its lower-case base call (`K6BP/M` is `k6bp`).
- [@ANCHOR: hams_net_hosts_valid_name] A name is `[a-z0-9-]` labels of 1 to 63 bytes, at most 253 bytes, ending in `.ham` with a label before it.
- [@ANCHOR: hams_net_hosts_valid_addr] An address that is unspecified, loopback, link-local, multicast or IPv4-mapped is refused.
- [@ANCHOR: hams_net_hosts_parse_line] A line is exactly `ADDR NAME` with one space; aliases, comments and blank lines are dropped.
- [@ANCHOR: hams_net_hosts_parse] A file is read line by line; bad lines are counted and dropped, the rest kept; an owner channel keeps only names its callsign owns, the aggregate any `.ham` name.
- [@ANCHOR: hams_net_hosts_canonical] The canonical file is `ADDR NAME` lines sorted by name, IPv4 before IPv6, then address.
- [@ANCHOR: hams_net_hosts_merge] The names of an owner the subscriber follows come only from that owner's channels, so a stale aggregate never brings back a removed name.
- [@ANCHOR: hams_net_hosts_entry] `Entry`: one host-table line; `name` is the lower-case `.ham` host name, `addr` its IPv4 or IPv6 address.
- [@ANCHOR: hams_net_hosts_parsed] `Parsed`: `entries` are the kept lines, sorted and de-duplicated; `dropped` counts the lines that failed a check.

## Nearest-first ranker (`src/rank.rs`, design note `docs/design/hams-net-host-tables.md`, sections 4.1 and 4.3)

- [@ANCHOR: hams_net_rank_class] `Class`: the kind of link a route leaves by; LAN sorts before tunnel before RF.
- [@ANCHOR: hams_net_rank_class_of_iface] `class_of_iface`: `wg*`, `tun*`, `gre*` are tunnels; `wlan*`, `br-wifi`, `br-fast` are RF; the rest LAN.
- [@ANCHOR: hams_net_rank_route] `Route`: destination prefix, Babel metric (0 = directly connected) and link class.
- [@ANCHOR: hams_net_rank_parse_routes] `parse_routes` reads AREDN `dump-installed-routes` lines; only installed table-20 routes below the infinite metric count.
- [@ANCHOR: hams_net_rank_rank_kind] `Rank`: connected, a cost band, or no route; sorts in that order.
- [@ANCHOR: hams_net_rank_band] `band`: costs fall into bands about 25 percent wide, so small metric noise never reorders addresses.
- [@ANCHOR: hams_net_rank_ranker] `Ranker`: remembers each address's last band so it moves only when its cost is more than 10 percent beyond the band edge.
- [@ANCHOR: hams_net_rank_locate] `Ranker::locate`: an address costs what its longest matching route costs; no route means unreachable.
- [@ANCHOR: hams_net_rank_rank] `Ranker::rank` orders each name's addresses per family by band, then class, then canonical order; keeps the eight nearest; unreachable addresses sort last and stay.
- [@ANCHOR: hams_net_rank_parse_route_line] `parse_route_line`: one `add route` line; anything not an installed finite table-20 route is skipped.
- [@ANCHOR: hams_net_rank_contains] `contains`: whether an address lies inside a prefix of the same family.

## Host-table store and renderer (`src/store.rs`, design note sections 3 and 6)

- [@ANCHOR: hams_net_store_file_name] A channel is stored as `<namespace>~<name>.zst`.
- [@ANCHOR: hams_net_store_write_atomic] Files are written to a dotfile beside the target and renamed, so a reader never sees half a file.
- [@ANCHOR: hams_net_store_save] `save` keeps a channel's current file zstd-compressed, replacing the stored version.
- [@ANCHOR: hams_net_store_load] `load` returns every stored channel; a missing store is empty and a damaged file is skipped.
- [@ANCHOR: hams_net_store_merged] `merged` reads owner channels as their callsign and the `hams.com` channel as the aggregate; an owner's channels beat the aggregate, and several channels of one owner are united.
- [@ANCHOR: hams_net_store_hosts_bytes] The hosts file keeps the order the ranker gave, one `ADDR NAME` line per entry.
- [@ANCHOR: hams_net_store_publish] `publish` writes the hosts file only when its bytes changed and says whether it did, so dnsmasq is signalled only on a real change.

## Kernel-route ranker (`src/kernel.rs`, design note section 4.2)

- [@ANCHOR: hams_net_kernel_route] `KernelRoute`: destination, on-link or via a gateway, interface class and route priority.
- [@ANCHOR: hams_net_kernel_parse_routes] `parse_routes` reads `ip route show` text of both families; blackhole-type routes and junk lines are skipped.
- [@ANCHOR: hams_net_kernel_parse_line] `parse_line`: one route line, `default` meaning prefix length 0.
- [@ANCHOR: hams_net_kernel_key] `key`: an address's tier from its longest matching route (0 on-link LAN, 1 tunnel, 2 anything else, 3 no route) and its priority.
- [@ANCHOR: hams_net_kernel_rank] `rank` orders each name's addresses per family by tier then priority, keeps the eight nearest and keeps unreachable ones last.

## Node renderer (`src/store.rs` pass, `src/bin/hams_node_hosts.rs`)

- [@ANCHOR: hams_net_store_mode] `Mode`: ranking costs come from Babel (AREDN node) or the kernel routes (any other host).
- [@ANCHOR: hams_net_store_pass] `pass`: load the stored channels, merge, rank by the given route text and publish; says whether the hosts file changed.
- [@ANCHOR: hams_net_node_hosts_main] `hams_node_hosts run`: every minute reads the route source, renders the table nearest first and reloads dnsmasq only when the file changed; a failed route source keeps the last routes.
- [@ANCHOR: hams_net_node_hosts_sh] `sh`: run a shell command and return its output when it succeeded.

## Routing data (`src/routing.rs`, HAM-0024 sections 4 and 7)

- [@ANCHOR: hams_net_routing_prefix] A prefix is an address with a length and no host bits; a routing line never carries a bare address.
- [@ANCHOR: hams_net_routing_prefix_parse] `addr/len` is read only with the length in range and the host bits clear.
- [@ANCHOR: hams_net_routing_prefix_covers] A prefix covers another of the same family when it is the same or shorter and contains it.
- [@ANCHOR: hams_net_routing_error] A bad file is refused whole, with the first bad line and why.
- [@ANCHOR: hams_net_routing_link_kind] A link is `rf` or `tunnel`.
- [@ANCHOR: hams_net_routing_attach] An attach line names a member /60 and may carry the member's signed statement (a counter, the signature, the certificate fingerprint) and, in-band, the member certificate chain (comma-separated DER hex, at most 4), which is how a node that saw no message from the member resolves it.
- [@ANCHOR: hams_net_routing_file] A routing file holds `hub`, `link` and `attach` lines, nothing else.
- [@ANCHOR: hams_net_routing_parse] Every line must match its form exactly, so an endpoint address, a port or stray text refuses the file.
- [@ANCHOR: hams_net_routing_canonical] The canonical file is one fact per line, sorted, LF; parsing it gives the same file back.
- [@ANCHOR: hams_net_routing_two_way] A link is used only when both hubs list each other.
- [@ANCHOR: hams_net_routing_hub_list] The `hams.com/hamlink-hubs` file holds `hub` lines (an IPv6 /56 or /52, or an IPv4 /8 to /32 of a delegated block) and `gateway` lines (a /48 and any SIIT /96).
- [@ANCHOR: hams_net_routing_hub_list_parse] A missing format line or a bad line refuses the whole hub list, so a router keeps the last good one.
- [@ANCHOR: hams_net_routing_hub_list_canonical] The canonical hub list is the format line `hamlink-hubs 1`, then the sorted lines, LF; a list with no hub left is the format line alone.
- [@ANCHOR: hams_net_routing_grants] The two grant lists as sets of /60s: what hams.com granted and, per hub, what that hub granted, and the callsign each /60 went to.
- [@ANCHOR: hams_net_routing_attach_covered] A hub may carry a member /60 only when the hub is in the hub list and hams.com granted the /60, or the hub's own block covers it and the hub's grant list holds it.
- [@ANCHOR: hams_net_routing_grant_list_parse] A grant list starts with the format line `hamlink-grants 1`; each line is `grant <CALL> <member /60> <serial>`, and any other line refuses the whole list (a router keeps the last good one).
- [@ANCHOR: hams_net_routing_grant_list_canonical] The canonical grant list is the format line and the sorted, de-duplicated lines, LF; a list with no grant is still a file.
- [@ANCHOR: hams_net_routing_grant_add] A hub operator grants a /60 that lies inside the hub's own block and is not yet granted; it takes the next serial of the list, and is refused when the list already holds the largest serial.
- [@ANCHOR: hams_net_routing_grant_remove] Removing a grant is revoking it: the next published list no longer holds the /60.
- [@ANCHOR: hams_net_hub_grants_run] `hams_hub_grants FILE add --block PREFIX CALL PREFIX60 | remove PREFIX60 | list` edits the hub operator's canonical grant file; a bad file or a refused grant exits 2 and leaves the file as it was.
- [@ANCHOR: hams_net_hub_grants_main] The tool prints what it did and exits 2 with a message on any error.
- [@ANCHOR: hams_net_hub_grants_publish] `hams_hub_grants FILE publish --call HUB --key KEY.pem --chain CHAIN.pem --server HOST:PORT` signs the list with the operator's member certificate key and posts it with the certificate chain to `POST /bcast/<channel>` of (HUB, `hamlink-grants`), using the server's current head seq plus one (1 for a new channel); the server's refusal is printed and exits 2, and a missing list file is refused.
- [@ANCHOR: hams_net_hub_grants_http] The tool speaks plain HTTP/1.0 to the server (no chunked replies) with no client library.
- [@ANCHOR: hams_net_hub_issue_admit] `hams_hub_issue admit` is the hub operator's offline vouching: it signs the router certificate for the callsign the operator gives (no hams.com account needed), grants the next free /60 of the hub's own block (or the one named by `--prefix`) in the grant file, (a callsign that already holds a /60 in the block keeps it: admitting it again only renews the certificate), and writes both files or neither; a /60 outside the block, a full block, or a hub certificate without the hub policy refuses and writes nothing.
- [@ANCHOR: hams_net_hub_issue_router_cert] A router certificate is end-entity, carries the operator's callsign in the Subject, policy `.2.1` and the hub callsign extension `.1.7`, is valid 90 days from the hub's clock (notBefore one day earlier) but never past the hub certificate's own notAfter, and is refused once the hub certificate has expired by that clock and is signed with the hub certificate's key, which must be the key of a certificate carrying policy `.2.5`.
- [@ANCHOR: hams_net_hub_issue_read] A router reads a router certificate and the hub certificate above it into the facts `accept_hub_issued` takes: the hub certificate chains to the pinned root (time not checked, the hub's time decides) and the router certificate verifies under the hub certificate's key.
- [@ANCHOR: hams_net_hub_issue_revoke] `hams_hub_issue revoke` adds a router certificate serial to the hub's `hamlink-hub-revoked` file and, when given the member key, chain and server, publishes it as the next seq of that channel; a serial already listed is refused.
- [@ANCHOR: hams_net_hub_issue_flags] Flags are `--name value` pairs; an unknown, repeated or valueless flag is a usage error.
- [@ANCHOR: hams_net_hub_issue_publish_step] Publishing takes the hub callsign, member key, chain and server together or not at all.
- [@ANCHOR: hams_net_hub_issue_after_oid] The hub policy and the hub callsign are found by their DER object identifier under hams.com's arc.
- [@ANCHOR: hams_net_hub_issue_hub_callsign] The hub callsign is the UTF8String inside the `.1.7` extension, of a router certificate or a hub certificate.
- [@ANCHOR: hams_net_hub_issue_main] The tool prints what it did and exits 2 with a message on any error.
- [@ANCHOR: hams_net_hub_cert_allocate_60] The next free /60 of a hub's own block is the lowest one no grant holds; a full block yields none.
- [@ANCHOR: hams_net_hub_cert_sign_revoked_head] The revocation list is published as a head signed over the list by the hub operator's member certificate key on `(hub, "hamlink-hub-revoked")`, as the grant list is.
- [@ANCHOR: hams_net_routing_sign_grant] Both messages share one builder: the channel, hash and envelope are the same, only the payload differs.
- [@ANCHOR: hams_net_routing_present_chain] A whole-file or delta message carries the signer's certificate chain (leaf first) so a receiver that never saw the certificate can check it; a head does not.
- [@ANCHOR: hams_net_routing_sign_grant_head] The post carries a head signed over an empty payload beside the whole file, as the server's `POST /bcast` requires.
- [@ANCHOR: hams_net_routing_statement_bytes] The member signs the /60, the hub callsign and a counter.
- [@ANCHOR: hams_net_routing_statement_ok] A statement verifies only for its own /60, hub and counter under the member certificate key.
- [@ANCHOR: hams_net_routing_claim] A hub's claim on a /60: certificate `notBefore` and statement counter.
- [@ANCHOR: hams_net_routing_winning_claim] Of two hubs claiming one hams.com-granted /60 the newer statement wins; an exact tie refuses both.
- [@ANCHOR: hams_net_routing_prefix_network] A prefix's network address has every bit past its length cleared.
- [@ANCHOR: hams_net_routing_lines] A file is read as LF-ended lines; an empty file has none, a missing final LF or non-UTF-8 text refuses it.
- [@ANCHOR: hams_net_routing_join_sorted] A canonical file is its lines sorted, de-duplicated and LF-ended.
- [@ANCHOR: hams_net_routing_unhex] Hex text is read only as lower-case hex of even length.
- [@ANCHOR: hams_net_flood_route_channel] A hub's routing channel is `(callsign, "hamlink-route")`.
- [@ANCHOR: hams_net_flood_wire] Neighbours exchange hello (root hash), list pages, head requests, pushes, fetches and files.
- [@ANCHOR: hams_net_flood_encode_frame] Every frame begins with the sender's callsign in clear, then a kind byte and the body.
- [@ANCHOR: hams_net_flood_decode_frame] A short, over-long or unknown frame is refused.
- [@ANCHOR: hams_net_flood_node] A router follows the hub channels of the hub list and holds what it accepted and what it is still fetching.
- [@ANCHOR: hams_net_flood_set_hubs] A new hub list drops the stored and pending channels of hubs no longer listed, and their `seq` records, so a hub listed again is fetched again.
- [@ANCHOR: hams_net_flood_add_peer] A neighbour that comes up is greeted with the root hash.
- [@ANCHOR: hams_net_flood_remove_peer] A neighbour that goes down is forgotten as a holder.
- [@ANCHOR: hams_net_flood_root] The root hash is SHA-256 over the sorted (channel, seq) of every stored channel; a pending head is not in it.
- [@ANCHOR: hams_net_flood_serve_head] A router serves the last accepted message of a stored channel as the head.
- [@ANCHOR: hams_net_flood_serve_seq] A router serves the current file only for the seq it holds.
- [@ANCHOR: hams_net_flood_serve_delta] A router serves the delta only for the one version it holds, in delta format.
- [@ANCHOR: hams_net_flood_handle] A frame from a neighbour is verified, stored or queued for fetch, and forwarded to every neighbour but the sender; a different root hash is answered with list pages, and only newer heads are asked for.
- [@ANCHOR: hams_net_flood_handle_any] The protocol handling behind `handle`: every frame kind is processed here, and `handle` then applies the RF filter to what it returns.
- [@ANCHOR: hams_net_flood_pages] A list is sent in pages of 45 (channel, seq) pairs, one frame each.
- [@ANCHOR: hams_net_flood_push] A message on a channel not in the hub list is dropped; routing channels skip the future-issued_at check.
- [@ANCHOR: hams_net_flood_tick] Each tick drops hubs silent for 3 days (local monotonic clock), says hello, and retries every pending fetch from the next neighbour that showed that seq.
- [@ANCHOR: hams_net_flood_refresh_due] A hub re-issues its file at least every 24 hours.

## Link-state database and route computation (`src/lsdb.rs`, HAM-0024 sections 6, 7 and 9)

- [@ANCHOR: hams_net_lsdb_route] A route is a prefix, the hub that announces it, the neighbour to send through and the path cost.
- [@ANCHOR: hams_net_lsdb_member_key] A member certificate resolved by fingerprint is its key, `notBefore` and callsign.
- [@ANCHOR: hams_net_lsdb] The database holds hub files, the hub list, both kinds of grant list and the deprecation list.
- [@ANCHOR: hams_net_lsdb_set_hub_list] A new hub list drops the files of hubs no longer listed.
- [@ANCHOR: hams_net_lsdb_set_grants] The grant lists are replaced as a whole.
- [@ANCHOR: hams_net_lsdb_set_deprecated] Deprecated /60s and hub callsigns are dropped from every result.
- [@ANCHOR: hams_net_lsdb_set_file] A routing file that does not parse is refused whole and the last good one stays.
- [@ANCHOR: hams_net_lsdb_remove_file] A hub whose file aged out of the flood node is forgotten.
- [@ANCHOR: hams_net_lsdb_set_neighbour_down] The local router's down neighbours are left out of every path it computes.
- [@ANCHOR: hams_net_lsdb_usable] Only hubs in the hub list, not deprecated, with a file held, take part.
- [@ANCHOR: hams_net_lsdb_paths] Dijkstra over links both ends list; an edge costs what its tail lists, the cheaper of rf and tunnel; ties go to the lower callsign.
- [@ANCHOR: hams_net_lsdb_attachments] A member /60 counts when a grant covers it and it is not deprecated; among several hubs the highest signed `(notBefore, gen)` wins, equal or unsigned claims lose, and a lone claim needs no statement. A statement counts only when its certificate carries the callsign the grant list names for that /60.
- [@ANCHOR: hams_net_lsdb_compute] Routes are the block of every reachable hub plus the entitled /60s in the interest set that a hub block with the same path does not already cover; no path, no route.
- [@ANCHOR: hams_net_lsdb_installer] The kernel table, or a fake, sits behind a two-call trait.
- [@ANCHOR: hams_net_lsdb_reconcile] New and changed routes are installed, stale ones removed, and a failed change is retried by the next call.
- [@ANCHOR: hams_net_lsdb_hub_calls] The callsigns of the hub list in force.
- [@ANCHOR: hams_net_flood_hub_list_channel] The hub list channel is `(hams.com, "hamlink-hubs")`.
- [@ANCHOR: hams_net_flood_member_grants_channel] The member-grant channel is `(hams.com, "hamlink-grants")`.
- [@ANCHOR: hams_net_flood_followed] A router follows the two hams.com lists and each listed hub's routing and grant channels.
- [@ANCHOR: hams_net_flood_hub_grants_channel] A hub's own grant channel is `(callsign, "hamlink-grants")`; the two hams.com lists and every listed hub's routing and grant channels are followed, and only routing files age out.

## Router: flood node, database and route install joined (`src/router.rs`)

- [@ANCHOR: hams_net_router] A hub's router joins the flood node, the database and the installer; its own callsign must be in the hub list.
- [@ANCHOR: hams_net_router_new] A router starts from the hub list shipped in its package.
- [@ANCHOR: hams_net_router_use_hub_list] A new hub list changes the followed hubs and forgets the files and grants of hubs that left.
- [@ANCHOR: hams_net_router_set_interest] The /60s its own members use decide which member routes are installed.
- [@ANCHOR: hams_net_router_set_deprecated] The deprecation list is handed to the database.
- [@ANCHOR: hams_net_router_add_peer] A neighbour that comes up is greeted by the flood node.
- [@ANCHOR: hams_net_router_remove_peer] A neighbour that goes down is forgotten by the flood node.
- [@ANCHOR: hams_net_router_set_neighbour_down] A neighbour whose adjacency is down is skipped as a first hop at the next refresh, so routes over it are withdrawn at once and an alternate path is used.
- [@ANCHOR: hams_net_router_handle] A frame is flooded, then the database and the kernel table are brought up to date.
- [@ANCHOR: hams_net_router_tick] The hello timer floods a tick, refreshes, and so retries failed route changes.
- [@ANCHOR: hams_net_router_errors] File and route-change errors are kept for the log until taken.
- [@ANCHOR: hams_net_router_changed] A stored file is parsed once per `seq`.
- [@ANCHOR: hams_net_router_refresh] New lists and routing files load into the database (a bad one keeps the last good), aged-out hubs are forgotten, and the computed routes are installed.
- [@ANCHOR: hams_net_liveness] A hub records the last RF hello and the WireGuard handshake age of each neighbour.
- [@ANCHOR: hams_net_liveness_rf_hello] A hello from a neighbour is noted with the monotonic time.
- [@ANCHOR: hams_net_liveness_tunnel] The handshake age of a tunnel is noted, or none.
- [@ANCHOR: hams_net_liveness_up] A tunnel is up with a handshake younger than 3 minutes, an RF link until 3 hellos of 60 s are missed.
- [@ANCHOR: hams_net_own_file] A hub's own routing file holds its block, the configured links that are up and its attachments.
- [@ANCHOR: hams_net_routing_sign_grant_list] A hub operator publishes the canonical grant list as a whole-file message on their own callsign's `hamlink-grants` channel, signed with their member certificate key like any broadcast message.
- [@ANCHOR: hams_net_routing_grant_update] A router's result for a hub grant message: loaded, fetch the whole file, not a hub's channel, dropped by the envelope or seq rule, or a bad list (last good kept).
- [@ANCHOR: hams_net_routing_accept_hub_grants] A router replaces a hub's grant set only from a message on the hub's own callsign channel for a hub in the hub list, signed with a certificate issued to that callsign, that passes the envelope, seq and hash checks and parses; a removed grant drops out with the next list.


## UDP transport and the real route install (`src/daemon.rs`, `src/iproute.rs`)

- [@ANCHOR: hams_net_daemon_neighbour] A neighbour is a callsign and the UDP address its frames come from and go to.
- [@ANCHOR: hams_net_daemon] The daemon is the router, one UDP socket and the neighbour list.
- [@ANCHOR: hams_net_daemon_new] The caller binds the socket; every neighbour is greeted at start.
- [@ANCHOR: hams_net_daemon_bring_up] A neighbour heard again is marked up and greeted.
- [@ANCHOR: hams_net_daemon_send] Frames go to their neighbours; a send error drops the frame, as the next hello and the pending-fetch retry cover it.
- [@ANCHOR: hams_net_daemon_step] A frame counts only from a configured neighbour's address naming that neighbour's callsign; each minute neighbours silent for 3 minutes go down, the node ticks, and down neighbours still get a hello.
- [@ANCHOR: hams_net_iproute_hop] A neighbour is reached by a device and, off a point-to-point link, a link-local gateway.
- [@ANCHOR: hams_net_iproute] Link-state routes are installed with `ip` under protocol 201 and metric 50, below a BGP route's.
- [@ANCHOR: hams_net_iproute_new] The real installer runs the system `ip`.
- [@ANCHOR: hams_net_iproute_with_runner] A test gives the installer its own way to run the arguments.
- [@ANCHOR: hams_net_iproute_run_ip] A failed `ip` command returns its message.
- [@ANCHOR: hams_net_iproute_family] A prefix's family is the `ip` flag `-4` or `-6`.
- [@ANCHOR: hams_net_iproute_install] `ip route replace PREFIX [via GW] dev DEV metric M proto 201`; an IPv4 prefix goes through the IPv6 gateway (`via inet6`); an unknown neighbour is an error.
- [@ANCHOR: hams_net_iproute_remove] `ip route del PREFIX proto 201`.

## Certificate store (`src/certs.rs`, feature `x509`, on by default; the relay turns it off)

- [@ANCHOR: hams_net_certs_store] The store holds pinned roots, the revoked serials of the CRLs a root signed (no CRL held means nothing is revoked), the intermediate certificates on hand, the signer certificates presented so far and the pinned relay issuer keys.
- [@ANCHOR: hams_net_certs_unix] A certificate time is read as unix seconds; one before 1970 is unreadable.
- [@ANCHOR: hams_net_certs_asn1_at] Unix seconds become a certificate time as text, never through the C `time_t`, so dates past 2038 work on 32-bit routers; past the year 9999 is refused.
- [@ANCHOR: hams_net_certs_sec1] A certificate's P-256 key is read as 65 uncompressed SEC1 bytes, anything else is refused.
- [@ANCHOR: hams_net_certs_callsign] The callsign is the one Subject attribute under the HAM-0008 OID.
- [@ANCHOR: hams_net_certs_new] The store is built from PEM bundles; a CRL is kept only when the CA it names as issuer (a root or an intermediate on hand) signed it, and it revokes only certificates that issuer issued (issuer name plus serial).
- [@ANCHOR: hams_net_certs_trusted] A certificate counts when it chains to a pinned root (never one from a message) through the rest of the message's chain and the intermediates on hand, ignoring dates (the envelope check dates it at `issued_at`), and neither it nor a certificate above it is revoked.
- [@ANCHOR: hams_net_certs_signer] A `hams.com` channel is signed by a pinned issuer key named by its SPKI fingerprint; any other channel by the certificate the message presents in its chain (first cert, hashing to the fingerprint) when it is trusted and its callsign is the channel's namespace; a message with no chain has no signer.
- [@ANCHOR: hams_net_certs_member_key] A member certificate named by its hex fingerprint gives its key, `notBefore` and callsign when the chain presented with the `attach` line (first certificate hashing to the fingerprint) or an earlier message chain (kept in memory) presents it and it is still trusted.
- [@ANCHOR: hams_net_certs_inherit] A reloaded store takes over the signer certificates the old one has seen.

## The node binary (`src/linkconf.rs`, `src/bin/hams_node_linkstate.rs`)

- [@ANCHOR: hams_net_linkconf] The configuration names the callsign, the UDP bind, the hub list, roots and certificates (each may be given more than once), CRLs, issuer keys, the optional interest file, the metric and the neighbours.
- [@ANCHOR: hams_net_linkconf_parse] A setting given twice, an unknown line, a missing required setting or no neighbour is refused, naming the line.
- [@ANCHOR: hams_net_linkconf_issuer_keys] A relay issuer key is 130 hex digits on a line.
- [@ANCHOR: hams_net_linkconf_interest] The interest file is one member /60 per line.
- [@ANCHOR: hams_node_linkstate_main] The binary takes the configuration path and exits 1 with the error on failure.
- [@ANCHOR: hams_node_linkstate_store] The certificate files are read into a store; a failed re-read keeps the old store.
- [@ANCHOR: hams_node_linkstate_read_pem] The PEM files named are joined into one bundle.
- [@ANCHOR: hams_node_linkstate_run] The binary starts from the package hub list, steps the daemon every 200 ms and re-reads certificates and interest every minute.

## Hub-issued router certificates (HAM-0026)
- [@ANCHOR: hams_net_hub_cert_accept] A router accepts a hub-issued router certificate only when it is attached to the hub the certificate names, the hub certificate may issue and names the same hub, both verify, the hub is in the hub list and granted the operator's /60, the certificate is valid at the hub's time, and neither it nor the hub certificate is on a list the router holds; a list it does not hold refuses nothing.
- [@ANCHOR: hams_net_hub_cert_revoked_parse] The channel `(hub callsign, "hamlink-hub-revoked")` is the format line `hamlink-hub-revoked 1` and one `revoked <lower-case hex serial>` line per withdrawn router certificate; a bad line refuses the whole list.
- [@ANCHOR: hams_net_hub_cert_revoked_canonical] The canonical list is the format line and the sorted serials, LF.
- [@ANCHOR: hams_net_hub_cert_hub_time] A router with no reliable clock judges validity at the `issued_at` of the hub's latest signed message.
- [@ANCHOR: hams_net_hub_cert_issued] `HubIssued` is what the caller read from the certificates: `operator` (Subject callsign), `router_serial` and `hub_serial` (lower-case hex), `router_hub` (hub callsign in the router certificate), `hub_names` (hub callsign in the hub certificate), `router_not_before` and `router_not_after` (Unix seconds), `hub_policy_issues` (policy .2.5), `chain_ok` (the caller verified hub certificate to Relay Root and router certificate under the hub key) and `member` (the operator's /60).
- [@ANCHOR: hams_net_hub_cert_context] `Context` is what the router holds: `attached_hub`, `list` (hub list), `grants`, `hub_revoked` (the hub's revocation list) and `relay_revoked` (the hams.com CRL serials), each list `None` when not held, and `hub_time`.
- [@ANCHOR: hams_net_certs_accept_hub_router] The certificate store reads the X.509 facts of a hub-issued router certificate and of the hub certificate above it, judges both certificates' dates at that time (chain verification itself runs without a clock), and applies the acceptance rule; with no clock of its own the router takes the time from the hub's latest signed message, and a hub revocation list it does not hold, or cannot parse, refuses nothing.
- [@ANCHOR: hams_net_certs_admission] `HubAdmission` is what the router holds for that decision: `attached_hub`, `list`, `grants`, `member` (the operator's /60), `hub_revoked` (the bytes of the hub's revocation file, if held), `messages` (the broadcast messages held, the source of the hub's time) and `now` (the router's own reliable clock, or `None`).
- [@ANCHOR: hams_net_certs_hub_callsign] The hub callsign is read from the UTF8String extension 1.3.6.1.4.1.66926.1.7.
- [@ANCHOR: hams_net_certs_has_policy] A hub certificate may issue when its certificatePolicies lists 1.3.6.1.4.1.66926.2.5.
- [@ANCHOR: hams_net_certs_hex_serial] A serial is read as lower-case hex, the form of the `revoked` lines.
- [@ANCHOR: hams_net_certs_extension] An extension is found by walking the DER of the certificate.
- [@ANCHOR: hams_net_certs_tlv] One DER element is split into tag, content and rest.
- [@ANCHOR: hams_net_certs_oid_text] An OBJECT IDENTIFIER body is written as dotted text.
- [@ANCHOR: hams_net_flood_hub_revoked_channel] A hub's revocation channel is `(callsign, "hamlink-hub-revoked")`, followed for every hub of the list.
- [@ANCHOR: hams_net_router_admit_hub_issued] A router admits a peer presenting its router certificate and the hub certificate only through the lists it holds: the operator's own /60 on the attached hub's grant list, the hub's `hamlink-hub-revoked` file (none held, or a bad one, refuses nothing) and, with no clock, the time of the hub's latest message.
- [@ANCHOR: hams_net_router_hub_revoked_file] The router hands out the attached hub's revocation file as it holds it, and the link-state daemon writes it to `hub_revoked_out` when it changes, where hams-ssh-certs reads it.
- [@ANCHOR: hams_net_daemon_require_admission] Neighbours put under admission are down, and their frames ignored, until a certificate frame that the rule accepts arrives.
- [@ANCHOR: hams_net_daemon_admit] `Admit` is the rule that decides, from the router and the chain a peer presented, whether the peer is admitted.
- [@ANCHOR: hams_net_daemon_present] A router with a hub-issued certificate sends its chain to every neighbour at start and at every hello.
- [@ANCHOR: hams_net_daemon_set_rf] The binary marks each neighbour not listed as a `tunnel` link as RF, so no `key:` channel is sent to it.
- [@ANCHOR: hams_net_certs_cert_callsign] The callsign of a certificate's Subject, upper case.
- [@ANCHOR: hams_net_hub_cert_refusal] `Refusal` names the first rule that failed: `NotAttached`, `HubMismatch`, `HubMayNotIssue`, `ChainFailed`, `HubNotListed`, `NoGrant`, `NotValidAtHubTime`, `RouterRevoked`, `HubCertRevoked`.
- [@ANCHOR: hams_net_daemon_inject] A hub operator's own message (head with the signer's chain, and the whole file) is handled as from `LOCAL` and flooded; it is accepted only when the router holds the file at that `seq` afterwards.
- [@ANCHOR: hams_net_daemon_head] The last message accepted for a channel, so the publisher can take the next `seq`.
- [@ANCHOR: hams_net_local_publish_field] The string value of a name in the flat JSON the publish step writes.
- [@ANCHOR: hams_net_local_publish_chain] The certificates (DER) of a PEM text, in order.
- [@ANCHOR: hams_net_local_publish_serve_one] One request on the hub's local publish endpoint: `GET /bcast/<id>/head` answers the held head or 404, `POST /bcast/<id>` injects the head and file (201), a refusal is 422.
- [@ANCHOR: hams_net_local_publish_serve] Every connection waiting on the loopback listener is answered, each with two seconds to send its request.
- A neighbour that must present a hub-issued certificate is judged again at every Cert frame: a certificate revoked after admission takes the neighbour down (the HAM-0026 offline QEMU test, `openwrt/image/tools/hub_offline_test.py`, checks this).
- [@ANCHOR: hams_net_local_publish_channel_of] The channel id of a `/bcast/<32 hex digits>` path; anything else is none.

## AREDN reachability probe (design note section 4)

- [@ANCHOR: hams_net_probe_serve_udp] `serve_udp` echoes each datagram on the gossip port back to its sender.
- [@ANCHOR: hams_net_probe_serve_http] `serve_http` answers `GET /bcast/probe/head` with a fixed body and anything else with 404.
- [@ANCHOR: hams_net_probe_answer] A client that sends nothing or goes away is dropped after five seconds and the server carries on.
- [@ANCHOR: hams_net_probe_check_udp] `check_udp` sends a ping to the peer and fails with the leg named if no echo arrives in time.
- [@ANCHOR: hams_net_probe_check_http] `check_http` fetches the probe path over TCP; connect, read and answer failures are named.
- [@ANCHOR: hams_net_probe_main] `hams_net_probe serve|check` runs both legs against a peer behind another AREDN node and exits 0 only when both pass.

Lab run, 2026-12-24, two stock AREDN 4.26.10.0 x86-64 nodes in QEMU joined by a DtD link (`openwrt/hams-lab/tools/aredn_reach_test.py`): `serve 8444 8444` on one relay, `check <peer> 8444 8444` on the other. With the stock default LAN mode (direct) both legs pass with no node configuration. With the node in NAT mode both fail until it has port forwards for UDP and TCP 8444 to the relay, then pass. The table of settings is in `openwrt/hams-lab/README.md`.

## The CRL subscriber (`crl_sub`, program `hams_node_crl`)

As a node operator, I want the certificate revocation lists to arrive by reliable broadcast, so that a revocation reaches my node without waiting for its daily download (HAM-0006 section 7.2, HAM-0004).

- [@ANCHOR: hams_net_crl_sub] The subscriber follows `hams.com/crl-identity` and `hams.com/crl-relay`, believing only the pinned relay issuer keys.
- [@ANCHOR: hams_net_crl_sub_have] `Have`: `seq`, the CRL number held (0: none); `der`, the CRL held in DER, the base a pushed patch applies to.
- [@ANCHOR: hams_net_crl_sub_got] `Got`: `Nothing`; `Send` a datagram to the upstream; `Store` (`name` the channel, `seq` the CRL number, `der` the CRL); `Fetch` by download.
- [@ANCHOR: hams_node_crl_args_struct] `Args`: `crl`, the file written; `keys`, the pinned issuer keys; `upstream`, host and port; `fetch`, the download command.
- [@ANCHOR: hams_net_crl_sub_sub] A `SUB` carries the channel id, the CRL number held and the upstream's cookie.
- [@ANCHOR: hams_net_crl_sub_on_cookie] A new cookie is kept and the `SUB` repeated with it at once.
- [@ANCHOR: hams_net_crl_sub_handle] A verified message with a higher CRL number than the one held is stored (whole file, or a patch from exactly the version before) or, when it brings no usable file, downloaded. Anything else is ignored.
- [@ANCHOR: hams_net_crl_sub_new] `CrlSub::new(call, keys)`: a subscriber sending as `call`; `None` unless it is 1 to 16 callsign characters.
- [@ANCHOR: hams_net_crl_sub_unframe] Removes the sender's callsign from a datagram (HAM-0006 section 11); a too long, cut off or malformed field drops it.
- [@ANCHOR: hams_node_crl_main] `hams_node_crl --call CALL --crl FILE --keys FILE [--upstream HOST:PORT] [--fetch CMD]`.
- [@ANCHOR: hams_node_crl_args] Every option takes a value; `--crl` and `--keys` are needed, the upstream defaults to `www.ham:8444`.
- [@ANCHOR: hams_node_crl_run] A `SUB` for each channel every ten minutes; a newer version that arrives without its file runs the download command.
- [@ANCHOR: hams_node_crl_socket] The socket is connected to the upstream, so only its datagrams arrive.
- [@ANCHOR: hams_node_crl_path] Each channel's files sit beside FILE: `FILE.identity`, `FILE.relay`, each with a `.seq`.
- [@ANCHOR: hams_node_crl_have] The CRL number and DER held, as `hams-ssh-fetch` or this program left them.
- [@ANCHOR: hams_node_crl_keep] A received CRL is written as PEM with its number, and FILE rebuilt from both lists.
- [@ANCHOR: hams_node_crl_write] Every file is replaced in one step.

## Shadow run beside BIRD (HAM-0024 section 14)

- [@ANCHOR: hams_net_shadow_bgp_route] A BGP route of the kernel table is a prefix, a gateway if any and a device.
- [@ANCHOR: hams_net_shadow_parse_bgp] `ip -6 route show proto bird` is read into BGP routes; lines without a prefix or a device are skipped.
- [@ANCHOR: hams_net_shadow_diff] A disagreement is a prefix only the router computed, a prefix only BGP has, or one with different first hops.
- [@ANCHOR: hams_net_shadow_compare] The computed routes are compared with BGP's by prefix, device and gateway, in prefix order.
- [@ANCHOR: hams_net_shadow_describe] Each disagreement is one line of text for the log.
- [@ANCHOR: hams_net_shadow_report] With `shadow on` the router installs nothing; once a minute it logs a summary and the disagreements, but only when they changed.
- [@ANCHOR: hams_node_linkstate_shadow_report] The binary reads `ip -6 route show proto bird` once a minute in shadow mode and prints what `report` returns.

## Delegated address blocks (`src/delegation.rs`, HAM-0024 section 8)

- [@ANCHOR: hams_net_delegation_proof] The proof of a delegation is a trust anchor's approval or a verified RPKI chain; RPKI outranks the anchor and a deeper chain outranks a shallower one.
- [@ANCHOR: hams_net_delegation_proof_rank] A proof's rank is (RPKI or not, chain depth); the larger wins.
- [@ANCHOR: hams_net_delegation] A verified delegation names a block (IPv6 or IPv4), the issuer whose lists may entitle inside it, and its proof.
- [@ANCHOR: hams_net_delegation_entitled] The answer for a prefix is the delegation that entitles it, a refusal, or no cover.
- [@ANCHOR: hams_net_delegation_resolve] Among the delegations covering a prefix the best proof wins; equal best proofs of different issuers refuse the prefix and never pick one; one issuer's blocks never conflict.
- [@ANCHOR: hams_net_lsdb_set_issuer] Another issuer's hub list and grant lists are held beside hams.com's, and count only inside a block a delegation gives that issuer.
- [@ANCHOR: hams_net_lsdb_set_delegations] The verified delegations in force; replaced as a whole.
- [@ANCHOR: hams_net_lsdb_remove_issuer] An issuer whose delegation ended is forgotten, with the files of hubs only it listed.
- [@ANCHOR: hams_net_flood_issuer_list_channel] A delegated issuer's hub list channel is `(issuer, "hamlink-hubs")`.
- [@ANCHOR: hams_net_flood_issuer_grants_channel] A delegated issuer's member grant channel is `(issuer, "hamlink-grants")`.
- [@ANCHOR: hams_net_flood_set_issuers] The node follows the two list channels of each delegated issuer beside the hams.com lists; channels of an issuer no longer named are dropped.
- [@ANCHOR: hams_net_router_set_delegations] A router given verified delegations follows each issuer's lists, loads them into the database, and routes that issuer's hubs inside the delegated blocks; withdrawing the delegation withdraws the routes.
- [@ANCHOR: hams_net_flood_refollow] Whenever the hubs or the issuers change, the followed channels are recomputed and stored files, pending fetches and `seq` records of channels no longer followed are dropped.
- [@ANCHOR: hams_net_router_follow] The router tells the node to follow every entitled hub and delegated issuer, and forgets lists and loaded-file records of those that left.
- [@ANCHOR: hams_net_router_issuers] The issuers named by the delegations other than hams.com, each once.
- [@ANCHOR: hams_net_lsdb_hub_entries] A hub counts when hams.com lists it, or another issuer lists it inside a block that issuer wins; a refused overlap or no cover leaves it out, and hams.com keeps a callsign both list.
- [@ANCHOR: hams_net_own_publish] A hub configured with its member key publishes its own routing file when the bytes differ from the held one and at least every 24 hours; a refused try waits 60 seconds.
- [@ANCHOR: hams_net_own_publish_sign] The file is signed with the member certificate key; `seq` is the larger of the Unix time and the held `seq` plus one, so a restarted hub is not behind its neighbours.
- [@ANCHOR: hams_net_routing_sign_route_head] The routing file is handed over as a head signed over an empty payload beside the whole file.
- [@ANCHOR: hams_net_daemon_live_links] A link is listed while the neighbour's frames have arrived within the dead interval.
- [@ANCHOR: hams_net_linkconf_own] Publishing needs the hub's block, the key, the certificate chain and the links with kind and cost; without a key nothing is published.
- [@ANCHOR: hams_net_own_publish_step] Due is decided once a second from the neighbours heard, the held file and the time of the last publication.
- [@ANCHOR: hams_net_flood_set_rf] A neighbour marked as reached over RF is never sent a `key:` channel (push, file or list entry); the same content published under a licensed callsign's namespace is sent, so a holder without a callsign reaches RF only through a licensed station.
- [@ANCHOR: hams_net_flood_rf_filter] The RF filter is applied to every frame the flood node returns.

## Delegation proof (`src/delegation_proof.rs`)
- [@ANCHOR: hams_net_delegation_proof_verify] A delegation record is four signed lines (version, prefix, issuer, issuer key) and either an RPKI Signed Checklist with its CA certificates or one trust anchor's signature; the issuer is never `hams.com`.
- [@ANCHOR: hams_net_delegation_proof_record] A record that verifies gives the delegation with its proof and the issuer's key.
- [@ANCHOR: hams_net_delegation_proof_refusal] A refusal says which step failed: text, checklist, chain, resources, listing or anchor signature.
- [@ANCHOR: hams_net_delegation_proof_verify_checklist] The checklist's signer chains to a shipped RIR trust anchor locator, the attested resources are inside the signer's and the prefix is inside the attested ones.
- [@ANCHOR: hams_net_delegation_proof_chain] Every certificate is signed by a CA above it, is not expired and claims no more than that CA holds (RFC 3779, `inherit` allowed below the anchor and above the signer). No CRL or manifest is read.
- [@ANCHOR: hams_net_delegation_proof_read_checklist] An RSC (RFC 9323) is a CMS SignedData with one certificate and one signer whose signature covers the content.
- [@ANCHOR: hams_net_delegation_proof_certificate] The signer's certificate is taken from the SignedData; another content type, a second certificate or a second signer is refused.
- [@ANCHOR: hams_net_delegation_proof_content] The content gives the attested IP resources and the SHA-256 digests; `inherit` and other digest algorithms are refused.
- [@ANCHOR: hams_net_delegation_proof_checklist] A checklist holds the signer's certificate, the attested resources and the listed digests.
- [@ANCHOR: hams_net_delegation_proof_blocks] IP address blocks are read as ranges per family, with the families marked `inherit`.
- [@ANCHOR: hams_net_delegation_proof_address] An address bit string is the lowest or highest address of its block.
- [@ANCHOR: hams_net_delegation_proof_within] A range is inside a set when one range of the set holds it.
- [@ANCHOR: hams_net_delegation_proof_prefix_range] A prefix is compared as a range.
- [@ANCHOR: hams_net_delegation_proof_spki] A locator's key is the base64 after its comments and URIs.
- [@ANCHOR: hams_net_delegation_proof_is_ca] A CA certificate has basicConstraints CA true.
- [@ANCHOR: hams_net_delegation_proof_signed_by] A certificate is under another when the names match and the signature verifies.

- [@ANCHOR: hams_net_delegation_files] A node holds the delegation records named by its `delegation` settings that verified.
- [@ANCHOR: hams_net_delegation_files_reload] Every minute the files are read again: a missing file withdraws the delegation, a refused one keeps the last good record, and an issuer name claimed with two keys is not used.
- [@ANCHOR: hams_net_delegation_files_read] A record file is read only up to one byte past the size limit, so an oversized one is refused.
- [@ANCHOR: hams_net_delegation_files_list] The router is given the delegations in force.
- [@ANCHOR: hams_net_delegation_files_signer] A delegated issuer's two list channels are signed by the delegation's key and nothing else; the key signs no other channel.
- [@ANCHOR: hams_net_flood_delegation_channel] A delegation record floods on its issuer's channel `hamlink-delegation <prefix>`, signed by the key the record names.
- [@ANCHOR: hams_net_delegation_files_record_signer] A node accepts such a message only when it carries the whole record, the proof verifies and channel, issuer, prefix and key agree; it meets the channel from a neighbour's list.
- [@ANCHOR: hams_net_flood_delegation_files] The records held from neighbours are verified again every minute and applied with the configured ones.
- [@ANCHOR: hams_net_delegation_files_flooded] The holder withdraws by publishing the record again with a last line `withdrawn`; that also withdraws the same record given as a file.
- [@ANCHOR: hams_node_linkstate_unix_now] Certificate expiry is judged by the system clock.
