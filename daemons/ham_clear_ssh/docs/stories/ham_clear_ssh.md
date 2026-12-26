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

## Internal and helper functions

### identity from pem
[@ANCHOR: ham_clear_ssh_identity_from_pem]
`Identity::from_pem(cert_pem: &str, key_pem: &str, passphrase: Option<&str>) -> Result<Identity, Error>`: reads every certificate block of `cert_pem` (first is ours) and one private key from `key_pem`; both may be the same text. `passphrase` only for an encrypted PKCS#8 or OpenSSH key. `Error::Setup` as listed under Identity. Self-signed certificates after the first are kept as helpers and not sent. Blocking only for the parsing; no side effects.

### decode key
[@ANCHOR: ham_clear_ssh_decode_key]
`decode_key(pem: &str, passphrase: Option<&str>) -> Result<PrivateKey, Error>`: a block `EC PRIVATE KEY` (SEC1, unencrypted, P-256 or P-384) is converted with the p256/p384 crates; any other format goes to russh's decoder. `Error::Setup` for an unreadable key or wrong passphrase.

### error display
[@ANCHOR: ham_clear_ssh_error_display]
`Error::fmt` (`Display`): one line, the variant's prefix (`setup:`, `refused:`, `ssh:`, none for I/O) and its text. Holds no key material.

### to pem
[@ANCHOR: ham_clear_ssh_to_pem]
`to_pem(der: &[u8]) -> String`: one `CERTIFICATE` PEM block, base64 in 64-character lines with `\n` ends, so that every line fits the peer's 255-byte line limit. Pure.

### cert parse
[@ANCHOR: ham_clear_ssh_cert_parse]
`Cert::parse(der: &[u8]) -> Result<Cert { callsign, names, key }, String>`: the hams.com fields of one certificate, without any chain check. The error text is `not a certificate`, `no callsign` (absent or not 1 to 3 parts of 1 to 8 capitals and digits with at least one of each), `listener (SWL) certificate` or `key is not ECDSA P-256 or P-384`. Pure; safe on untrusted input.

### trust from bundle
[@ANCHOR: ham_clear_ssh_trust_from_bundle]
`Trust::from_bundle(bundle_pem: &str) -> Result<Trust, Error>`: `add_ca` on an empty `Trust`, then `Error::Setup` if no self-signed root was found.

### trust add ca
[@ANCHOR: ham_clear_ssh_trust_add_ca]
`add_ca(&mut self, pem: &str) -> Result<(), Error>`: every certificate block; issuer equal to subject makes a trusted root, anything else an intermediate. `Error::Setup` for unreadable input. The caller vouches for the source: a self-signed certificate becomes trusted.

### trust with helpers
[@ANCHOR: ham_clear_ssh_trust_with_helpers]
`with_helpers(&self, helpers: &[CertificateDer]) -> Trust` (crate only): a copy with the non-self-signed certificates of `helpers` added as intermediates, used for the CA certificates of our own PEM file. It never adds a root.

### trust add crls
[@ANCHOR: ham_clear_ssh_trust_add_crls]
`add_crls(&mut self, pem: &str) -> Result<(), Error>`: appends every PEM revocation list. Blank text is accepted and adds nothing. Text with no list, or a list that does not parse, is `Error::Setup` and adds nothing.

### trust load
[@ANCHOR: ham_clear_ssh_trust_load]
`Trust::load(bundle: path, crl: Option<&Path>) -> Result<Trust, Error>`: reads the files (blocking). A named CRL file that does not exist means no list; any other read error is `Error::Io`.

### replay read
[@ANCHOR: ham_clear_ssh_replay_read]
`Replay::poll_read`: first the stored peer version line, in pieces if the buffer is small, then the stream unchanged.

### replay write
[@ANCHOR: ham_clear_ssh_replay_write]
`Replay::poll_write`: while russh writes its version line (already on the wire), reports the bytes as written and drops them; a byte that differs from `SSH_ID` is an I/O error. Afterwards writes pass through.

### client exec
[@ANCHOR: ham_clear_ssh_client_exec]
`Client::exec(&self, command: &str) -> Result<Output, Error>`: one session, one command, output held in memory without limit until the channel closes. `Error::Refused` if the server rejects the request. The command goes out in the clear. Waits as long as the server keeps the channel open.

### client shell
[@ANCHOR: ham_clear_ssh_client_shell]
`Client::shell(&self) -> Result<ChannelStream, Error>`: opens a session, sends a shell request without a pty, returns the byte stream. A refusal by the server shows as end of stream.

### connect stream
[@ANCHOR: ham_clear_ssh_connect_stream]
`connect_stream(identity, trust, stream, expect: ExpectedServer, config) -> Result<Client, Error>`: `stream` is any reliable byte stream, owned from here. Order: certificate exchange, verification of the server (chain, then name or callsign), SSH handshake, public-key login, identification task. Bounded by `handshake_timeout` (`Error::Io`, timed out). On any error the stream is dropped.

### client close
[@ANCHOR: ham_clear_ssh_client_close]
`Client::close(self) -> Result<(), Error>`: sends `SSH_MSG_DISCONNECT` with `DE <call>` and waits, up to 5 s, for the connection task to end. `Error::Ssh` if the connection is already gone.

### server login ok
[@ANCHOR: ham_clear_ssh_server_login_ok]
`ServerHandler::login_ok(user, key) -> server::Auth`: `Accept` only when `user` is the verified certificate's account name and `key` is its key; otherwise a rejection. Used both for the offered key and for the signed request (russh checks the signature before the second).

### server start
[@ANCHOR: ham_clear_ssh_server_start]
`ServerHandler::start(channel_id, command, session)`: for a shell or exec request on a channel not yet started, answers success and queues a `Session` for the application; a second request on the same channel gets failure. The queue is unbounded, one entry per channel.

### server identify
[@ANCHOR: ham_clear_ssh_server_identify]
`auth_succeeded`: starts the task that sends `DE <call>` at once and every `id_interval`; it ends when a send fails, that is when the connection is gone.

### server channel open
[@ANCHOR: ham_clear_ssh_server_channel_open]
`channel_open_session`: keeps the new channel until a shell or exec request and accepts the open. russh calls it only after login and limits the number of channels.

### session exit
[@ANCHOR: ham_clear_ssh_session_exit]
`Session::exit(self, status: u32) -> Result<(), Error>`: flush, exit status, EOF, close; if no other session is open, disconnect with `DE <call>`. `Error::Io` or `Error::Ssh` if the connection is gone.
