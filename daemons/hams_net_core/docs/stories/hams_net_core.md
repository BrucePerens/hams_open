# Hamlink shared core

Platform-free Rust crate shared by the local relay, hams-node and the phone apps. It mirrors the Python implementations; `tests/vectors/*.json` are read by both sides (parity). Consumers supply the directory transport, the clock and the WireGuard backend.

- [@ANCHOR: hams_net_core_siit_block_parse] A translation block is an IPv6 /48; any other length or anything inside 64:ff9b::/96 is refused.
- [@ANCHOR: hams_net_core_siit_embed] An IPv4 host in a domain maps to `<block>:<domain>:0:0:<IPv4>` (RFC 6052 /96 format), same as `ipv6_siit/siit_map.py`.
- [@ANCHOR: hams_net_core_siit_extract] The inverse; refuses other blocks and nonzero bits 64..95.
- [@ANCHOR: hams_net_core_boundary_check] A boundary config that would allow an encrypted service port (SSH, HTTPS, WireGuard, IKE, OpenVPN and so on) toward RF is refused.
- [@ANCHOR: hams_net_core_boundary_decide] Whether a packet may leave through an RF interface, in the order of the nftables chain from `ham_tls/ham_boundary.py`: ESP and known encrypted UDP/TCP ports refused as encrypted; listed plain or integrity-only (ham_tls) services allowed for new flows; established flows and ICMP echo allowed; everything else refused. Non-RF interfaces are not restricted. `tests/vectors/boundary.json` pins it to the rendered ruleset.
- [@ANCHOR: hams_net_core_prefix60_parse] A member prefix is an IPv6 /60 with zero host bits; anything else is refused.
- [@ANCHOR: hams_net_core_prefix60_contains] Whether an address lies inside a member /60.
- [@ANCHOR: hams_net_core_directory_lookup_request] The lookup request (path and Odoo JSON-RPC body) for a callsign or address; transport and credential are the consumer's.
- [@ANCHOR: hams_net_core_directory_hubs_request] The volunteer-hubs request.
- [@ANCHOR: hams_net_core_directory_parse_lookup] A lookup answer becomes a record (callsign, /60, WireGuard key, endpoint, interest set); an error status ("not found", "refused") is `None`; a record missing a field or with a bad /60 is an error, never a half record.
- [@ANCHOR: hams_net_core_directory_parse_hubs] A hubs answer becomes the ordered record list; a refusal is an empty list.
- [@ANCHOR: hams_net_core_directory_text] A required record field must be a non-empty string with no whitespace or control characters (the key and endpoint reach `wg set`).
- [@ANCHOR: hams_net_core_directory_record] One record from its JSON object.
- [@ANCHOR: hams_net_core_directory_payload] The answer body, wrapped in JSON-RPC `result` or bare, with its `status` checked.
- [@ANCHOR: hams_net_core_peers_new] A peer table is made for one internet interface; asking for one on an RF link is refused (WireGuard encrypts, 47 CFR 97.113(a)(4)).
- [@ANCHOR: hams_net_core_peers_on_packet] The first packet toward a member /60 asks the directory (lookup supplied by the consumer) and adds a peer for exactly that /60; later packets refresh it. A destination the directory does not know, or answers with a /60 not containing it, is not asked about again for 60 seconds; at most 4096 such refusals are kept, the oldest forgotten first.
- [@ANCHOR: hams_net_core_peers_expire] A peer with no traffic for more than ten minutes is removed; the keys removed are returned.

## Cross builds
Run `tools/cross_build.sh` (optional target list) to build a small probe binary for the OpenWrt/Linux musl targets (x86_64, aarch64, armv7, mipsel), Android and iOS, and record sizes in `target/cross_sizes.txt`. Pure Rust, so the musl targets link with rust-lld and no C toolchain; mipsel (tier 3, built with nightly build-std) links with the OpenWrt 25.12.6 ramips/mt7621 SDK gcc (default under `$AGENT_WORK_ROOT/tools/openwrt-sdk`, which is `~/agent_work` when unset, or set `MIPSEL_LINKER`; probe 745396 bytes); Android uses `ANDROID_NDK_HOME` (default: the NDK installed with sdkmanager under `$AGENT_WORK_ROOT/tools/android/ndk`); iOS needs a macOS host. Skipped targets are reported as SKIP, never silently.

## Policy (moved from ham_proxy)
`hams_net_core::policy` holds the whitelist (`Whitelist::parse`, `add_site`, `permits`, `permits_path`) and the Part 97 station-ID line (`format_utc`, `log_line`); `ham_proxy` re-exports them and keeps only its log sink. Behaviour is unchanged.

- [@ANCHOR: hams_net_core_policy_whitelist] `Whitelist`: the permitted destinations.
- [@ANCHOR: hams_net_core_policy_whitelist_parse] `Whitelist::parse(text)`: one entry per line (`example.org` exact, `*.example.org` subdomains), blank lines and `#` comments ignored; same file idea as `ham_tls/ham_policy.py`.
- [@ANCHOR: hams_net_core_policy_whitelist_permits] `permits(host)`: true for any `.ham` name, an exact entry, or a subdomain of a wildcard entry; case and trailing dot ignored.
- [@ANCHOR: hams_net_core_policy_format_utc] `format_utc(secs)`: unix time as `YYYY-MM-DDTHH:MM:SSZ`.
- [@ANCHOR: hams_net_core_policy_log_line] `log_line(secs, callsign, host, suite)`: one Part 97 station-ID line `time CALLSIGN -> host suite` (control characters in the host or suite become `?`; in the callsign they give `None`); `None` without a callsign.
- [@ANCHOR: hams_net_core_policy_whitelist_add_site] adds a signed-list host with its paths; [@ANCHOR: hams_net_core_policy_whitelist_permits_path] allows a request only when the host is listed and, if the entry names paths, the path is under one of them ([@ANCHOR: hams_net_core_policy_climbs]: it never climbs out of it with `..`, an escaped `..`, a backslash or a NUL).

## Login, signed list and DANE logic (moved from ham_proxy)
`hams_net_core::login` (nonce challenges, the `/.ham/login` answers), `signed_list` (Ed25519-signed whitelist verification) and `dane` (TLSA matching, query packet, response parser) hold the I/O-free logic; the primitives they need (hashes, Ed25519 check, base64, random bytes) come from the consumer through `crypto::Crypto` (`ham_proxy::crypto::OpensslCrypto`). `ham_proxy` keeps the sockets, TLS handshake, the session key agreement and the HTTP verifier, and re-exports the same functions with unchanged signatures. Behaviour is unchanged; ham_proxy's own tests pass unchanged.

- [@ANCHOR: hams_net_core_login_challenges] A member signs in over the ham link without a password: the proxy keeps the outstanding login challenges in memory.
- [@ANCHOR: hams_net_core_login_issue] `GET /.ham/login` hands out a fresh random 128-bit nonce, remembered for 120 seconds.
- [@ANCHOR: hams_net_core_login_take] A nonce can be answered once; a replayed or expired answer is refused.
- [@ANCHOR: hams_net_core_login_audience] The member's key signs `ham-login:<site>` plus the nonce, so a signature made for one site is useless at another.
- [@ANCHOR: hams_net_core_login_respond] `GET /.ham/login?serial&nonce&sig` is answered 200 with the callsign when hams.com confirms the signature, else 403 (and only for a callsign of 1 to 3 `/` parts of 1 to 8 letters or digits, with a letter and a digit); any other path goes to the site.
- [@ANCHOR: hams_net_core_dane_tlsa_matches] `tlsa_matches(cert_der, records)`: true only if a usage 3, selector 0 record with matching type 0, 1 or 2 pins the certificate; no records means refuse.
- [@ANCHOR: hams_net_core_dane_tlsa_query] `tlsa_query(host, port, id)`: the DNS packet asking for the TLSA records of `_port._tcp.host`; a host with an empty or over-long label (or name) is an error, never a truncated query.
- [@ANCHOR: hams_net_core_dane_parse_tlsa] `parse_tlsa(packet)`: the TLSA records of a DNS response; empty for an error response or garbage.
- [@ANCHOR: hams_net_core_dane_skip_name] Steps over a (possibly compressed) DNS name inside a response.
- [@ANCHOR: hams_net_core_signed_list_verify_list] checks the published signed whitelist (Ed25519 over the payload, then expiry) and returns a whitelist; [@ANCHOR: hams_net_core_signed_list_list_error] says why it was refused (malformed, bad signature, expired); [@ANCHOR: hams_net_core_signed_list_parse_utc] reads its `expires` time (digits only, a real calendar day, nothing before 1970; anything else is `None`) and [@ANCHOR: hams_net_core_signed_list_list_unhex] reads the hex public key file.
- [@ANCHOR: hams_net_core_dane_tlsa_type] `Tlsa`: tuple `(usage, selector, matching_type, data)`, one TLSA record: usage 3 is DANE-EE, selector 0 the full certificate, matching type 0/1/2 exact/SHA-256/SHA-512, data the bytes to compare.
- [@ANCHOR: hams_net_core_deprecation_new] `DeprecationList::new(crypto, public_key)`: an empty signed deprecation list that trusts one usign public key line.
- [@ANCHOR: hams_net_core_deprecation_seq] `seq()`: the held sequence number.
- [@ANCHOR: hams_net_core_deprecation_take_log] `take_log()`: the log lines `apply` produced since the last call; a signed full list with a lower seq than the held one is refused, the held list stays, and one line says so.
- [@ANCHOR: hams_net_core_deprecation_apply] `apply(crypto, body, sig)`: verifies a signed full list or delta (Ed25519, usign layout, key number must match) and applies it by sequence number only (full: not older; delta: `from` equals the held number and `seq` is greater); returns the changes to enforce, or none for a wrong signature, replay or gap. The stored chain is the last full list and the deltas after it (hams.com issues a new full list when a router is far behind), never trimmed; a reply carries at most 60 of them, so a neighbour far behind, or at 0, catches up from gossip alone over repeated requests.
- [@ANCHOR: hams_net_core_deprecation_gossip_request] `gossip_request()`: the line `HAMS-GOSSIP <seq>` a router sends a neighbour on UDP 8444.
- [@ANCHOR: hams_net_core_deprecation_gossip_reply] `gossip_reply(request)`: the stored chain of signed documents (only the deltas after the requester's number when it lies in the chain, so a long chain is caught up over several requests) (exactly as hams.com signed them) when the held list is newer than the neighbour's, else nothing; only signed documents are ever relayed.
- [@ANCHOR: hams_net_core_deprecation_accept_gossip] `accept_gossip(crypto, reply)`: applies a neighbour's reply line by line with the same checks as a document from hams.com; bad or non-fitting lines are skipped.
- [@ANCHOR: hams_net_core_deprecation_verified] The payload of a signed document only when its key number matches the enrolled key and the Ed25519 signature verifies.
- [@ANCHOR: hams_net_core_deprecation_entries_of] Reads the listed entries of a document; a revoked member certificate is kept as `cert:ISSUER:SERIAL`, an entry with an odd serial or issuer is dropped.

### `Config` [@ANCHOR: hams_net_core_boundary_config_struct]

**Purpose.** The ports a member node allows toward an RF interface, where encryption is forbidden (47 CFR 97.113(a)(4)). `check` refuses a config that would allow an encrypted service, and `decide` judges one flow against it. Same defaults as the router's `ham_boundary.DEFAULTS`.

**Definition.** `struct Config` in `daemons/hams_net_core/src/boundary.rs`.

| Field | Type | Meaning |
|---|---|---|
| `wg_port` | `u16` | WireGuard overlay listen port (always counted as encrypted UDP). |
| `ham_tls_port` | `u16` | Integrity-only TLS port (ham_tls). |
| `plain_tcp_ports` | `Vec<u16>` | Readable TCP services allowed toward RF. |
| `plain_udp_ports` | `Vec<u16>` | Readable UDP services allowed toward RF. |

**Notes.** `Default` gives WireGuard 51820, ham_tls 8443, plain TCP 80 and plain UDP 53. Plain data, owned by the caller, no locking.

### `Proto` [@ANCHOR: hams_net_core_boundary_proto_enum]

**Purpose.** The kind of one flow as seen at the forwarding point, the input to `decide` beside the `Config`.

**Definition.** `enum Proto` in `daemons/hams_net_core/src/boundary.rs`.

| Variant | Type | Meaning |
|---|---|---|
| `Tcp` | `(u16)` | TCP to a destination port. |
| `Udp` | `(u16)` | UDP to a destination port. |
| `IcmpEcho` | `` | ICMP echo request. |
| `Icmpv6Echo` | `` | ICMPv6 echo request. |
| `Esp` | `` | IPsec ESP (payload encryption). |
| `Other` | `` | Any other protocol or ICMP type. |

**Notes.** `Copy`; `Other` stands for any protocol or ICMP type not named, which is never forwarded.

### `Verdict` [@ANCHOR: hams_net_core_boundary_verdict_enum]

**Purpose.** The outcome `decide` returns for one packet: whether it may go on the RF interface and, if not, why.

**Definition.** `enum Verdict` in `daemons/hams_net_core/src/boundary.rs`.

| Variant | Type | Meaning |
|---|---|---|
| `Forward` | `` | May go on the interface. |
| `RefusedEncrypted` | `` | Refused because it is (or looks like) encrypted. |
| `RefusedOther` | `` | Refused because it is not on the allow list. |

**Notes.** `Copy`. Only `Forward` lets the packet through; the two refusals differ so the platform can count encrypted attempts separately from ordinary denials.

### `BadKey` [@ANCHOR: hams_net_core_crypto_bad_key_struct]

**Purpose.** The error `Crypto::ed25519_verify` returns when the key it was given cannot be used (not 32 bytes, or not a point on the curve), as opposed to a signature that merely does not verify.

**Definition.** `struct BadKey` in `daemons/hams_net_core/src/crypto.rs`.

It has no fields.

**Notes.** A unit struct with no fields; `Debug`, `PartialEq`, `Eq`. The callers (signed-list and deprecation checks) treat it as a refusal and never as success.

### `Entry` [@ANCHOR: hams_net_core_deprecation_entry_struct]

**Purpose.** One listed key of the signed deprecation list: a router peer that has been withdrawn, or a revoked member certificate.

**Definition.** `struct Entry` in `daemons/hams_net_core/src/deprecation.rs`.

| Field | Type | Meaning |
|---|---|---|
| `key` | `String` | WireGuard public key, or `cert:ISSUER_SHA256:SERIAL`. |
| `prefixes` | `Vec<String>` | Prefixes of the router, empty for a certificate. |

**Notes.** `Debug`, `Clone`, `PartialEq`, `Eq`. A certificate entry is `cert:ISSUER_SHA256:SERIAL` and has no prefixes; `entries_of` builds it only when both parts are plain alphanumerics, so a malformed one is dropped, not stored.

### `Change` [@ANCHOR: hams_net_core_deprecation_change_struct]

**Purpose.** What one signed document changed in the list, for the platform to enforce: it evicts and blocks `added` and lifts `removed`.

**Definition.** `struct Change` in `daemons/hams_net_core/src/deprecation.rs`.

| Field | Type | Meaning |
|---|---|---|
| `added` | `Vec<Entry>` | Entries newly listed. |
| `removed` | `Vec<Entry>` | Entries no longer listed. |

**Notes.** `Debug`, `Default`, `PartialEq`, `Eq`. `Default` is an empty change, which is what a document that changes nothing yields.

### `Line` [@ANCHOR: hams_net_core_deprecation_line_struct]

**Purpose.** One signed document kept in the chain a node hands to its neighbours, so a neighbour that is behind can replay the same signed lines.

**Definition.** `struct Line` in `daemons/hams_net_core/src/deprecation.rs`.

| Field | Type | Meaning |
|---|---|---|
| `full` | `bool` | True for a full list, false for a delta. |
| `from` | `u64` | For a delta, the sequence number it applies on top of; 0 for a full list. |
| `body` | `String` | The base64 document body exactly as received. |
| `sig` | `String` | The base64 usign signature exactly as received. |

**Notes.** Private to the module; never changed after it is stored. A full list clears the earlier chain.

### `DeprecationList` [@ANCHOR: hams_net_core_deprecation_list_struct]

**Purpose.** The held deprecation list of one node: the trusted signing key, the sequence number reached, the entries now listed and the chain of signed documents that produced them (for gossip on UDP 8444).

**Definition.** `struct DeprecationList` in `daemons/hams_net_core/src/deprecation.rs`.

| Field | Type | Meaning |
|---|---|---|
| `key` | `Vec<u8>` | The 32 raw bytes of the trusted Ed25519 public key, from the enrolment usign key line. |
| `keynum` | `Vec<u8>` | The 8-byte key number of that usign key, which every signature must carry. |
| `seq` | `u64` | The sequence number of the last document applied; 0 before any. |
| `entries` | `BTreeMap<String, Entry>` | The listed entries by key. |
| `chain` | `Vec<Line>` | The signed documents applied since the last full list, in order, replayed to a neighbour that is behind. |

**Notes.** Not shared: `apply` and `accept_gossip` take `&mut self`, so the caller serialises them. A document is accepted only if its signature verifies under the trusted key and its sequence rules hold, so a neighbour cannot make the node list or unlist anything.

### `Prefix60` [@ANCHOR: hams_net_core_directory_prefix60_struct]

**Purpose.** A member's IPv6 /60 with the host bits zero, held as the 128-bit number of its address.

**Definition.** `struct Prefix60` in `daemons/hams_net_core/src/directory.rs`.

| Field | Type | Meaning |
|---|---|---|
| `0` | `u128` | The address as a 128-bit integer; the low 68 bits are always zero. |

**Notes.** `Copy`. Made only by `Prefix60::parse`, which refuses any other length or set host bits, so every value in existence is a valid /60.

### `Record` [@ANCHOR: hams_net_core_directory_record_struct]

**Purpose.** One directory record: how to reach a member, as the members-only directory returns it.

**Definition.** `struct Record` in `daemons/hams_net_core/src/directory.rs`.

| Field | Type | Meaning |
|---|---|---|
| `callsign` | `String` | The member's callsign. |
| `prefix60` | `Prefix60` | The member's /60. |
| `public_key` | `String` | WireGuard public key. |
| `endpoint` | `String` | `host:port` of the WireGuard endpoint. |
| `interest` | `Vec<String>` | Interest set (callsigns and call-area digits). |

**Notes.** `Debug`, `Clone`, `PartialEq`, `Eq`; owned by the caller. The interest set is advisory and plays no part in routing.

### `IssueError` [@ANCHOR: hams_net_core_login_issue_error_enum]

**Purpose.** Why `Challenges::issue` could not hand out a nonce for the login challenge.

**Definition.** `enum IssueError` in `daemons/hams_net_core/src/login.rs`.

| Variant | Type | Meaning |
|---|---|---|
| `Random` | `` | The system random generator failed. |
| `Full` | `` | Too many unanswered challenges (or the table is unusable). |

**Notes.** `Debug`, `PartialEq`, `Eq`. Both are a refusal to log in now; `Full` bounds memory (at most 1024 unanswered challenges, each valid 120 s).

### `SessionRefused` [@ANCHOR: hams_net_core_login_session_refused_struct]

**Purpose.** The error a `SessionOpener` returns when it cannot open the session for a verified login, so the proxy answers the member with a refusal.

**Definition.** `struct SessionRefused` in `daemons/hams_net_core/src/login.rs`.

It has no fields.

**Notes.** A unit struct with no fields; `Debug`, `PartialEq`, `Eq`.

### `LinkType` [@ANCHOR: hams_net_core_peers_link_type_enum]

**Purpose.** The kind of link a `PeerTable` is made for: on an RF link no WireGuard peers are ever made.

**Definition.** `enum LinkType` in `daemons/hams_net_core/src/peers.rs`.

| Variant | Type | Meaning |
|---|---|---|
| `Internet` | `` | An internet link: peers allowed. |
| `Rf` | `` | An RF link: never. |

**Notes.** `Copy`. `PeerTable::new` refuses `Rf` (47 CFR 97.113(a)(4)), so an RF interface can never hold an encrypted overlay peer.

### `PeerTable` [@ANCHOR: hams_net_core_peers_table_struct]

**Purpose.** WireGuard peers made on demand on one internet interface: a packet to an unknown member /60 triggers a directory lookup and adds the peer, idle peers are removed, and a destination the directory did not know is not asked about again for a minute.

**Definition.** `struct PeerTable` in `daemons/hams_net_core/src/peers.rs`.

| Field | Type | Meaning |
|---|---|---|
| `lookup` | `L` | The directory lookup the platform supplies: the record whose /60 holds an address, or none. |
| `wg` | `W` | The platform's WireGuard backend that adds and removes peers. |
| `interface` | `String` | The interface name the peers are made on. |
| `idle` | `f64` | Seconds without traffic after which a peer is removed (600 by default). |
| `peers` | `Vec<(String, Prefix60, f64)>` | The live peers: public key, /60 and time of last use. |
| `refused` | `Vec<(Ipv6Addr, f64)>` | Destinations the directory did not know, with the time they were refused. |

**Notes.** Generic over the backend and the lookup so tests use fakes. Not thread safe: the platform calls it from one task, or wraps it in a lock as `hams_net_ffi` does.

### `Block` [@ANCHOR: hams_net_core_siit_block_struct]

**Purpose.** A translation block: the IPv6 /48 in which IPv4 hosts are embedded for the stateless SIIT mapping.

**Definition.** `struct Block` in `daemons/hams_net_core/src/siit.rs`.

| Field | Type | Meaning |
|---|---|---|
| `0` | `u128` | The block as a 128-bit integer; only the top 48 bits are kept. |

**Notes.** `Copy`. Made only by `Block::parse`, which refuses another length and any block overlapping 64:ff9b::/96.
