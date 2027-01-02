# ham_clear_tls: authenticated, unencrypted TLS for amateur radio

A small Rust library that gives your program a TLS 1.3 link on which

* each end **knows the other's callsign**, proved by a hams.com certificate,
* nobody can **change, add, replay or remove** data without being noticed, and
* **nothing is hidden**: anyone receiving the channel can read everything, including both certificates.

It uses the two cipher suites of [RFC 9150](https://www.rfc-editor.org/rfc/rfc9150), `TLS_SHA256_SHA256` and `TLS_SHA384_SHA384`,
which authenticate with HMAC and encrypt nothing. No other suite is ever offered or accepted, so the library cannot encrypt by
accident or by a peer's request. It needs no internet connection to work. It is built on unmodified [rustls](https://github.com/rustls/rustls).

## Everything you send is public and recorded

**Treat every byte as published.** All radio-frequency traffic on the hams.com network is published to a public internet firehose:
anyone, anywhere, can read it, and it is recorded. A radio receiver can do the same with any transmission of yours.

An application using this link **must never send passwords, bearer tokens, API keys or session cookies**: whoever reads them can use
them. Authenticate with certificates (this link already tells you the peer's callsign) or with a signature made for each request.
Do not send anything else you would not put on a public page.

## Part 97: why this may go on the air

47 CFR 97.113(a)(4) forbids "messages encoded for the purpose of obscuring their meaning". This link obscures nothing: the bytes of
your messages are sent as you wrote them, each TLS record followed by a check value (an HMAC). The key exchange at the start makes a
shared secret that is used only to compute those check values, so that a station without the keys cannot forge them; it cannot be used
to read anything, because nothing is scrambled. Signatures and check values identify and protect; they do not conceal.

This is the authors' engineering explanation, not a ruling by the FCC or legal advice. You remain the control operator. In particular:

* **Identify your station** (97.119) as you would in any mode. The certificate sent at the start of a connection is not a substitute
  for identifying every ten minutes and at the end; your program or your modem protocol has to do that.
* Everything you carry over the link must still be legal content (no business traffic, third-party rules, and so on).
* **Never send a password, bearer token, session cookie or other secret** over it (see above).
* Outside the United States, check your own rules.
* On the internet or a wired LAN, if you want secrecy, use ordinary TLS, not this.

## Getting your certificate and key

You need a hams.com account with a **verified amateur licence**. An account without one gets a *listener* certificate, which has no
callsign and which this library refuses.

1. Sign in at <https://hams.com> and open <https://hams.com/my/certificates>. If the page says your certificates are listener
   certificates, have your licence verified first.
2. If you hold several licences, choose one in "Licence for this certificate". Optionally type a name under "Name for this device".
3. Open **"Advanced: use as a TLS client certificate (export a file)"** at the bottom of the "Add this browser" box.
4. Press **"Create and download a PEM file (certificate and key)"**.

Your browser saves `hams-member-certificate.pem`. It holds your certificate, the certificates of the authorities above it, and your
private key. The key is made in your browser and hams.com never receives it, so **it cannot be downloaded again**: if you lose the
file, revoke that entry on the same page and make a new one.

The private key in the file is **not password protected**. Anyone who copies the file can be you:

```sh
chmod 600 hams-member-certificate.pem        # Linux and macOS
```

On Windows keep it in a folder only your account can read. If it may have been copied, press "Revoke" for it on the same page.

The "Create a certificate for this browser" button is *not* what you want: that key stays inside the browser and no program can load it.

If you already downloaded the password-protected PKCS#12 (`.p12`) file instead, convert it:

```sh
openssl pkcs12 -in hams-member-certificate.p12 -nodes -out hams-member-certificate.pem
```

The same file serves for calling and for answering. (Relays also have *station* certificates, issued to them automatically; the library
accepts those too.)

### Revocation lists (optional, recommended)

A revocation list names certificates that have been withdrawn. Fetch the lists while you have internet; the library uses whatever you
give it, however old, so keep a copy with your station:

```sh
curl -o identity.crl      https://hams.com/identity-ca/crl      # member certificates
curl -o relay.crl         https://hams.com/relay-ca/crl         # relay station certificates
curl -o identity_root.crl https://hams.com/ca/identity_root.crl # the authorities themselves
curl -o relay_root.crl    https://hams.com/ca/relay_root.crl
curl -o root_b.crl        https://hams.com/ca/root_b.crl
curl -o root_a.crl        https://hams.com/ca/root_a.crl
```

A certificate that no list you hold names is accepted. With no lists at all, nothing counts as revoked.

## Adding it to your program

You need Rust (<https://rustup.rs>) and a C compiler (for the `ring` cryptography crate): `build-essential` on Debian and Raspberry Pi
OS, the Xcode command line tools on macOS, the Visual Studio C++ build tools on Windows. In your `Cargo.toml`:

```toml
[dependencies]
ham_clear_tls = "0.1"
```

Calling a station:

```rust,no_run
use ham_clear_tls::{Endpoint, Identity, Trust};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut trust = Trust::hams()?; // the hams.com root is built in
    trust.add_crl(&std::fs::read("identity.crl")?)?; // optional
    let me = Endpoint::new(Identity::from_pem_file("hams-member-certificate.pem")?, trust);

    let tcp = TcpStream::connect("192.0.2.10:7373")?;
    tcp.set_read_timeout(Some(Duration::from_secs(120)))?;
    let mut link = me.connect(tcp, Some("W1AW"))?; // None: any licensed station
    println!("connected to {}", link.peer_callsign());

    link.write_all(b"hello\n")?;
    let mut reply = String::new();
    BufReader::new(&mut link).read_line(&mut reply)?;
    link.close()?;
    Ok(())
}
```

Answering:

```rust,no_run
# use ham_clear_tls::{Endpoint, Identity, Trust};
# use std::io::Write;
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let me = Endpoint::new(Identity::from_pem_file("me.pem")?, Trust::hams()?);
let listener = std::net::TcpListener::bind("0.0.0.0:7373")?;
for tcp in listener.incoming() {
    let tcp = tcp?;
    tcp.set_read_timeout(Some(std::time::Duration::from_secs(600)))?;
    match me.accept(tcp) {
        Ok(mut link) => {
            // Decide here what this callsign may do.
            let caller = link.peer_callsign().to_string();
            writeln!(link, "welcome, {caller}")?;
            link.close()?;
        }
        Err(e) => eprintln!("refused: {e}"),
    }
}
# Ok(())
# }
```

The whole interface:

| Call | What it does |
|---|---|
| `Identity::from_pem_file(path)` / `from_pem(bytes)` | load your certificate chain and key |
| `Trust::hams()` | trust hams.com (`with_root_pem` for test certificates) |
| `Trust::add_crl(bytes)` | add a revocation list, PEM or DER |
| `Endpoint::new(identity, trust)` | your station |
| `Endpoint::connect(io, Some("CALL"))` | call over any `Read + Write` |
| `Endpoint::accept(io)` | answer over any `Read + Write` |
| `Stream` | `Read`, `Write`, `peer_callsign()`, `suite()`, `get_ref()`, `close()` |

The calls block; there is no async interface. To read and write at the same time from two threads you have to share the `Stream`
behind your own lock, or take turns as your protocol allows.

Being authenticated only says *who* is at the other end. What that station may do is your program's decision.

## Trying it

With test certificates (their own throw-away root, so no hams.com account is needed), from `daemons/ham_clear_tls`:

```sh
cargo run --example test_certs -- /tmp/demo
cargo run --example server -- /tmp/demo/server.pem 127.0.0.1:7373 --root /tmp/demo/root.pem
# in a second terminal
cargo run --example client -- /tmp/demo/client.pem 127.0.0.1:7373 --station N0SRV --root /tmp/demo/root.pem
```

With your own certificate, leave out `--root`, and add `--crl identity.crl` as wanted.

To talk to it with OpenSSL 3.4 or later (useful in other languages and for debugging):

```sh
openssl s_client -connect HOST:7373 -tls1_3 -ciphersuites TLS_SHA256_SHA256 -cipher 'NULL@SECLEVEL=0' \
  -cert hams-member-certificate.pem -cert_chain hams-member-certificate.pem -key hams-member-certificate.pem
```

(That command does not by itself check the server's certificate.) Capture the traffic with `tcpdump -A` and you will see your text.

## Troubleshooting

| Message | Meaning and cure |
|---|---|
| `listener certificate (no transmit licence)` | The peer's certificate has no callsign. Get your licence verified, then make a new certificate. |
| `UnknownIssuer` | Not a hams.com certificate, or the file lacks the authority certificates. Use the PEM download unchanged. Test certificates need `--root`. |
| `Revoked` | That certificate has been withdrawn. Make a new one. |
| `Expired` / `NotValidYet` | Check the computer's clock first; a Raspberry Pi with no clock chip and no network is often years out. |
| `not a licensed member or station certificate` | Some other kind of certificate. |
| `wanted X, but the peer is Y` | You reached a different station than you asked for. |
| `received fatal alert`, or the first read fails just after `connect` | The other end refused *your* certificate; its log says why. TLS 1.3 lets the caller finish before the answerer has checked it. |
| `peer is incompatible` / `HandshakeFailure` | The other program offers only encrypting suites or only TLS 1.2. It must offer an RFC 9150 suite. |
| `DecryptError` | A record's check value was wrong: the data was damaged or altered on the way. (The word is TLS's; nothing was encrypted.) Make a new connection. |
| `no certificate in the PEM`, `private key: NoItemsFound` | Wrong file, or a `.p12` that needs converting (above). |
| `UnexpectedEof` while reading | The link was cut without `close()`; data may be missing. |

## How it works

TLS record protection is replaced by HMAC exactly as RFC 9150 says: the record is `text || content type || HMAC(key, nonce ||
header || text || content type)`, sent in the clear. That includes the handshake messages after `ServerHello`, so certificates are
readable too. rustls has no RFC 9150 suites, and its suite interface passes at most 32 bytes of key and 12 of IV, too few for them;
`src/suites.rs` explains how the suites get the traffic secret through rustls' replaceable HKDF without changing rustls. The tests
check both suites against OpenSSL in both directions. A rustls release that changed how it asks for record keys would make the
handshake fail (never fall back to anything else), and the tests would show it.

Peer certificates are checked against HAM-0008 (the hams.com certificate profile): a path to Root A, which is compiled in
(`certs/root_a.pem`); licensed member or station policy; exactly one well-formed callsign; dates; the revocation lists you added.
Host names and addresses are deliberately not checked, since a station is its callsign. Session resumption and early data are off, so
every connection checks certificates.

Function-by-function notes: [docs/stories/ham_clear_tls.md](docs/stories/ham_clear_tls.md). Tests: `cargo test` (the OpenSSL tests
skip themselves if `openssl` is older than 3.4).

## Licence

Licensed under either of the [MIT licence](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE), at your option. This
is an exception to the AGPL default of the repository the library comes from, so that any program may use it. The dependencies have
their own permissive licences.

Unless you state otherwise, any contribution you submit for inclusion in this library, as defined in the Apache-2.0 licence, is
dual licensed as above, without additional terms.

## Data structures

### `Error` [@ANCHOR: ham_clear_tls_error]

`src/lib.rs`. What can go wrong. `Io`: the network failed or the peer closed during the handshake. `Tls`: the handshake failed, with the text of a refused certificate inside. `Config`: a certificate, key, root or revocation list could not be loaded. `WrongStation`: the peer is genuine but is not the callsign asked for, with `wanted` and `got`.

### `Identity` [@ANCHOR: ham_clear_tls_struct_identity]

`src/lib.rs`. This station's own credentials. `chain` is its certificate chain in DER, the end certificate first, and `key` the matching private key. Both are presented in every handshake, as client and as server, so the other station can verify who it is talking to.

### `Endpoint` [@ANCHOR: ham_clear_tls_endpoint]

`src/lib.rs`. One station, ready to `connect` to others and `accept` them. `identity` is its certificate chain and private key, and `trust` the root certificate and revocation lists used to judge the peer. It holds no open connection, so one value serves any number of them.

### `Check` [@ANCHOR: ham_clear_tls_check]

`src/lib.rs`. The certificate verifier handed to rustls for both directions. `trust` judges the peer's chain against the root and revocation lists, and `provider` supplies the signature algorithms used to check the peer's handshake signature. A refusal is returned as a TLS error carrying the reason.

### `Side` [@ANCHOR: ham_clear_tls_side]

`src/lib.rs`. The rustls connection behind an open link: `Client` for the end that connected and `Server` for the end that accepted, each owning the underlying transport `S`. The two rustls types differ, and this lets `Stream` offer one read and write interface for both.

### `Stream` [@ANCHOR: ham_clear_tls_stream]

`src/lib.rs`. An open link to a verified station, read and written like a `TcpStream`. `peer` is the callsign taken from the peer's verified certificate and `side` the TLS connection. What is written is authenticated but not secret: anyone listening can read it.

### `ReadmeDoctests` [@ANCHOR: ham_clear_tls_readme_doctests]

`src/lib.rs`. An empty type that exists only when documentation tests are built. Its documentation is the text of the crate's README, so every Rust example in the README is compiled by `cargo test --doc` and cannot silently go out of date. It has no fields and is not part of the library.

### `Secrets` [@ANCHOR: ham_clear_tls_secrets]

`src/suites.rs`. Traffic secrets waiting to be picked up, keyed by the 32-byte handle that stands for each. The value is the secret and the number of pickups still due, more than one when a client and a server in one process derive the same secret. An entry is removed at its last pickup.

### `Protector` [@ANCHOR: ham_clear_tls_protector]

`src/suites.rs`. The integrity protection of one direction of a connection. `key` is the HMAC key and `iv` the value XORed with the record sequence number to form the nonce; both are derived from the traffic secret, and the tag length equals the length of `iv`.

### `Layer` [@ANCHOR: ham_clear_tls_layer]

`src/suites.rs`. The record encrypter or decrypter for one direction, which encrypts nothing. It holds the `Protector`, or `None` if rustls did not derive its key in the expected way, in which case every record fails rather than going out unprotected.

### `Integrity` [@ANCHOR: ham_clear_tls_integrity]

`src/suites.rs`. The cipher suite's "AEAD" as rustls sees it, which is an HMAC only (RFC 9150). Its field is the HMAC algorithm. It builds a `Layer` for each direction from the handle rustls passes as the key, and refuses to export traffic secrets.

### `HandleHkdf` [@ANCHOR: ham_clear_tls_handle_hkdf]

`src/suites.rs`. rustls' own HKDF with one substitution for record keys. `inner` is the ordinary HKDF and `alg` the HMAC algorithm of the same hash. All operations pass through except that expanders it creates replace a record key with a handle to the traffic secret.

### `Expander` [@ANCHOR: ham_clear_tls_expander]

`src/suites.rs`. One HKDF expander over a traffic secret. `inner` does the ordinary derivations; `alg` and `secret` are kept so that when rustls asks for a record key (length 32, label "tls13 key") it receives a handle from which the `Protector` later recovers the secret.

### `Trust` [@ANCHOR: ham_clear_tls_struct_trust]

`src/verify.rs`. Whom to believe. `root` is the one root certificate that a peer's chain must lead to, and `crls` the revocation lists held, each shared so the value is cheap to clone. A peer certificate that is on a held list is refused during the handshake.
