# ham_clear_ssh function notes

The user guide is the crate's `README.md`; the protocol is HAM-0004. All calls are `async` on a tokio runtime. None panics on peer
input. None keys a transmitter.

## Stations and certificates

### Identity
[@ANCHOR: ham_clear_ssh_identity]
`Identity { chain_pem, key, authorities, callsign }`: our certificate chain as sent (own certificate first, self-signed ones left
out, under 8192 bytes), private key, the CA certificates of our file (helpers only, never roots) and callsign. Owned, `Clone`.

| Call | Arguments | Returns |
|---|---|---|
| `load(cert, key, passphrase)` | two PEM file paths; passphrase for an encrypted PKCS#8 or OpenSSH key | `Identity` |
| `from_pem_file(path)` | one file with chain and unencrypted key | `Identity` |
| `from_pem(cert_pem, key_pem, passphrase)` | the same as text | `Identity` |
| `callsign()` | | the certificate's callsign |

Keys: PKCS#8, SEC1 (`EC PRIVATE KEY`) or OpenSSH, ECDSA P-256 or P-384. `Error::Io` for an unreadable file; `Error::Setup` for no
certificate, our certificate breaking the callsign, listener or curve rules, a key that is not the certificate's, or a chain over
the size limit. Our own chain is not verified to a root here.

### Trust
[@ANCHOR: ham_clear_ssh_trust]
`Trust { roots, intermediates, crls }`, all DER, held in memory, `Clone`; nothing is fetched.

| Call | Meaning |
|---|---|
| `hams()` | Root A from `certs/root_a.pem` |
| `from_bundle(pem)` | self-signed entries are roots, others intermediates; no root is `Error::Setup` |
| `add_ca(pem)` | the same split, added; a self-signed entry becomes trusted |
| `add_crls(pem)` | PEM CRLs; blank text adds nothing; unreadable text is `Error::Setup` |
| `load(bundle_path, crl_path)` | the two above from files; a missing CRL file means no revocation list |

### Peer and Role
[@ANCHOR: ham_clear_ssh_peer]
`Peer { callsign, names, key }`: `callsign` in capitals as in the certificate; `names` the DNS names and IP addresses of its
subjectAltName; `key` the SSH form of its public key. `account()` is the login name (lower case, `/` to `_`). `Role::Client` or
`Role::Server` selects the extended key usage required.

### verify
[@ANCHOR: ham_clear_ssh_verify]
`Trust::verify(chain_pem, role) -> Result<Peer, Error>`: the first certificate is the peer's, the rest are untrusted helpers. Checks
(HAM-0004 "Certificate checks"): path to a held root with the role's usage, dates against the system clock, name constraints;
revocation by held CRLs (stale ones count; an issuer without one is not revoked; every certificate of the path is looked up); one
well-formed callsign; no listener policy; ECDSA P-256 or P-384. `Error::Refused` with the reason. It does **not** prove possession
of the key, or match a name or callsign: the callers do. Hub-issued router certificates (HAM-0026) do not verify.

## Connections

### Config
[@ANCHOR: ham_clear_ssh_config]
| Field | Default | Meaning |
|---|---|---|
| `id_interval` | 540 s | period of `DE <call>`, held between 1 s and 600 s |
| `station_call` | `None` | call to identify with instead of the certificate's (club station); not checked |
| `handshake_timeout` | 120 s | limit on connection setup, certificate exchange and login |

### Expected server
[@ANCHOR: ham_clear_ssh_expected_server]
`ExpectedServer::Name(host)`: a server certificate whose subjectAltName has `host` (case-insensitive), per HAM-0004.
`ExpectedServer::Callsign(call)`: a server or client certificate carrying `call`; an extension for member-to-member links.

### Algorithms
[@ANCHOR: ham_clear_ssh_algorithms]
The only offers: `curve25519-sha256` with strict key exchange, ECDSA nistp256/nistp384 host keys, cipher `none`, MAC
`hmac-sha2-256`, no compression.

### Certificate exchange
[@ANCHOR: ham_clear_ssh_exchange]
`exchange_chains(stream, own_chain) -> (peer_chain, peer_version_line)`: writes our chain and SSH version line in one write, then
reads lines (at most 200, each at most 256 bytes, chain at most 8192 bytes) up to the peer's `SSH-` line, one byte at a time so
nothing after it is consumed. `Replay` then gives russh that line and drops the version line russh writes itself. The version text is
fixed (`SSH_ID`) because it is part of the exchange hash.

### connect
[@ANCHOR: ham_clear_ssh_connect]
`connect(identity, trust, host, port, config)` opens TCP and calls `connect_stream(identity, trust, stream, expect, config)` with
`Name(host)`. Steps: exchange, verify the server, SSH handshake (host key must be the certificate's), public-key login as our
account, start the identification task. Errors: `Io` (transport, timeout), `Refused`, `Ssh`.

### Client
[@ANCHOR: ham_clear_ssh_client]
`server()` is the verified `Peer`. `exec(command) -> Output { stdout, stderr, status }` opens a session, runs one command and
collects all output in memory until the channel closes; `status` is `None` if none was sent. `shell()` opens a session with a shell
request (no pty) as a byte stream. `close()` sends the disconnect with `DE <call>` and waits up to 5 s for it to leave. Dropping a
`Client` stops identification and sends no `DE`.

### accept
[@ANCHOR: ham_clear_ssh_accept]
`accept(identity, trust, stream, config) -> Connection`, one call per connection, in your own task. The client's chain is verified
before any SSH traffic. Login is public key only, user equal to the callsign's account and key equal to the certificate's; password,
keyboard-interactive and `none` are refused. It returns before login: the first `next_session()` comes only after it. The
connection is driven by a spawned task. `Connection::client()` is the verified `Peer`; `close()` sends `DE <call>`.

### Session
[@ANCHOR: ham_clear_ssh_session]
`Session { command: Option<Vec<u8>>, stream }`: `command` is the exec line (bytes, untrusted) or `None` for a shell request. `pty`
requests fail. `stream` reads what the client sends and writes to its standard output. `exit(status)` flushes, sends the status, EOF
and close; when it was the last open session the connection is disconnected with `DE <call>`. Dropping a session sends no status.
