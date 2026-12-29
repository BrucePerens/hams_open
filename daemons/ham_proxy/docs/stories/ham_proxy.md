# Ham-side proxy prototype

A ham client connects with integrity-only TLS; the proxy relays one request to an Internet site over verified, encrypting TLS and streams the answer back.

- [@ANCHOR: ham_proxy_ham_acceptor] `ham_acceptor(cert, key)` builds a server that offers only `TLS_SHA256_SHA256` and `TLS_SHA384_SHA384`, TLS 1.3 only (security level 0, required by OpenSSL for NULL suites).
- [@ANCHOR: ham_proxy_require_integrity_only] After the handshake the negotiated suite must be one of those three, otherwise `ProxyError::EncryptedLink`.
- [@ANCHOR: ham_proxy_site_connector] The site side is a normal verified TLS client (default suites; optional extra CA file).
- [@ANCHOR: ham_proxy_serve_one] One ham connection: handshake, read one request head (at most 64 KiB, ends at a blank line), send it to the site, stream the response back until the site closes. HTML responses are buffered instead and passed through `transform_html` (below); all other responses stay byte for byte.
- [@ANCHOR: ham_proxy_serve_one_signed] Same as `serve_one` but with an optional Ed25519 key that signs HTML responses.
- [@ANCHOR: ham_proxy_http_response] Builds the rewritten response (status, optional signed header, correct `Content-Length`, `Connection: close`).
- [@ANCHOR: ham_proxy_inject] Banner insertion after `<body>`; idempotent.
- [@ANCHOR: ham_proxy_find_ci] Case-insensitive byte search used by the HTML scans.
- [@ANCHOR: ham_proxy_has_unhandled_password] Detects `type=password` inputs (any quoting or case) lacking `data-ham-login`.
- [@ANCHOR: ham_proxy_decode_refs] Numeric character references in attribute values are decoded before comparing.
- [@ANCHOR: ham_proxy_parse_attrs] The password check reads each `<input>` tag's attributes (quoted values, `>` inside quotes, character references, first `type` wins); the login marker counts only as an attribute name.
- [@ANCHOR: ham_proxy_dechunk] Decodes a chunked body so the HTML can be rewritten.
- [@ANCHOR: ham_proxy_sign_header] Builds the `X-Ham-Integrity` value (Ed25519 over version, ts, host, request target in origin form, body sha256).
- [@ANCHOR: ham_proxy_origin_target] The request target of a request head in origin form (path and query): what a record is signed for; an absolute-form target loses scheme and authority.
- [@ANCHOR: ham_proxy_verify_header] Verifies it: signature, body hash, host, age.
- [@ANCHOR: ham_proxy_unhex] Hex decoding of the signature field.
- [@ANCHOR: ham_proxy_request_identity] The request sent to the site has any `Accept-Encoding` replaced by `identity`, so HTML arrives uncompressed and can be inspected.
- [@ANCHOR: ham_proxy_transform_html] HTML on a ham link gets the "signed, not encrypted" banner exactly once, a page with an `<input type=password>` not marked `data-ham-login` is replaced by a 403 block page pointing at the signature login, and with a signing key the response carries `X-Ham-Integrity: v1; ts; host; sha256; sig` (Ed25519), checked by `indicator::verify_header` (tamper, wrong host, stale, wrong key all fail).

Tested: the request and response are readable on the ham-side wire; TLS 1.2 `NULL-SHA256` is refused; a client that offers encrypting suites is refused.

Internals:

- [@ANCHOR: ham_proxy_null_only] Shared setup for both ends of a ham link: TLS 1.3 minimum, security level 0, and the two RFC 9150 TLS 1.3 suites. An OpenSSL without those suites (older than 3.4) fails here; there is no TLS 1.2 fallback.
- [@ANCHOR: ham_proxy_ham_connector] `ham_connector(ca)` is the matching ham-side client (used by tests and the benchmark): same suites, verifies the proxy certificate against `ca`.
- [@ANCHOR: ham_proxy_read_head] Reads from the ham until the blank line that ends a request head, returning the bytes that followed it (the start of a body) separately; fails with `BadRequest` after 64 KiB or an early close.
- [@ANCHOR: ham_proxy_body_read] A request body framed by `Content-Length` or `Transfer-Encoding: chunked` (not both, not several lengths) is read up to 1 MiB, `Expect: 100-continue` is answered, and it is sent to the site with one `Content-Length`; anything else is refused with `BadRequest`.
- [@ANCHOR: ham_proxy_chunks_feed] A chunked request body is decoded incrementally as it arrives: each read decodes only the new chunks, so a client sending one byte per record costs work in proportion to the body, and a chunk-size line over 4 KiB or a body over the cap is refused at once.
- [@ANCHOR: ham_proxy_body_with_body] The head sent upstream has its client framing and `Expect` headers replaced by the proxy's own `Content-Length`.
- [@ANCHOR: ham_proxy_body_matches_mac] For a verified session the body must match the `X-Ham-Body-Sha256` the MAC covered (empty when the header is absent), else the request is refused.
- [@ANCHOR: ham_proxy_main] The `ham_proxy` binary entry point: runs the proxy and exits 1 with the error printed if setup fails.
- [@ANCHOR: ham_proxy_run] Parses `--listen --cert --key --site [--ca]`, binds, and serves each connection on its own thread.
- [@ANCHOR: ham_proxy_arg] Looks up the value following a command-line flag.
- [@ANCHOR: ham_proxy_login_http_verifier] hams.com checks the signature against the key it recorded for the member certificate, over verified TLS.
- [@ANCHOR: ham_proxy_login_http_verify] The verifier posts the serial, nonce, audience and signature to `/ham/login/verify` and accepts only a `success` answer that names a callsign.
- [@ANCHOR: ham_proxy_session_derive_key] After login the browser's ephemeral P-256 key (`epk`, covered by its login signature) and the proxy's give an ECDH secret; `derive_key` hashes it with the login nonce into a 32-byte MAC key. The key is used for MAC only, never encryption.
- [@ANCHOR: ham_proxy_session_unhex] Hex decoding for the peer public point (odd length or non-hex is refused).
- [@ANCHOR: ham_proxy_session_mac] `mac` is HMAC-SHA256 over `ham-req-v1`, method, target, host, timestamp, nonce and body hash.
- [@ANCHOR: ham_proxy_session_open] A login that sent `epk` answers with a `session` id and the proxy's `epk`; the key is stored with the callsign for 8 hours.
- [@ANCHOR: ham_proxy_session_check] A request with `X-Ham-Session` must carry `X-Ham-Ts` (within 60 s), a fresh `X-Ham-Nonce` and the right `X-Ham-Mac`; a captured session id, an edited request or a replayed one is refused (403).
- [@ANCHOR: ham_proxy_session_head] The head sent to the site has all client `X-Ham-*` headers removed and, for a verified session, `X-Ham-Callsign`.
- [@ANCHOR: ham_proxy_serve_one_login] `serve_one_login` is `serve_one_signed` plus the `/.ham/login` answers.

## DANE for .ham servers

A `.ham` server is identified by a DANE-EE TLSA record in the signed `.ham` zone, not by a CA. The resolver (the node's validating resolver) is given as `ip:port`.

- [@ANCHOR: ham_proxy_resolve_tlsa] `resolve_tlsa(resolver, host, port)`: one UDP query (random ID, AD requested, IPv4 or IPv6 socket to match the resolver), 3 s timeout.
- [@ANCHOR: ham_proxy_authenticated_tlsa] Records count only from a reply with the query's ID, QR set and the validating resolver's AD bit; otherwise there are none and the `.ham` server is refused (DANE without DNSSEC proves nothing).
- [@ANCHOR: ham_proxy_connect_ham_server] `connect_ham_server(tcp, host, port, resolver)`: integrity-only TLS client; refuses an encrypting suite, and refuses (`NotPinned`) a certificate that no TLSA record pins or a name with no records.
- [@ANCHOR: ham_proxy_client_builder] The integrity-only client builder shared by `ham_connector` and `connect_ham_server`.

## Page indicator (signed, not encrypted)

- [@ANCHOR: ham_proxy_request_identity] Before the request goes to the site its `Accept-Encoding` is replaced by `identity`, so an HTML body can be inspected and given the banner.
- [@ANCHOR: ham_proxy_transform_html] `transform_html(head, body, host, key, ts)`: turns a buffered HTML response into what the ham gets: the banner exactly once, an optional signed `X-Ham-Integrity` header, and a block page if a password field would be sent in clear; chunked bodies are decoded first and encoded bodies refused.
- [@ANCHOR: ham_proxy_find_ci] Case-insensitive byte search used to find `<body`, `<input` and attributes in HTML.
- [@ANCHOR: ham_proxy_inject] `inject(html)`: puts the banner after the opening `<body>` tag (or at the start) unless it is already there.
- [@ANCHOR: ham_proxy_has_unhandled_password] True if some password input is not marked as handled by the signature login.
- [@ANCHOR: ham_proxy_unhex] Decodes a hex string (the header's hash and signature fields); `None` if malformed.
- [@ANCHOR: ham_proxy_sign_header] `sign_header(...)`: builds the `X-Ham-Integrity` value for a body, host, request target and time, signed with Ed25519; `verify_header` takes the same target, so a record for `/b` is refused for `/a`.
- [@ANCHOR: ham_proxy_verify_header] `verify_header(...)`: checks a header value against the received body, host, proxy key and clock.
- [@ANCHOR: ham_proxy_verify_error] `VerifyError`: `Malformed` not a v1 header; `BodyChanged` the page was modified; `WrongHost` issued for another host; `Stale` timestamp outside the window; `BadSignature` the signature fails under the proxy key.
- [@ANCHOR: ham_proxy_dechunk] `dechunk(body)`: decodes a chunked body; `None` if malformed.
- [@ANCHOR: ham_proxy_http_response] Builds a complete HTTP/1.1 response (status, extra headers, body) for block pages and rewritten HTML.
- [@ANCHOR: ham_proxy_serve_one_signed] `serve_one_signed(...)`: one ham connection with the indicator and optional signed header; non-HTML is streamed unchanged.
- [@ANCHOR: ham_proxy_error] `ProxyError`: `Tls(text)` OpenSSL refused something; `Io(error)` socket error; `EncryptedLink(suite)` the negotiated suite encrypts; `NotPinned(host)` no TLSA record pins the `.ham` server's certificate; `BadRequest` request head too long or cut off; `NotWhitelisted(host)` the site is not on the whitelist.

## Site whitelist and station-ID log

- [@ANCHOR: ham_proxy_policy_new] `Policy::new(whitelist, callsign, sink)`: whitelist plus the log sink for one proxy; refuses an empty callsign.
- [@ANCHOR: ham_proxy_policy_record] `Policy::record(...)`: appends the station-ID line for one permitted flow.
- [@ANCHOR: ham_proxy_serve_one_policed] `serve_one_policed(...)`: like `serve_one_login` plus an optional `Policy`: a site not on the whitelist is refused before any upstream connection (`NotWhitelisted`), and each permitted flow is logged with callsign, host and suite.

Site gateway (`--gateway`, tests `tests/integration/gateway.rs`):

- [@ANCHOR: ham_proxy_serve_ham] The shared body of `serve_one_policed` and `serve_one_loopback`: policy check, request read, login, upstream relay and close, given the ham-side stream and the link name to log.
- [@ANCHOR: ham_proxy_serve_one_loopback] `serve_one_loopback(...)`: as `serve_one_policed` over plain HTTP, only for a loopback peer (else `NotLoopback`); it is how the browser helper on the same machine reaches the proxy, because Python's `ssl` cannot select the RFC 9150 suites. The log names the link `LOOPBACK`. The binary starts it with `--loopback-listen 127.0.0.1:PORT` (a non-loopback address is refused).
- [@ANCHOR: ham_proxy_policy_permits] and [@ANCHOR: ham_proxy_policy_replace] are the policy's host-and-path check and the swap-in of a freshly verified list; [@ANCHOR: ham_proxy_request_target] reads host, port and path from the request head in gateway mode, where `serve_one_policed` takes the site from the request and refuses (before any upstream connection) a site or path that is not permitted.
- [@ANCHOR: ham_proxy_unambiguous_head] Gateway mode accepts only `METHOD /path HTTP/1.x` with CRLF line ends, token header names and exactly one `Host`; absolute-form and `CONNECT` targets, duplicate or folded `Host` headers get `BadRequest`.
- [@ANCHOR: ham_proxy_load_key] and [@ANCHOR: ham_proxy_load_list] are the binary's key file and per-connection list loading (a bad list gives the empty whitelist).

Upstream lookup for the AREDN gateway (`--ham-resolver`, `--allow-private-upstream`, tests `tests/integration/resolve.rs`):

- [@ANCHOR: ham_proxy_connect_upstream] opens the connection to the site: a `.ham` host through the Hamlink resolver ([@ANCHOR: ham_proxy_set_ham_resolver]; [@ANCHOR: ham_proxy_aaaa_query] builds the query, [@ANCHOR: ham_proxy_resolve_lookup] sends it, [@ANCHOR: ham_proxy_parse_aaaa] and [@ANCHOR: ham_proxy_resolve_skip_name] read the answer), anything else through the system resolver. Only addresses [@ANCHOR: ham_proxy_address_allowed] accepts are tried (no loopback, private, link-local, unique-local, multicast or IPv4-mapped address), so no name leads the gateway to its operator's home LAN; [@ANCHOR: ham_proxy_allow_private_upstream] lifts that for a lab.

## Binding to hams_net_core

The login challenges, the signed-whitelist check and the DANE matching and parsing now live in `hams_net_core` (`login`, `signed_list`, `dane`; their stories and anchors are in that crate's story). ham_proxy keeps everything that needs a socket or a TLS library and calls the core with OpenSSL as the primitives:

- [@ANCHOR: ham_proxy_openssl_ed25519_verify] and [@ANCHOR: ham_proxy_openssl_random16]: `crypto::OpensslCrypto` implements `hams_net_core::crypto::Crypto`: SHA-256 and SHA-512 for TLSA matching types 1 and 2, the raw-key Ed25519 check for the signed list, standard base64 for the list fields and the login signature, and `rand_bytes` for nonces.
- [@ANCHOR: ham_proxy_login_issue] `login::Challenges` wraps the core's nonce table and adds the `sessions` table; `login::respond(target, site, ch, verifier, now)` calls the core's `respond` with those sessions (as its `SessionOpener`) and OpenSSL. `Verifier`, `audience`, `PATH` and `TTL_SECS` are re-exported unchanged.
- `signed_list::verify_list(text, key, now)`, `parse_utc`, `unhex` and `ListError`, and `dane::tlsa_matches(cert_der, records)`, `tlsa_query`, `parse_tlsa` and `Tlsa` keep their old signatures, so callers and ham_proxy's tests are unchanged.
- Still here: `HttpVerifier` (asks hams.com over verified TLS), `dane::resolve_tlsa` (one UDP query, 3 s timeout), `dane::connect_ham_server` (integrity-only handshake, refuses an encrypting suite or an unpinned certificate) and `session` (the key agreement and request MACs).

## LAN-facing listener (`ham_proxy --lan`, `src/lan.rs`)

For the browsers on the member's own LAN (never RF). Needs the node's proxy CA (`hams-node-proxyca`), a whitelist, `--callsign`/`--log`, `--resolver` and `--upstream-gateway HOST:PORT --upstream-ca PEM`.

- [@ANCHOR: ham_proxy_lan_parse_target] The target is read from `CONNECT host:port`, `GET http://host[:port]/path` or origin form plus `Host`; only DNS names are accepted, and plain http (port 80 or none) is upgraded to port 443.
- [@ANCHOR: ham_proxy_lan_leaf] A leaf certificate for the requested host (EC P-256, valid a day) is minted from the node CA; the CA's name constraints make a certificate for any other name fail in the browser.
- [@ANCHOR: ham_proxy_asn1_unix] Certificate times are made from unix seconds as text, never through the C `time_t`, so dates past 2038 work on 32-bit targets (OpenWrt mipsel, ARM); a time before 1970 or past the year 9999 is refused.
- [@ANCHOR: ham_proxy_lan_ham_port] A `.ham` server is dialled on port 8443 (`HAM_PORT`, the `ham://` port the RF boundary forwards) when the browser asked for 443; other ports are kept. The TLSA lookup uses the same port.
- [@ANCHOR: ham_proxy_lan_upstream_head] The upstream request is origin form with the real `Host`, proxy, connection and client `X-Ham-*` headers dropped and `Connection: close`.
- [@ANCHOR: ham_proxy_lan_serve] A name off the whitelist gets 403 before any upstream connection; a permitted flow is written to the station-ID log with the upstream suite; CONNECT is answered 200 and the browser's TLS terminated with the leaf; the request leaves only as integrity-only TLS (a `.ham` server directly, verified by DANE; a whitelisted Internet site through the site gateway), and an upstream that would encrypt is refused.
- [@ANCHOR: ham_proxy_relay_response] The response goes back through the same HTML indicator handling as the ham-side proxy (shared by both paths).
- [@ANCHOR: ham_proxy_lan_ca] `Ca { cert, key }`: the node's proxy CA certificate and its private key, loaded from PEM files (`Ca::load`); the key is used only to sign leaf certificates and never leaves the process.
- [@ANCHOR: ham_proxy_lan_upstream] `Upstream::Gateway { addr, name, connector }`: the site gateway for whitelisted Internet sites: `addr` is `host:port`, `name` the name in its certificate, `connector` an integrity-only client that trusts the gateway's CA.
- [@ANCHOR: ham_proxy_lan_target] `Target { connect, host, port, path }`: `connect` is true for `CONNECT` (TLS follows), `host` the lower-case DNS name, `port` the upstream port, `path` the origin-form path for plain HTTP (empty for `CONNECT`).
- [@ANCHOR: ham_proxy_lan_refuse] A refused browser request gets a short plain-text page (400 for an unreadable target, 403 for a name off the whitelist) and nothing reaches upstream.
- [@ANCHOR: ham_proxy_policy_permits_host] The LAN listener checks only the host before it opens a tunnel or relays a request (a name with path limits has no permitted `/`), then each request's path; a path outside the limits gets 403.
- [@ANCHOR: ham_proxy_lan_connect_upstream] The upstream leg is opened through `resolve::connect_upstream` (never a private address), then integrity-only TLS; the negotiated suite must be integrity-only.
- [@ANCHOR: ham_proxy_load_signed] The binary reads `--signed-whitelist` with `--whitelist-key` (one without the other is an error).
- [@ANCHOR: ham_proxy_load_policy] The binary builds the whitelist policy from `--whitelist` or the signed list; it needs `--callsign` and `--log`.
- [@ANCHOR: ham_proxy_run_lan] `--lan` runs the browser-facing listener of `lan.rs` as the binary (thread per connection); it refuses to start without a whitelist.
- [@ANCHOR: ham_proxy_set_idle_timeout] and [@ANCHOR: ham_proxy_limit_idle] A connection (browser, ham or upstream) that moves no byte for the idle time (60 s by default) is dropped, so a stalled peer cannot hold a thread forever.
- [@ANCHOR: ham_proxy_try_slot] The listeners serve at most `MAX_CONNECTIONS` (256) connections at once and drop the rest.

## Member login with hams.com unreachable

With `--verify HOST:PORT` the proxy checks `/.ham/login` with hams.com first; with `--member-certs DIR --member-ca PEM [--deprecation FILE]` it falls back to a local check when hams.com cannot be reached, so an internet outage never locks a member out of a ham-hosted site. Code in `src/member_local.rs` and `src/login.rs`, tests in `tests/integration/member_local.rs`.

- [@ANCHOR: ham_proxy_login_http_ask] `HttpVerifier::ask` asks hams.com and tells an answer (`Member` with callsign and public certificate, or `Refused`) from no answer (`Unreachable`).
- [@ANCHOR: ham_proxy_login_http_try_ask] The fallible body of `ask`: connect, send the JSON-RPC request, parse the reply; any failure is `None`, treated as unreachable.
- [@ANCHOR: ham_proxy_fallback_verify] `FallbackVerifier`: hams.com first and authoritative (a success caches the member's certificate, a refusal deletes it); the local check only when hams.com is unreachable; with no local check configured a refusal as before.
- [@ANCHOR: ham_proxy_local_verify] `LocalVerifier`: the audience must start with `ham-login:`; the cached certificate must chain to the member CA, not be on the deprecation list and be in date; the P-256 signature over `hams-member-cert-possession-v1\n<audience>\n<nonce>` must verify under its key; answers the callsign from Subject attribute 1.3.6.1.4.1.66926.1.1.
- [@ANCHOR: ham_proxy_local_chain_ok] The cached certificate must chain to the pinned member CA; dates are not part of this check.
- [@ANCHOR: ham_proxy_local_deprecated] A certificate listed in the signed deprecation list (`cert:ISSUER_SHA256:SERIAL`) is refused: revocation stays strict offline; serials compare without leading zeros or case.
- [@ANCHOR: ham_proxy_local_dates_ok] Dates are accepted 30 days either side of notBefore/notAfter, so a wrong clock or an outage past expiry locks nobody out.
- [@ANCHOR: ham_proxy_local_remember] A certificate hams.com vouched for is cached as `SERIAL.pem` only when its serial matches and it chains to the pinned CA (temp file, then rename).
- [@ANCHOR: ham_proxy_local_forget] A certificate hams.com refuses is deleted from the cache so it cannot log in later while offline.
- [@ANCHOR: ham_proxy_login_answer_from_reply] `answer_from_reply` turns hams.com's HTTP reply into an answer: only no reply or a 502/503/504 is `Unreachable` (the offline check may run); every other reply that is not a clean success, including errors and garbage, is `Refused`, so a client cannot reach the offline check by making hams.com answer badly.
- [@ANCHOR: ham_proxy_local_crl_revoked] With `--crl PEM` (the identity CRL the node's mTLS gate keeps), a cached certificate listed on the CRL is refused offline; checked with `openssl verify -crl_check_all`, and whatever the CRL's nextUpdate (a node that cannot get a current list keeps using the old one; its age is logged); a missing CRL file revokes nothing.
- [@ANCHOR: ham_proxy_local_crl_age_days] `crl_age_days` is the whole days since a CRL's thisUpdate, `None` when the file cannot be read.

### `OpensslCrypto` [@ANCHOR: ham_proxy_openssl_crypto_struct]

**Purpose.** The proxy's implementation of the core `Crypto` trait on the system OpenSSL: SHA-256 and SHA-512, Ed25519 verification, base64 and the random bytes the DANE, signed-list and login code call. Nothing here encrypts.

**Definition.** `struct OpensslCrypto` in `daemons/ham_proxy/src/crypto.rs`.

It has no fields.

**Notes.** A unit struct with no fields and no state, so it is free to copy around and shared by every thread. A failure of OpenSSL is returned as none or a refusal, never a panic.

### `Slot` [@ANCHOR: ham_proxy_slot_struct]

**Purpose.** One of the `MAX_CONNECTIONS` connection slots of the proxy: holding it means a connection is being served, and dropping it gives the slot back.

**Definition.** `struct Slot` in `daemons/ham_proxy/src/lib.rs`.

| Field | Type | Meaning |
|---|---|---|
| `0` | `(` | A private unit, so a slot can be made only by `try_slot`. |

**Notes.** Dropping the value decrements the global count of open connections, even on a panic, so a crashed connection thread cannot leak its slot. It is not `Clone`.

### `Challenges` [@ANCHOR: ham_proxy_login_challenges_struct]

**Purpose.** The proxy's table of logins in progress: the core's outstanding nonces (each valid 120 s) and the sessions that logins which sent an ephemeral key have opened.

**Definition.** `struct Challenges` in `daemons/ham_proxy/src/login.rs`.

| Field | Type | Meaning |
|---|---|---|
| `core` | `hams_net_core::login::Challenges` | The core challenge table: nonce to issue time, bounded to 1024. |
| `sessions` | `Sessions` | The sessions opened by a login that sent an `epk`, used to check each later request's signature. |

**Notes.** `Default` gives an empty table. Methods take `&self` and lock inside, so one table is shared by all connection threads.

### `HttpAnswer` [@ANCHOR: ham_proxy_login_http_answer_enum]

**Purpose.** What hams.com answered when asked to vouch for a login, keeping "no answer" apart from "answered no" so the offline fallback is used only when hams.com could not be reached.

**Definition.** `enum HttpAnswer` in `daemons/ham_proxy/src/login.rs`.

| Variant | Type | Meaning |
|---|---|---|
| `Unreachable` | `` | hams.com could not be reached or did not answer sensibly. |
| `Refused` | `` | hams.com answered and refused. |
| `Member` | `{` | hams.com vouched for the member; `certificate_pem` is the member's public certificate when it sent one. |

**Notes.** `Unreachable` lets `FallbackVerifier` try the offline check; `Refused` never does. A `Member` answer carries the certificate so the proxy can cache it for the next outage.

### `LocalVerifier` [@ANCHOR: ham_proxy_local_verifier_struct]

**Purpose.** The offline check of a login: verifies the signature against a member certificate cached on this node, with the CA chain, the validity dates (30 days of grace), the deprecation list and the CRL.

**Definition.** `struct LocalVerifier` in `daemons/ham_proxy/src/member_local.rs`.

| Field | Type | Meaning |
|---|---|---|
| `dir` | `PathBuf` | Directory of `SERIAL.pem` member certificates (lower-case hex serial). |
| `ca_pem` | `PathBuf` | The pinned member CA certificates (PEM, one or more). |
| `deprecation` | `Option<PathBuf>` | The signed deprecation list (`cert:ISSUER_SHA256:SERIAL` lines), if the node has one. |
| `crl` | `Option<PathBuf>` | The identity CA's CRL (PEM) as the node's mTLS gate keeps it; enforced whatever its nextUpdate. |

**Notes.** Plain configuration with paths only; nothing is cached in memory, so each check re-reads the files. A serial that is not hex of 40 digits or less is refused before any file is opened.

### `FallbackVerifier` [@ANCHOR: ham_proxy_fallback_verifier_struct]

**Purpose.** The proxy's login verifier: asks hams.com first and falls back to the offline check only when hams.com cannot be reached.

**Definition.** `struct FallbackVerifier` in `daemons/ham_proxy/src/member_local.rs`.

| Field | Type | Meaning |
|---|---|---|
| `http` | `HttpVerifier` | The authoritative check. |
| `local` | `Option<LocalVerifier>` | The offline check and certificate cache; `None` keeps the old behaviour (a refusal when hams.com is down). |

**Notes.** Implements the core `Verifier`. A refusal from hams.com is final and is never overridden by the offline check; a vouched certificate is remembered by `local` for later outages.

### `Policy` [@ANCHOR: ham_proxy_policy_struct]

**Purpose.** The ham-side policy of one proxy: the whitelist of allowed sites and the log that records the station-identification line for each request.

**Definition.** `struct Policy` in `daemons/ham_proxy/src/policy.rs`.

| Field | Type | Meaning |
|---|---|---|
| `whitelist` | `RwLock<Whitelist>` | The allowed sites, replaceable while running behind a read-write lock. |
| `callsign` | `String` | The station callsign written into every log line (never empty). |
| `log` | `Mutex<Box<dyn Write + Send>>` | The sink the log lines are written to, one writer at a time. |

**Notes.** Made only by `Policy::new`, which refuses an empty callsign. Shared by the connection threads.

### `Refusal` [@ANCHOR: ham_proxy_session_refusal_enum]

**Purpose.** Why a request's session proof was refused: the reason the proxy gives in its refusal.

**Definition.** `enum Refusal` in `daemons/ham_proxy/src/session.rs`.

| Variant | Type | Meaning |
|---|---|---|
| `Malformed` | `` | A session header is missing or malformed. |
| `UnknownSession` | `` | No such session, or it expired. |
| `Stale` | `` | Timestamp too far from now. |
| `BadMac` | `` | The MAC does not match. |
| `Replay` | `` | This nonce was already used in this session. |

**Notes.** `Debug`, `PartialEq`, `Eq`. Each variant is one failed check, tried in this order: header, session, clock, MAC, replay.

### `Session` [@ANCHOR: ham_proxy_session_struct]

**Purpose.** One logged-in session: the key shared with the member's app, whose callsign it is, when it ends and the nonces already used.

**Definition.** `struct Session` in `daemons/ham_proxy/src/session.rs`.

| Field | Type | Meaning |
|---|---|---|
| `key` | `Vec<u8>` | The session key derived at login, used to compute and check each request's MAC. |
| `callsign` | `String` | The member the session belongs to. |
| `expires` | `u64` | Unix time at which the session ends (8 hours after login). |
| `seen` | `HashMap<String, u64>` | Nonces already used in this session with the time of use, so a replayed request is refused; old ones are dropped. |

**Notes.** Private; lives inside `Sessions` and is never copied out. The key is never logged.

### `Sessions` [@ANCHOR: ham_proxy_sessions_struct]

**Purpose.** The table of logged-in sessions of the proxy, by session id.

**Definition.** `struct Sessions` in `daemons/ham_proxy/src/session.rs`.

| Field | Type | Meaning |
|---|---|---|
| `0` | `Mutex<HashMap<String, Session>>` | The sessions by id behind one mutex; at most 4096 are held and expired ones are dropped first. |

**Notes.** `Default` is empty. Shared by all connection threads, the lock held only for a lookup or an insert.

## Callsign certificates on the RF leg (HAM-0008 section 9)

Both peers of an integrity-only link on the ham-only network present a certificate that carries a callsign. The check runs inside the handshake (a verify callback), so a refused peer never reads or writes a request byte.

- [@ANCHOR: ham_proxy_cert_extension_value] `extension_value(cert, oid)` returns the bytes inside the OCTET STRING of one certificate extension, read from the DER, or nothing.
- [@ANCHOR: ham_proxy_cert_client_usage] `client_leg_usage_ok(cert)` is true when the certificate has no extended key usage, or lists serverAuth (station certificate) or clientAuth (member identity); any other usage fails the client leg.
- [@ANCHOR: ham_proxy_cert_policies] `policies(cert)` lists the policy OIDs of the certificatePolicies extension (read from the DER; empty when there is none).
- [@ANCHOR: ham_proxy_require_callsign_cert] `require_callsign_cert(cert)` returns the callsign (Subject `1.3.6.1.4.1.66926.1.1`, capital letters and digits) of a certificate with the station (`.2.1`) or licensed-member (`.2.2`) policy; the listener policy (`.2.3`), no callsign, a malformed or a doubled callsign, or neither policy is refused.
- [@ANCHOR: ham_proxy_station] `Station::load(cert, key)` is the node's own certificate and key, presented as the client certificate; it must itself pass the rule.
- [@ANCHOR: ham_proxy_ham_acceptor_mutual] `ham_acceptor_mutual(cert, key, client_ca)` is the binary's ham-side acceptor (`--client-ca PEM`): a client certificate chaining to `client_ca` is required and must pass the rule.
- [@ANCHOR: ham_proxy_station_connector] `station_connector(ca, station)` is the connector toward a gateway: its certificate must chain to `ca` and pass the rule, and the node presents `station` (`--node-cert`, `--node-key`).
- [@ANCHOR: ham_proxy_connect_ham_server_station] `connect_ham_server_station` is `connect_ham_server` with the same rule on the DANE-pinned server's certificate and the node's certificate presented.
- [@ANCHOR: ham_proxy_lan_upstream_gateway_station] `Upstream::gateway_station(addr, ca, station)` builds the node's upstream with both; the `--lan` binary always uses it. `Upstream::gateway`, `ham_acceptor` and `ham_connector` (no callsign rule) remain for tests and the benchmark and are not used by the binary.
- [@ANCHOR: ham_proxy_cert_tlv] Internal: one DER element (tag, content, rest), used to walk a certificate for its policies.
- [@ANCHOR: ham_proxy_cert_oid_text] Internal: dotted text of a DER object identifier.
- [@ANCHOR: ham_proxy_cert_enforce] Internal: installs the callsign rule as the TLS verify callback, so the handshake itself fails; with `chain` the usual chain result must also be good, for DANE it is ignored.
- [@ANCHOR: ham_proxy_station_load] `Station::load` reads the node's certificate and key and refuses a certificate that fails the rule; the certificate file may hold the issuing CAs after the leaf, and they are presented with it.
- [@ANCHOR: ham_proxy_station_present] Internal: sets the station certificate as the client certificate of a connector.
- [@ANCHOR: ham_proxy_dane_builder] Internal: the DANE client builder with the callsign rule and the station certificate.
- [@ANCHOR: ham_proxy_dane_pinned] Internal: the TLSA pin check shared by `connect_ham_server` and `connect_ham_server_station`.

- [@ANCHOR: ham_proxy_station_enrol_main] `deploy/ham_station_enrol.py --login L --out-dir D` signs in to hams.com as the station owner, posts a certificate request and writes `station.key` (0600), `station.pem` and `ca.pem`; it refuses to overwrite existing files and removes the new key when no certificate is issued (the owner has no verified callsign, or the server refuses).
- [@ANCHOR: ham_proxy_station_enrol_key_and_csr] Internal: makes the P-256 key with `openssl` (file created 0600 first) and returns its certificate request; the CA ignores the request's subject.
- [@ANCHOR: ham_proxy_station_enrol_rpc] Internal: one JSON-RPC call with the session cookie; a server error stops the script with the server's message.

## RF link session between stations

`src/rf_session.rs`, tests in `tests/integration/rf_session.rs`; design in hams_com `docs/design/RF_LINK_CALLSIGN_SESSION.md`. Two Hamlink stations on a radio link run the callsign-certificate handshake of `callsign_cert.rs`, then send length-prefixed JSON frames (at most 64 KiB, idle 60 s, at most 8 sessions at once).
- [@ANCHOR: ham_proxy_rf_session] An open session knows its neighbour's callsign from the certificate; the first frames are hellos that must repeat that callsign, and a mismatch ends the session before anything is acted on.
- [@ANCHOR: ham_proxy_rf_accept] and [@ANCHOR: ham_proxy_rf_connect] The two sides of the handshake; a listener or callsign-less certificate, an encrypting suite or a ninth session fails before any frame.
- [@ANCHOR: ham_proxy_rf_send] and [@ANCHOR: ham_proxy_rf_recv] Messages are JSON objects; a frame that is not an object, is oversize or carries a secret-named key (`password`, `passphrase`, `secret`, `secret_key`, `private_key`) is refused on send and ends the session on receipt. Identification frames are recorded and not returned.
- [@ANCHOR: ham_proxy_rf_identify] and [@ANCHOR: ham_proxy_rf_close] An identification frame goes out every ten minutes and at close; each is recorded as `UTC CALLSIGN id` (47 CFR 97.119).
- [@ANCHOR: ham_proxy_rf_utc] Internal: the UTC text of the records.
- [@ANCHOR: ham_proxy_rf_slot] Internal: one of the eight session places, given back when the session or a failed handshake is dropped; it has no fields.
- [@ANCHOR: ham_proxy_rf_carries_secret] Internal: whether a JSON value has an object key from the fixed secret list at any depth.
- [@ANCHOR: ham_proxy_rf_take_slot] Internal: takes one of the eight session places or fails when all are taken.
- [@ANCHOR: ham_proxy_rf_start] Internal: after the handshake, checks the suite, takes the callsign from the certificate, swaps hellos and writes the first record.
- [@ANCHOR: ham_proxy_rf_presented_chain_pem] Internal: the peer's leaf then the certificates it sent after it, as PEM (a server-side OpenSSL chain omits the leaf, a client-side one holds it).
- [@ANCHOR: ham_proxy_rf_peer_chain_pem] `RfSession::peer_chain_pem`: the certificates the neighbour presented, leaf first, for the caller to check against its own roots and lists (the relay does, `admit_station`).
- [@ANCHOR: ham_proxy_rf_write_frame] and [@ANCHOR: ham_proxy_rf_read_frame] Internal: one length-prefixed JSON frame out or in; the reader refuses oversize frames, non-JSON, non-objects and secret-bearing objects.
- [@ANCHOR: ham_proxy_rf_identify_now] Internal: sends an identification frame and records it.
