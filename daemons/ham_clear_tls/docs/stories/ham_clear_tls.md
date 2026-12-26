# ham_clear_tls function notes

The user guide is the crate's `README.md`. All calls are synchronous and block on the caller's transport; none panics; none keys a
transmitter.

## Stations and links

### Identity
[@ANCHOR: ham_clear_tls_identity]
`Identity { chain, key }`: this station's certificate chain (own certificate first, then authorities) and private key, both owned,
never serialized again. `from_pem(pem: &[u8]) -> Result<Identity, Error>` reads every `CERTIFICATE` block in order and the first
private key block; `from_pem_file(path)` reads the file first. `Error::Config` for an unreadable file, no certificate or no usable
key. A key that does not match the certificate is found later, by `connect` or `accept`.

### connect
[@ANCHOR: ham_clear_tls_connect]
`Endpoint::connect(io: S, station: Option<&str>) -> Result<Stream<S>, Error>`, `S: Read + Write`. Runs the TLS 1.3 handshake as
client, presenting our chain, with no SNI, resumption or early data. `station` is the callsign wanted (any letter case); `None`
accepts any acceptable station. Errors: `Io` (transport, timeout, peer hung up), `Tls` (refused certificate, no common suite, bad
key pair), `WrongStation` (checked after the handshake; the link is dropped). Returns before the peer has judged our certificate.

### accept
[@ANCHOR: ham_clear_tls_accept]
`Endpoint::accept(io: S) -> Result<Stream<S>, Error>`: the server side. A client certificate is mandatory and checked inside the
handshake, so no application data is exchanged with a refused caller. No session tickets are sent. Errors as for `connect`
(never `WrongStation`). One blocking call per connection; an `Endpoint` may be shared between threads.

### close
[@ANCHOR: ham_clear_tls_close]
`Stream::close(&mut self) -> io::Result<()>`: queues `close_notify` and writes it. Without it the peer's next read fails with
`UnexpectedEof` rather than returning end of stream. Calling it twice is harmless. Dropping a `Stream` sends nothing.
`Stream::peer_callsign()` is the verified callsign in capitals; `suite()` is 0xC0B4 or 0xC0B5 (0 cannot occur after a handshake);
`get_ref()` is the transport.

## Certificates

### Trust
[@ANCHOR: ham_clear_tls_trust]
`Trust { root, crls }`: one root certificate and the revocation lists held; cheap to clone. `hams()` uses the compiled-in hams.com
Root A (`certs/root_a.pem`, a copy of the public certificate); `with_root_pem(pem)` uses the first certificate in `pem` instead.
`Error::Config` if it cannot be read.

### add_crl
[@ANCHOR: ham_clear_tls_add_crl]
`add_crl(&mut self, data: &[u8]) -> Result<(), Error>`: one list, PEM (starts with `-----`) or DER; only the first PEM block is
read. `Error::Config` if unreadable. Lists are never refetched and never expire here (HAM-0008 section 8). A list signed wrongly for
the authority it names makes certificates of that authority fail verification.

### verify
[@ANCHOR: ham_clear_tls_verify_peer]
`verify(leaf, intermediates, now) -> Result<String, String>`: `leaf` and `intermediates` are DER, `now` the time to judge at.
Returns the callsign, or the reason for refusal as text. Checks `read_leaf`, then the path to the root with rustls-webpki (dates,
signatures, path length, name constraints, the extended key usage that goes with the policy) and the lists for every certificate of
the path; a certificate whose status no list gives is accepted. It does not prove possession of the key; the TLS handshake does.

### read_leaf
[@ANCHOR: ham_clear_tls_read_leaf]
`read_leaf(leaf: &[u8]) -> Result<(String, KeyUsage), String>`: policy 1.3.6.1.4.1.66926.2.2 (licensed member, clientAuth chain) or
.2.1 (station, serverAuth chain); .2.3 (listener) and anything else are refused. Exactly one subject attribute
1.3.6.1.4.1.66926.1.1, upper-cased, one to three `/`-joined parts of 1 to 8 letters and digits with at least one of each overall.

## The cipher suites

### suites
[@ANCHOR: ham_clear_tls_suites]
`suites() -> Vec<SupportedCipherSuite>`: the two RFC 9150 suites, built once per process (the boxed values live as long as the
process), taking hash and HKDF from the rustls ring suites of the same hash. `confidentiality_limit` is unlimited: there is no
confidentiality to wear out. QUIC and kernel TLS secret extraction are not supported.

### HKDF substitution
[@ANCHOR: ham_clear_tls_expand]
`Expander::expand_slice(info, output)`: every request goes to rustls' HKDF except the record key request (info exactly
`KEY_INFO`: length 32, label `tls13 key`, empty context), which gets a handle for the traffic secret instead.

### store and take
[@ANCHOR: ham_clear_tls_handle]
`store(alg, secret) -> [u8; 32]` keeps a copy of the secret in a process-wide mutex-guarded table under
HMAC(secret, "ham_clear_tls handle") and counts pickups due (both ends of a loopback link derive the same secret). `take(handle)`
returns it and removes it after the last pickup. rustls builds the protector right after deriving the key, so entries are short
lived. The secrets only authenticate.

### expand_label
[@ANCHOR: ham_clear_tls_expand_label]
`expand_label(alg, secret, label) -> Vec<u8>`: TLS 1.3 HKDF-Expand-Label with empty context and output length equal to the hash
length (32 or 48), which is a single HMAC. Used for `key` and `iv`.

### Record protection
[@ANCHOR: ham_clear_tls_record_mac]
`Protector { key, iv }`, one per direction and traffic secret. `covered(seq, inner)` is what the HMAC is over: the nonce (IV with the
big-endian record sequence number XORed into its last 8 bytes), the 5-byte record header for `inner` plus tag, then `inner`.

### Writing a record
[@ANCHOR: ham_clear_tls_record_write]
`Layer::encrypt(msg, seq)`: appends the content type byte to the payload, then the HMAC (32 or 48 bytes); nothing is changed or
hidden. `Error::EncryptError` only if the layer has no key.

### Reading a record
[@ANCHOR: ham_clear_tls_record_read]
`Layer::decrypt(msg, seq)`: splits off the HMAC, compares in constant time, and returns the text. A short record or wrong HMAC is
`Error::DecryptError`, which ends the connection.

## Smaller functions

### Loading from a file
[@ANCHOR: ham_clear_tls_identity_file]
`Identity::from_pem_file(path)`: reads the whole file and calls `from_pem`; `Error::Config` names the path if it cannot be read.

### Building the verifier
[@ANCHOR: ham_clear_tls_provider]
`Endpoint::check() -> Arc<Check>`: rustls' ring provider with its suite list replaced by the two RFC 9150 suites, plus a copy of the
trust. Made afresh for each connection.

### Judging a peer in the handshake
[@ANCHOR: ham_clear_tls_check_peer]
`Check::peer(leaf, rest, now)`: `Trust::verify`, with a refusal returned as `rustls::Error::General` carrying the reason, which
makes rustls send an alert and end the handshake.

### Error text
[@ANCHOR: ham_clear_tls_error_text]
`Display` for `Error`: a prefix (`network`, `TLS`, `configuration`) and the cause, or the wanted and actual callsigns.

### TLS failures hidden in I/O errors
[@ANCHOR: ham_clear_tls_error_from_io]
`From<io::Error>`: rustls' handshake driver wraps its own errors in `io::Error`; they are unwrapped to `Error::Tls`, anything else
is `Error::Io`.

### Suite number
[@ANCHOR: ham_clear_tls_suite_number]
`Stream::suite() -> u16`: the negotiated suite's IANA number.

### Transport access
[@ANCHOR: ham_clear_tls_get_ref]
`Stream::get_ref() -> &S`: the transport, for timeouts and addresses. Writing to it directly would corrupt the TLS stream.

### Reading
[@ANCHOR: ham_clear_tls_stream_read]
`Read::read`: verified plaintext; blocks on the transport; 0 after the peer's `close_notify`; `UnexpectedEof` if the transport
closed without one; `InvalidData` for a damaged record.

### Writing
[@ANCHOR: ham_clear_tls_stream_write]
`Write::write`: queues and sends the bytes as TLS records, readable on the wire.

### Flushing
[@ANCHOR: ham_clear_tls_stream_flush]
`Write::flush`: sends anything still queued.

### Taking a secret
[@ANCHOR: ham_clear_tls_take]
`take(handle) -> Option<Vec<u8>>`: see store and take above; `None` for an unknown or wrong-length handle.

### Building a suite
[@ANCHOR: ham_clear_tls_build_suite]
`build(id, base, alg, aead) -> Option<SupportedCipherSuite>`: a TLS 1.3 suite numbered `id` with the hash and HKDF of `base`; `None`
only if `base` is not a TLS 1.3 suite. Leaks two small boxes, once per process.
