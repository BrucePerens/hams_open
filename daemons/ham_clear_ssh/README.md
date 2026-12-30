# ham_clear_ssh: authenticated, unencrypted SSH for amateur radio

A small Rust library that gives your program an SSH link on which

* each end **knows the other's callsign**, proved by a hams.com certificate,
* nobody can **change, add, replay or remove** data without being noticed (an HMAC-SHA-256 on every packet), and
* **nothing is hidden**: anyone receiving the channel can read everything.

It is standard SSH with the `none` cipher of RFC 4253, as specified in HAM-0004, and it talks to the `hams-dropbear`
server and `hams-ssh` client of `openwrt/hams-ssh`. No encrypting cipher is ever offered or accepted. It needs no internet connection.

## Everything you send is public and recorded

**Treat every byte as published.** All radio-frequency traffic on the hams.com network is published to a public internet firehose:
anyone, anywhere, can read it, and it is recorded. That includes user names, certificates, commands and their output.

Login is **by certificate only**. Our server refuses password and keyboard-interactive login, and this library never sends either.
The private key never leaves your computer. Your application **must never send passwords, tokens, API keys or cookies** over a
session (a `sudo` prompt, a Wi-Fi key, `cat` of a key file): whoever reads them can use them.

## Part 97

Nothing is scrambled, so no meaning is obscured (47 CFR 97.113(a)(4)); this is the authors' reading, not an FCC ruling. You remain
the control operator. Each end sends `DE <callsign>` after login, every nine minutes and when it closes the connection; whether that
form satisfies 97.119 on its own is an open question in HAM-0004. Outside the United States, check your own rules. On the internet,
if you want secrecy, use ordinary SSH.

## Getting your certificate and key

Follow "Getting your certificate and key" in the [ham_clear_tls guide](../ham_clear_tls/README.md): you get one file,
`hams-member-certificate.pem`, holding your certificate, the authorities above it and your private key. This library reads that
file as it is. Keep it private (`chmod 600`).

Revocation lists are optional and recommended; the same guide shows how to fetch them. Concatenate them into one PEM file
(`openssl crl -inform DER -in x.crl` turns a DER list into PEM; a list that is already PEM is left as it is). A stale list still
counts; with none, nothing is treated as revoked.

## Which certificate the other end needs

| You connect to | The server must present | How |
|---|---|---|
| a hams node (`hams-dropbear`), or any server with a station certificate | a server certificate naming the host you typed | `connect(.., host, port, ..)` |
| another member's program, using that member's certificate | any verified certificate with the callsign you name | `connect_stream(.., ExpectedServer::Callsign("W1AW".into()), ..)` |

The second is an extension to HAM-0004. The `hams-ssh` client does not accept a member certificate from a server.

A hams node's certificate comes from the relay branch of hams.com's authorities. `Trust::hams()` trusts Root A and builds the path
from what the node sends and what your own file holds. If it answers `UnknownIssuer`, add the node's authority certificates with
`trust.add_ca(pem)`, or load the CA bundle you use for `hams-ssh` with `Trust::load`.

## Adding it to your program

You need Rust (<https://rustup.rs>) and a C compiler (for the `ring` cryptography crate): `build-essential` on Debian and Raspberry
Pi OS, the Xcode command line tools on macOS, the Visual Studio C++ build tools on Windows. It is not on crates.io:

```toml
[dependencies]
ham_clear_ssh = { git = "https://github.com/BrucePerens/hams_open" }
tokio = { version = "1", features = ["full"] }
```

Calling a node and running one command:

```rust,no_run
use ham_clear_ssh::{connect, Config, Identity, Trust, PORT};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let me = Identity::from_pem_file("hams-member-certificate.pem")?;
    let trust = Trust::hams()?;
    let client = connect(&me, &trust, "w1aw-node.ham", PORT, &Config::default()).await?;
    let out = client.exec("uptime").await?;
    println!("{}", String::from_utf8_lossy(&out.stdout));
    client.close().await?; // sends DE <your call>
    Ok(())
}
```

Answering. The library runs no programs and opens no shell: you get the verified callsign and a byte stream, and you decide.

```rust,no_run
use ham_clear_ssh::{accept, Config, Identity, Trust, PORT};
use tokio::io::AsyncWriteExt;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let me = Identity::from_pem_file("station.pem")?;
    let trust = Trust::hams()?;
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", PORT)).await?;
    loop {
        let (tcp, _) = listener.accept().await?;
        let (me, trust) = (me.clone(), trust.clone());
        tokio::spawn(async move {
            let Ok(mut link) = accept(&me, &trust, tcp, &Config::default()).await else { return };
            let caller = link.client().callsign.clone(); // verified
            while let Some(mut session) = link.next_session().await {
                // session.command is what was asked for, or None for a shell request
                if session.stream.write_all(format!("hello {caller}\n").as_bytes()).await.is_ok() {
                    let _ = session.exit(0).await;
                }
            }
        });
    }
}
```

A certificate that verifies says *who* is calling, not what they may do. Check the callsign before doing anything for them.

Other transports: `connect_stream` and `accept` take any reliable, ordered byte stream (`tokio` `AsyncRead + AsyncWrite`), such as a
serial line or a modem link. For a slow radio link raise `Config::handshake_timeout`; a club station sets `Config::station_call`.

## Running the example

From `daemons/ham_clear_ssh` (`hams` means the built-in root; `crl.pem` may be absent):

```sh
F=hams-member-certificate.pem
cargo run --example clear_ssh -- run  $F $F hams crl.pem w1aw-node.ham 2022 uptime
cargo run --example clear_ssh -- serve station.pem station.pem hams crl.pem 0.0.0.0:2022
cargo run --example clear_ssh -- call $F $F hams crl.pem 192.0.2.10 2022 N0ABC hello
```

The `hams-ssh` client of `openwrt/hams-ssh` can call your server too. Plain OpenSSH cannot: it has no `none` cipher.

## Troubleshooting

| Message | Meaning and cure |
|---|---|
| `no callsign`, `listener (SWL) certificate` | Get your licence verified, then make a new certificate. |
| `UnknownIssuer` | Not a hams.com certificate, or an authority certificate is missing (`add_ca`). |
| `Revoked` | The certificate was withdrawn. |
| `Expired`, `NotValidYet` | Check the computer's clock first. |
| `RequiredEkuNotFound` | You called by host name a station that has only a member certificate: use `ExpectedServer::Callsign`. |
| `... is not a name of the certificate` | Type the host name or address that the server's certificate names. |
| `the server refused our certificate` | The server's log says why. |
| `UnexpectedEof` during connect | The other end refused your certificate and hung up, or is not this kind of SSH. |
| `NoCommonAlgo` | The other program offers only encrypting ciphers, no `hmac-sha2-256`, or no strict key exchange. |
| `PacketAuth` | A packet's check value was wrong: data damaged or altered on the way. Connect again. |

## Limits

No terminal (pty) is allocated, and there is no port, agent or file forwarding. Hub-issued router certificates (HAM-0026) are
refused, as HAM-0004 asks of a station attached to no hub. Certificates are checked when a connection starts, not during it.

## The patched russh

`vendor/russh` is russh 0.67.1 (Apache-2.0). Upstream accepts the cipher name `none` but then computes **no MAC at all**, and will
silently settle on MAC `none`. `patches/001-hams-clear.patch` is the whole change: `none` keeps and requires the negotiated MAC,
strict key exchange is required with it, and `SSH_MSG_DEBUG` can be sent (station identification).

Function notes: [docs/stories/ham_clear_ssh.md](docs/stories/ham_clear_ssh.md). Tests: `cargo test`, and
`python3 -m unittest daemons/ham_clear_ssh/tests/test_interop.py` from the repository root (Linux; builds `hams-dropbear`).

## Licence

AGPL-3.0-or-later, the default of this repository, until the licence for published libraries is chosen. That asks programs that
include the library to be released under a compatible licence.

## Data structures

### `Error` [@ANCHOR: ham_clear_ssh_error]

`src/lib.rs`. Why a certificate or a connection was refused. `Io`: a file could not be read. `Setup`: a certificate, key, root bundle or revocation list of our own could not be used. `Refused`: the peer's certificate or identity was refused. `Ssh`: the SSH protocol failed, including a packet whose MAC does not verify.

### `Replay` [@ANCHOR: ham_clear_ssh_replay]

`src/session.rs`. A stream wrapper used after the certificate chains have been exchanged. `replay` holds the peer's version line, read again before the stream; `sent` holds our own version line, which russh writes first and which is swallowed because it was already sent; `stream` is the transport underneath.

### `ClientHandler` [@ANCHOR: ham_clear_ssh_client_handler]

`src/session.rs`. The client's russh event handler. Its single field, `key`, is the public key from the server's verified certificate; the SSH host key offered in the handshake must be that key, so a connection to anything that cannot sign with the certificate's key is refused.

### `Output` [@ANCHOR: ham_clear_ssh_output]

`src/session.rs`. The result of `Client::exec`. `stdout` and `stderr` are the bytes the remote command wrote to each, and `status` is its exit status, or `None` when the server sent none, which is not to be read as success. All of it crossed the link readable by anyone listening.

### `ServerHandler` [@ANCHOR: ham_clear_ssh_server_handler]

`src/session.rs`. The server's russh event handler for one connection. `peer` is the verified client; `message` and `interval` are the station identification and how often it is sent; `channels` holds session channels not yet started; `open` counts running sessions; and `sessions` passes each started session to the application.

### `Connection` [@ANCHOR: ham_clear_ssh_connection]

`src/session.rs`. An accepted connection from a verified, logged-in client. `client` is who it is, `sessions` yields each session the client starts, `handle` is the russh handle used to act on the connection, and `message` is the identification text sent on it.

### `Role` [@ANCHOR: ham_clear_ssh_role]

`src/trust.rs`. What a certificate must be allowed to do to be accepted: `Client` for the certificate of a station logging in, and `Server` for the certificate of a station being logged in to. A certificate good for one use is not thereby accepted for the other.

### `Cert` [@ANCHOR: ham_clear_ssh_cert]

`src/trust.rs`. What is taken from a verified certificate: `callsign`, the station's call from the Subject; `names`, the host names the certificate is valid for, checked when connecting to a server; and `key`, its public key in SSH form, which the handshake must use.
