# hams_flow_inspect

## Data structures

### `Inspector` [@ANCHOR: hams_flow_inspect_inspector]

`src/flow.rs`. The TCP and UDP flows being followed, and the counters. `flows` maps a flow's two address and port pairs to its state, `quac` follows the UDP 8443 flows, and `counts` holds named counters: `passed`, and one `dropped_<kind>_<cause>` for each reason a packet was dropped.

### `Kind` [@ANCHOR: hams_flow_inspect_kind]

`src/flow.rs`. What a flow on an inspected port must look like, chosen by the port: `Tls` (TCP 8443, RFC 9150 integrity-only TLS), `Ssh` (TCP 2022, ssh with cipher none), `Plain` (TCP 80, plain HTTP) and `Dns` (UDP 53, plain DNS). Traffic that does not match its kind is dropped.

### `Decision` [@ANCHOR: hams_flow_inspect_decision]

`src/flow.rs`. What to do with one queued packet. `Accept` lets it pass while the flow is still undecided; `AcceptMark` lets it pass and marks the flow so later packets bypass the queue; `Drop` discards it and carries the kind (or "-") and the cause, which name the counter raised.

### `Addr` [@ANCHOR: hams_flow_inspect_addr]

`src/flow.rs`. An IP address in one fixed shape: the first element says which address family it is and the 16-byte array holds the address, an IPv4 address using the first four bytes. It lets one flow table serve both families.

### `Key` [@ANCHOR: hams_flow_inspect_flow_key]

`src/flow.rs`. The identity of a TCP flow: one end's address and port, then the other end's address and port. It is the key of the inspector's flow table, so both directions of a connection are matched to the same state.

### `Dir` [@ANCHOR: hams_flow_inspect_tcp_direction]

`src/flow.rs`. One direction of a TCP flow being checked. `next` is the sequence number expected next, or none before it is known; `buf` collects the in-order opening bytes that are judged, up to a fixed limit; and `done` says this direction has been decided and needs no more data.

### `Flow` [@ANCHOR: hams_flow_inspect_tcp_flow]

`src/flow.rs`. The state of one TCP flow. `kind` is what it must look like, `c` and `s` the client and server directions, `bad` the cause once refused (every later packet is dropped), `passed` set once both sides were accepted, and `last` the time of the latest packet, used to forget idle flows.

### `Pkt` [@ANCHOR: hams_flow_inspect_struct_pkt]

`src/flow.rs`. The parsed fields of one IP packet, borrowing its payload: `src` and `dst` addresses, `sport` and `dport` ports, `tcp` holding the sequence number and flags for a TCP packet and none for UDP, and `payload` the bytes after the transport header.

### `Check` [@ANCHOR: hams_flow_inspect_check]

`src/hello.rs`. What the bytes seen so far say about a flow's opening. `More`: a valid start, but more bytes are needed to decide. `Ok`: decided, the start is acceptable. `Bad`: decided, refused, with a short reason that becomes part of the drop counter's name.

### `Cur` [@ANCHOR: hams_flow_inspect_cursor]

`src/hello.rs`. A cursor over the opening bytes of a flow as seen so far. `b` is those bytes and `at` the read position. Every read reports `More` instead of failing when the bytes have not yet arrived, so a hello split over several packets is judged correctly.

### `Queued` [@ANCHOR: hams_flow_inspect_queued]

`src/nfq.rs`. One packet taken from the netfilter queue. `id` is the number the verdict must be given for, `mark` the packet's firewall mark when queued (0 if none), and `ip` the IP packet itself, borrowed from the receive buffer.

### `Queue` [@ANCHOR: hams_flow_inspect_queue]

`src/nfq.rs`. A bound netfilter queue. `fd` is the netlink socket and `num` the queue number the firewall rules send packets to. Packets are read from it and each is answered with an accept or drop verdict.

### `Dir` [@ANCHOR: hams_flow_inspect_quac_direction]

`src/quac.rs`. One direction of a UDP 8443 flow that has not been admitted by a hello. `admitted` says the direction may pass, `seen` counts the data packets accepted toward admission, and `last_number` is the previous packet number, against which the next is compared.

### `Flow` [@ANCHOR: hams_flow_inspect_quac_flow]

`src/quac.rs`. The state of one UDP 8443 flow. `to_server` and `from_server` are its two directions, `id` the connection identifier once seen (a different one later is refused), `bad` set when something unacceptable was seen, until a hello arrives, and `last` the time of the latest packet.

### `Key` [@ANCHOR: hams_flow_inspect_quac_key]

`src/quac.rs`. The identity of a UDP flow: the client's address and port and then the server's, each in the caller's 19-byte form. Orienting it client first means packets of both directions find the same flow state.

### `Table` [@ANCHOR: hams_flow_inspect_quac_table]

`src/quac.rs`. The UDP 8443 flows being followed. Its one field, `flows`, maps a flow key to its state. An admitted flow is forgotten after a period without packets, so the table does not grow without end.

### `Cursor` [@ANCHOR: hams_flow_inspect_quac_cursor]

`src/quac.rs`. A cursor over the bytes of one QUAC packet, holding the slice not yet read. Each read (bytes, integers and QUIC variable-length integers) advances it and returns nothing when the packet is too short, so a truncated packet cannot cause a panic.
