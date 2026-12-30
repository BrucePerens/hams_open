# ham_proxy

Prototype of the ham-side proxy for the Hamlink (design: `hams_com/docs/proposals/IPV6_MEMBER_NETWORK.md`). Towards the ham it speaks
integrity-only TLS (RFC 9150 `TLS_SHA256_SHA256`/`TLS_SHA384_SHA384`, TLS 1.3 only): authenticated and integrity-protected, not encrypted,
as Part 97 requires on the air. Towards the Internet site it speaks ordinary verified TLS. It was built to measure against Squid; the result and the
choice of base are in `hams_com/docs/runbooks/HAM_PROXY_IMPLEMENTATION_BASE.md`.

Limits: half-duplex request/response relay (one request head, no body; the response streams back until the site closes), a new site handshake per
request, thread per connection. Not a finished proxy.

Run: `ham_proxy --listen 127.0.0.1:8443 --cert cert.pem --key key.pem --client-ca client-ca.pem --site example.org:443 [--ca site-ca.pem] [--sign-key ed25519.pem]` (`--sign-key` adds the signed `X-Ham-Integrity` header to HTML).
Test: `cargo test` (needs the `openssl` command line tool for test certificates). Benchmark client: `cargo run --release --example bench`.
OpenWrt/static builds: `--features vendored` builds OpenSSL from source.

## Login without a password (`/.ham/login`)

Pages asking for a password are blocked on the ham link, because it is not encrypted. Instead a member proves possession of the private key of a
hams.com member certificate (ECDSA P-256, the same proof `ham_member_certs` already uses) by signing a challenge: `GET /.ham/login` returns a fresh
128-bit nonce and the audience `ham-login:<site>`; `GET /.ham/login?serial=HEX&nonce=HEX&sig=HEX` (raw r||s signature over
`hams-member-cert-possession-v1\n<audience>\n<nonce>`) is answered 200 with the callsign or 403. The proxy mints and spends the nonces (single use, 120 s);
hams.com checks the signature against the key it recorded (`POST /ham/login/verify`, over verified TLS). Nothing secret or reusable crosses the air, no
custom crypto is involved, and no key is derived or used for encryption. Enable with `--verify HAMS_COM_HOST:443`. Code: `src/login.rs`; tests:
`tests/integration/login.rs` (replay, eavesdropper, wrong key, expired challenge, wrong site).
### Session integrity

The ham link is not encrypted, so a captured session cookie could be replayed. A login that also sends `epk=HEX` (the browser's ephemeral P-256 public
point; the signed audience then becomes `ham-login:<site>:epk=HEX`) gets `{"callsign","session","epk"}` back; both sides derive a MAC key from the ECDH
secret (`src/session.rs`; MAC only, never encryption). Each later request carries `X-Ham-Session`, `X-Ham-Ts`, `X-Ham-Nonce`, optional
`X-Ham-Body-Sha256` and `X-Ham-Mac` = HMAC-SHA256 over `ham-req-v1`, method, target, host, ts, nonce, body hash (RFC 9421 in spirit, fixed headers). The
proxy refuses (403) a bad, stale or replayed proof, and forwards `X-Ham-Callsign` to the site (client `X-Ham-*` headers are always stripped). The proxy
relays request heads only, so the body hash is the client's declared value; body integrity on the air is the link's own MAC. Tests: `tests/integration/session.rs`.

## Types


## Whitelist and station-ID log

`--whitelist FILE --callsign CALL --log FILE` turns on the site-gateway policy (same whitelist file idea as
`ham_tls/ham_policy.py`: one entry per line, `example.org` exact, `*.example.org` subdomains, `#` comments; every
`.ham` name is always allowed). A site not listed is refused before any upstream connection. Each permitted flow
appends `UTC-time CALLSIGN -> host suite` to the log (Part 97 station identification).

## Central site gateway (`--gateway`, signed whitelist)

`ham_proxy --gateway --listen ADDR --cert PEM --key PEM --signed-whitelist FILE --whitelist-key HEXFILE --callsign CALL --log FILE` serves any site on the
hams.com signed whitelist (the file at `https://www.hams.com/ipv6/whitelist.json`, the same one the browser extension verifies): the site is the request's `Host`
(port 443, or the port in the header), the whitelist's host and path rules are checked before any upstream connection, and the site's own certificate is verified
by normal TLS. The list file is re-read and verified (Ed25519 under the 64-hex-character raw public key in HEXFILE, not expired) for every connection; a missing,
modified, unsigned or expired list permits only `.ham` names. `--gateway` refuses to start without a whitelist. Place it at a member or club with a routable /48,
never at hams.com. Deployment files: `deploy/` (systemd service, whitelist refresh timer, env example); runbook `hams_com/docs/runbooks/SITE_GATEWAY_DEPLOYMENT.md`.

## `.ham` lookups and never a private address (`--ham-resolver`, `--allow-private-upstream`)

`--ham-resolver IP:PORT` looks `.ham` names up (AAAA, UDP) at the Hamlink resolver instead of the system resolver (`src/resolve.rs`). It exists for the
AREDN gateway, where the node's dnsmasq drops AAAA answers and answers `.ham` A queries with the gateway itself. Every upstream connection, `.ham` or not,
only goes to an address that is not loopback, unspecified, private (RFC 1918, 100.64/10), link-local, unique-local, multicast or IPv4-mapped, so no name
(including a rebinding answer) leads the gateway to its operator's home LAN. `--allow-private-upstream` lifts that for a lab with a local site; it is for tests only.
Tests: `tests/integration/resolve.rs` (an IPv4 client loads a `.ham` page integrity-only, a non-whitelisted site is refused, a private answer is never connected).

## LAN listener for browsers (`--lan`)

`ham_proxy --lan --listen LANADDR:8443 --proxy-ca ca.pem --proxy-ca-key ca.key --whitelist FILE (or --signed-whitelist/--whitelist-key) --callsign CALL --log FILE --resolver IP:PORT (TLSA) [--ham-resolver IP:PORT] --upstream-gateway HOST:PORT --upstream-ca PEM [--sign-key PEM]`
is the proxy the node's PAC file (`hams-node-proxyca`) points browsers at. `CONNECT` is terminated with a leaf certificate minted from the node CA
(name-constrained to `.ham` and the whitelist); plain `http://` is accepted and upgraded. Upstream the request is integrity-only TLS only: a `.ham` server
directly (DANE), a whitelisted site through the site gateway. The browser leg is ordinary TLS on the member's own LAN and must never be carried over RF.
Code: `src/lan.rs`; tests: `tests/integration/lan.rs`.

## Callsign certificates (`--client-ca`, `--node-cert`, `--node-key`)

**Getting a station certificate.** `deploy/ham_station_enrol.py --login YOUR_LOGIN --out-dir DIR` makes a key, signs in to hams.com as a Verified Ham and writes `station.key`, `station.pem` (the chain: gateway `--cert`, hams-node `node_cert`) and `ca.pem` (gateway `--client-ca`, node `gateway_ca` / `--upstream-ca`). The callsign in the certificate is the member's own verified one; an owner without one gets none. Test: `tests/test_station_enrol.py`.

Every ham-side party carries a callsign (HAM-0008 section 9). The listening modes require a client certificate chaining to `--client-ca`; `--lan` presents `--node-cert`/`--node-key` to the gateway and to `.ham` servers and requires theirs. The certificate needs the station (`1.3.6.1.4.1.66926.2.1`) or licensed-member (`.2.2`) policy and a callsign in the Subject (`1.3.6.1.4.1.66926.1.1`); a listener certificate (`.2.3`), a callsign-less one or none is refused in the handshake, before any request. The server leg (connector) checks the usual serverAuth purpose; the client leg (acceptor) checks the chain with purpose any because the relay operating CA that issues station certificates is serverAuth-only, and requires the leaf usage to be none, serverAuth (station) or clientAuth (member identity). Code: `src/callsign_cert.rs`; tests: `tests/integration/callsign_cert.rs`.

## Data structures

### `Chunks` [@ANCHOR: ham_proxy_struct_chunks]

`src/body.rs`. A chunked HTTP body decoded as it arrives, so the work grows with the size of the body and not with size times reads. `pos` is how much of the receive buffer has already been decoded, and `out` is the decoded body so far, which may not exceed the body limit; past it the request is refused.

### `Slow` [@ANCHOR: ham_proxy_struct_slow_stream]

`src/fuzz_props.rs`. A test stream for the property tests: it hands out `data` in reads of at most `step` bytes and then end of file, so parsers see every possible split, and it records what is written to it. `at` is the read position and `out` collects the written bytes.
