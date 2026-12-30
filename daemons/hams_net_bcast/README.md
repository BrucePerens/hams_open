# hams_net_bcast

## Data structures

### `Resolve` [@ANCHOR: hams_net_struct_resolve]

`src/daemon.rs`. A boxed function that turns a message's certificate fingerprint into its signer, or nothing if unknown. It only looks the signer up: the certificate chain, the revocation list and the callsign are checked by the caller before the signature is accepted.

### `Keys` [@ANCHOR: hams_net_struct_keys]

`src/daemon.rs`. The daemon's boxed member-key lookup: given a member certificate fingerprint in hex (and the chain presented with it), it returns the member's key and `notBefore`, or nothing. It is the owned form of the database's `KeyFn`.

### `Ranges` [@ANCHOR: hams_net_struct_ranges]

`src/delegation_proof.rs`. Address ranges of the two families as (is IPv6, first address, last address) with both ends included. The flag keeps IPv4 and IPv6 apart even though both are held as 128-bit numbers. Used to check that a delegated prefix lies within the resources of its certificate.

### `Peer` [@ANCHOR: hams_net_struct_peer]

`src/flood.rs`. A neighbour in the flooding network, either a WireGuard peer or an RF neighbour, as a number chosen by the caller. The flooding code never interprets it; it only addresses frames to it and remembers which neighbour showed which message.

### `Out` [@ANCHOR: hams_net_struct_out]

`src/flood.rs`. One frame the flooding node wants sent. `to` is the destination neighbour and `wire` the frame. The node does no input or output itself: it returns these and the caller puts them on the right link.

### `Stored` [@ANCHOR: hams_net_struct_stored]

`src/flood.rs`. One file the node holds for a channel. `msg` is the signed message that announced it, `file` its bytes, and `at` when it was stored, from which routing files that have not been renewed are dropped after the maximum age.

### `Pending` [@ANCHOR: hams_net_struct_pending]

`src/flood.rs`. A file announced by a neighbour that the node is still fetching. `msg` is the signed head of the file and `tries` counts the requests made so far, used to rotate through the neighbours that have shown it.

### `SignHead` [@ANCHOR: hams_net_struct_sign_head]

`src/hub_publish.rs`. The function that signs the head of one channel's list: it takes the signing key, the certificate fingerprint, the hub, the sequence number, the issue time and the list bytes, and returns the signed message to flood. It is passed in so the publisher does not fix the format.

### `Runner` [@ANCHOR: hams_net_struct_runner]

`src/iproute.rs`. A boxed function that runs one `ip` command given as its argument list and returns an error text on failure. The route installer calls it for every change, so tests can record the commands instead of changing the machine's routing table.

### `KeyFn` [@ANCHOR: hams_net_struct_key_fn]

`src/lsdb.rs`. The lookup the link-state database is given: from an `attach` line's certificate fingerprint and the chain that line presents in-band, it returns the member's key, or nothing if the certificate is not accepted. The database itself verifies no chains.

### `HubEntry` [@ANCHOR: hams_net_struct_hub_entry]

`src/lsdb.rs`. One hub as the database sees it while computing routes. `block` is its address block, `list` and `grants` the hub list and member grants of the issuer that entitles it, and `issuer` that issuer's name, or none for hams.com's own.
