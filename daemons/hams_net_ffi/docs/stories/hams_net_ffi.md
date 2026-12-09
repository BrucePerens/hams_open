# hams_net_ffi

UniFFI bindings over `hams_net_core` for the Android app (Kotlin) and iOS (Swift); the bindings are generated from the built library, never checked in. Build and test: `gradle :core:test` in `android/` (builds the library and generates Kotlin).

- [@ANCHOR: hams_net_ffi_siit_embed] `siit_embed(block, domain, ipv4)`: the IPv6 address of an IPv4 host in a domain.
- [@ANCHOR: hams_net_ffi_siit_extract] `siit_extract(block, address)`: the inverse.
- [@ANCHOR: hams_net_ffi_peer_table_new] `PeerTable(directory, wireguard, interface, rfLink)`: on-demand peers; the platform supplies the directory lookup and WireGuard backend; an RF link is refused.
- [@ANCHOR: hams_net_ffi_peer_table_on_packet] `on_packet(destination, now)`: refresh or create the peer for a destination; its public key or null.
- [@ANCHOR: hams_net_ffi_peer_table_expire] `expire(now)`: remove idle peers.
- [@ANCHOR: hams_net_ffi_deprecation_new] `DeprecationList(crypto, publicKey)`: the signed deprecation list; the platform supplies Ed25519 and base64 (`PlatformCrypto`) and the usign public key line from enrolment.
- [@ANCHOR: hams_net_ffi_foreign_crypto_ed25519_verify] The platform's Ed25519 check behind the core's `Crypto` (a key that is not 32 bytes is refused before the platform is asked).
- [@ANCHOR: hams_net_ffi_deprecation_seq] `seq()`: the held sequence number.
- [@ANCHOR: hams_net_ffi_deprecation_take_log] `take_log()`: the log lines the core produced since the last call (a refused lower full list), for the platform's log.
- [@ANCHOR: hams_net_ffi_deprecation_apply] `apply(payload, signature)`: a signed full list or delta from hams.com; the changes to enforce (evict and block added, lift removed), or null when refused.
- [@ANCHOR: hams_net_ffi_deprecation_gossip_request] `gossip_request()`: the line to send a neighbour on UDP 8444.
- [@ANCHOR: hams_net_ffi_deprecation_gossip_reply] `gossip_reply(request)`: the stored signed chain for a neighbour that is behind, else nothing.
- [@ANCHOR: hams_net_ffi_deprecation_accept_gossip] `accept_gossip(reply)`: apply a neighbour's reply with the same checks as a document from hams.com.
- [@ANCHOR: hams_net_ffi_wg_public_key] `wg_public_key(private_key)`: the WireGuard public key of a 32-byte private key.
- [@ANCHOR: hams_net_ffi_wg_session_new] `WgSession(privateKey, peerPublic, index)`: a userspace WireGuard session (boringtun) with one peer; the app owns the VPN interface and a protected UDP socket.
- [@ANCHOR: hams_net_ffi_wg_encapsulate] `encapsulate(packet)`: an IPv6 packet from the VPN interface to the datagrams to send (a handshake first when no session is up).
- [@ANCHOR: hams_net_ffi_wg_decapsulate] `decapsulate(datagram)`: a datagram from the peer to the replies to send and the decrypted IPv6 packet, if any.
- [@ANCHOR: hams_net_ffi_wg_tick] `tick()`: timers (handshake retry, keepalive, rekey), about every 250 ms.

Swift: `tools/swift_bindings.sh [OUT_DIR]` generates `hams_net_ffi.swift` plus the C header and modulemap from the built library (any host), and on macOS builds the static library, compiles `swift/hello.swift` against the generated bindings with `swiftc` and runs it (SIIT round trip, refused address; verified on mac1 with the Command Line Tools only). With a full Xcode it also builds iOS and iOS-simulator static libraries and `HamsNetFfi.xcframework`; without Xcode it prints SKIP (mac1 has no Xcode, so the XCFramework step is untested).

### `NetError` [@ANCHOR: hams_net_ffi_net_error_enum]

**Purpose.** The one error type of the phone-app interface: every failure of the core is reported to Swift or Kotlin as a refusal with a readable reason.

**Definition.** `enum NetError` in `daemons/hams_net_ffi/src/lib.rs`.

| Variant | Type | Meaning |
|---|---|---|
| `Refused` | `{` | The core refused (bad address, RF link, backend error ...). |

**Notes.** Derives `uniffi::Error`, so the generated bindings throw it. `Display` writes the reason alone. Every function that can fail returns `Result<_, NetError>`; none panics for bad input.

### `SiitHost` [@ANCHOR: hams_net_ffi_siit_host_struct]

**Purpose.** The result of `siit_extract`: the domain number and the IPv4 address that an IPv6 address of the translation block stands for.

**Definition.** `struct SiitHost` in `daemons/hams_net_ffi/src/lib.rs`.

| Field | Type | Meaning |
|---|---|---|
| `domain` | `u16` | The domain number. |
| `ipv4` | `String` | The IPv4 address. |

**Notes.** A `uniffi::Record`, copied to the platform by value. Both fields are the answer for one address; nothing is kept.

### `DirectoryRecord` [@ANCHOR: hams_net_ffi_directory_record_struct]

**Purpose.** A member directory record as the platform's `DirectoryLookup` returns it: how to reach a member, with the /60 as text.

**Definition.** `struct DirectoryRecord` in `daemons/hams_net_ffi/src/lib.rs`.

| Field | Type | Meaning |
|---|---|---|
| `callsign` | `String` | The member's callsign. |
| `prefix60` | `String` | The member's "<addr>/60". |
| `public_key` | `String` | WireGuard public key. |
| `endpoint` | `String` | `host:port`. |

**Notes.** A `uniffi::Record` filled in by the platform code (Swift or Kotlin). The core parses `prefix60` with `Prefix60::parse` and drops the record when it is not a valid /60, so a bad directory answer makes no peer.

### `ForeignWg` [@ANCHOR: hams_net_ffi_foreign_wg_struct]

**Purpose.** Adapter that lets the core's `PeerTable` drive the platform's WireGuard backend: it implements the core `Wg` trait by calling the foreign `WireGuard` object.

**Definition.** `struct ForeignWg` in `daemons/hams_net_ffi/src/lib.rs`.

| Field | Type | Meaning |
|---|---|---|
| `0` | `Arc<dyn WireGuard>` | The platform's WireGuard backend. |

**Notes.** Private. `add_peer` and `remove_peer` always report success because the foreign interface has no error return; a backend failure is the platform's to handle.

### `Lookup` [@ANCHOR: hams_net_ffi_lookup_type]

**Purpose.** The boxed directory-lookup function the core `PeerTable` is made with: it takes the destination address and returns the directory record whose /60 contains it, or none.

**Definition.** `type Lookup` in `daemons/hams_net_ffi/src/lib.rs`.

It has no fields.

**Notes.** Private alias of `Box<dyn FnMut(Ipv6Addr) -> Option<Record> + Send>`. It wraps the platform's `DirectoryLookup`, so it is called only while the peer table's lock is held.

### `PeerTable` [@ANCHOR: hams_net_ffi_peer_table_struct]

**Purpose.** The phone-app handle of the on-demand WireGuard peer table (`hams_net_core::peers`): the platform tells it about traffic and it adds or removes peers through the platform's WireGuard.

**Definition.** `struct PeerTable` in `daemons/hams_net_ffi/src/lib.rs`.

| Field | Type | Meaning |
|---|---|---|
| `0` | `Mutex<CoreTable<ForeignWg, Lookup>>` | The core peer table behind a mutex, because the platform may call from several threads. |

**Notes.** A `uniffi::Object`, shared by reference count. A poisoned lock is reported as a `NetError`, never a panic. RF links are refused at construction.

### `ForeignCrypto` [@ANCHOR: hams_net_ffi_foreign_crypto_struct]

**Purpose.** Adapter that gives the core's `Crypto` trait the two primitives a phone supplies (Ed25519 verify and base64 decode) by calling the foreign `PlatformCrypto` object.

**Definition.** `struct ForeignCrypto` in `daemons/hams_net_ffi/src/lib.rs`.

| Field | Type | Meaning |
|---|---|---|
| `0` | `Arc<dyn PlatformCrypto>` | The platform's crypto object. |

**Notes.** Private. The other primitives (hashes, base64 encode, random bytes) are not used by the deprecation list and answer none or empty, so a caller needing them fails safe.

### `ListedKey` [@ANCHOR: hams_net_ffi_listed_key_struct]

**Purpose.** One key of the deprecation list as the platform sees it: a withdrawn router peer or a revoked member certificate.

**Definition.** `struct ListedKey` in `daemons/hams_net_ffi/src/lib.rs`.

| Field | Type | Meaning |
|---|---|---|
| `key` | `String` | WireGuard public key, or `cert:ISSUER:SERIAL` for a revoked member certificate. |
| `prefixes` | `Vec<String>` | Prefixes of that router (empty for a certificate). |

**Notes.** A `uniffi::Record`, a copy of the core `Entry`. A router peer carries its prefixes; a certificate has none.

### `ListChange` [@ANCHOR: hams_net_ffi_list_change_struct]

**Purpose.** What one signed document, or one gossip reply, changed: the keys the platform must now evict and block and the keys it may lift.

**Definition.** `struct ListChange` in `daemons/hams_net_ffi/src/lib.rs`.

| Field | Type | Meaning |
|---|---|---|
| `added` | `Vec<ListedKey>` | Newly listed. |
| `removed` | `Vec<ListedKey>` | No longer listed. |

**Notes.** A `uniffi::Record`. An empty change (both lists empty) is a normal answer for a document that changed nothing.

### `DeprecationList` [@ANCHOR: hams_net_ffi_deprecation_list_struct]

**Purpose.** The phone-app handle of the signed deprecation list and its gossip: it holds the trusted signing key and the held list, and returns what each accepted document changed.

**Definition.** `struct DeprecationList` in `daemons/hams_net_ffi/src/lib.rs`.

| Field | Type | Meaning |
|---|---|---|
| `crypto` | `ForeignCrypto` | The platform's crypto adapter, used to decode the base64 and verify each signature. |
| `list` | `Mutex<CoreList>` | The core list behind a mutex, because the platform may call from several threads. |

**Notes.** A `uniffi::Object`. Documents come from hams.com or a neighbour over UDP 8444; one that does not verify changes nothing.

### `WgReceived` [@ANCHOR: hams_net_ffi_wg_received_struct]

**Purpose.** What one received WireGuard datagram produced for the platform: datagrams to send back and, when the datagram carried one, the decrypted IPv6 packet for the VPN interface.

**Definition.** `struct WgReceived` in `daemons/hams_net_ffi/src/wg.rs`.

| Field | Type | Meaning |
|---|---|---|
| `replies` | `Vec<Vec<u8>>` | Datagrams to send back to the peer (handshake replies, keepalives, queued packets). |
| `packet` | `Option<Vec<u8>>` | The decrypted IPv6 packet for the VPN interface, if the datagram carried one. |

**Notes.** A `uniffi::Record`, copied to the platform. Either part may be empty: a keepalive has neither a packet nor a reply.

### `WgSession` [@ANCHOR: hams_net_ffi_wg_session_struct]

**Purpose.** A userspace WireGuard session with one peer (the boringtun tunnel), for platforms that cannot use a kernel WireGuard: the platform feeds it datagrams and packets and sends what it returns.

**Definition.** `struct WgSession` in `daemons/hams_net_ffi/src/wg.rs`.

| Field | Type | Meaning |
|---|---|---|
| `0` | `Mutex<Tunn>` | The tunnel state behind a mutex. |

**Notes.** A `uniffi::Object`. Keys stay in the tunnel and are never returned. Used only on internet links; the RF boundary is enforced by the core `Config`, not here.
