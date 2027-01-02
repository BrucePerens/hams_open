// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Bruce Perens K6BP

//! Loopback and OpenSSL tests of ham_clear_tls.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use ham_clear_tls::{Endpoint, Error, Identity, Stream, Trust};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use support::{Ca, LISTENER, MEMBER};

fn station(ca: &Ca, pem: &str) -> Endpoint {
    Endpoint::new(
        Identity::from_pem(pem.as_bytes()).unwrap(),
        Trust::with_root_pem(ca.root_pem().as_bytes()).unwrap(),
    )
}

fn pair() -> (TcpStream, TcpStream) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    let s = l.accept().unwrap().0;
    for t in [&c, &s] {
        t.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    }
    (c, s)
}

/// Records what the client puts on the wire and hears from it; optionally damages one byte.
struct Tap {
    io: TcpStream,
    wire: Arc<Mutex<Vec<u8>>>,
    damage: Arc<Mutex<bool>>,
}

impl Read for Tap {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.io.read(buf)?;
        self.wire.lock().unwrap().extend_from_slice(&buf[..n]);
        Ok(n)
    }
}

impl Write for Tap {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut copy = buf.to_vec();
        if *self.damage.lock().unwrap() {
            copy[7] ^= 1;
        }
        self.wire.lock().unwrap().extend_from_slice(&copy);
        self.io.write_all(&copy)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.io.flush()
    }
}

/// Handshake both sides; returns the two results.
fn meet(
    client: &Endpoint,
    server: &Endpoint,
    wanted: Option<&str>,
) -> (
    Result<Stream<TcpStream>, Error>,
    Result<Stream<TcpStream>, Error>,
) {
    let (c, s) = pair();
    thread::scope(|scope| {
        let server = scope.spawn(|| server.accept(s));
        let client = client.connect(c, wanted);
        (client, server.join().unwrap())
    })
}

// Tests [@ANCHOR: ham_clear_tls_connect]
// Tests [@ANCHOR: ham_clear_tls_accept]
// Tests [@ANCHOR: ham_clear_tls_record_write]
// Tests [@ANCHOR: ham_clear_tls_close]
// Tests [@ANCHOR: ham_clear_tls_stream_read]
// Tests [@ANCHOR: ham_clear_tls_stream_write]
// Tests [@ANCHOR: ham_clear_tls_record_mac]
// Tests [@ANCHOR: ham_clear_tls_check_peer]
// Tests [@ANCHOR: ham_clear_tls_provider]
#[test]
fn data_passes_both_ways_in_clear_text_between_verified_stations() {
    let ca = Ca::new().unwrap();
    let client = station(&ca, &ca.member("N0CLI").unwrap().pem);
    let server = station(&ca, &ca.station("N0SRV").unwrap().pem);
    let (c, s) = pair();
    let wire = Arc::new(Mutex::new(Vec::new()));
    let damage = Arc::new(Mutex::new(false));
    let tap = Tap {
        io: c,
        wire: wire.clone(),
        damage: damage.clone(),
    };
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            let mut link = server.accept(s).unwrap();
            assert_eq!(link.peer_callsign(), "N0CLI");
            let mut big = vec![0; 100_000];
            link.read_exact(&mut big).unwrap();
            link.write_all(&big).unwrap();
            link.read(&mut [0; 16])
        });
        let mut link = client.connect(tap, Some("n0srv")).unwrap();
        assert_eq!(link.peer_callsign(), "N0SRV");
        assert!([0xC0B4, 0xC0B5].contains(&link.suite()));
        let message: Vec<u8> = b"CQ CQ DE N0CLI "
            .iter()
            .copied()
            .cycle()
            .take(100_000)
            .collect();
        link.write_all(&message).unwrap();
        let mut echo = vec![0; message.len()];
        link.read_exact(&mut echo).unwrap();
        assert_eq!(echo, message);
        let seen = wire.lock().unwrap().clone();
        for readable in [&b"CQ CQ DE N0CLI "[..], b"N0CLI", b"N0SRV"] {
            assert!(
                seen.windows(readable.len()).any(|w| w == readable),
                "not readable on the air"
            );
        }
        // A changed byte is noticed. Tests [@ANCHOR: ham_clear_tls_record_read]
        *damage.lock().unwrap() = true;
        link.write_all(b"altered in transit").unwrap();
        let error = server.join().unwrap().unwrap_err();
        assert!(error.to_string().contains("decrypt"), "{error}");
    });
}

fn refusal(result: Result<Stream<TcpStream>, Error>) -> String {
    match result {
        Ok(link) => panic!("accepted {}", link.peer_callsign()),
        Err(e) => e.to_string(),
    }
}

// Tests [@ANCHOR: ham_clear_tls_verify_peer]
// Tests [@ANCHOR: ham_clear_tls_read_leaf]
// Tests [@ANCHOR: ham_clear_tls_error_text]
#[test]
fn a_server_refuses_certificates_that_name_no_licensed_station() {
    let ca = Ca::new().unwrap();
    let other = Ca::new().unwrap();
    let server = station(&ca, &ca.station("N0SRV").unwrap().pem);
    let cases = [
        (
            ca.leaf(Some("N0SWL"), LISTENER, false, 1).unwrap(),
            "listener",
        ),
        (ca.leaf(None, MEMBER, false, 2).unwrap(), "no callsign"),
        (
            ca.leaf(Some("hello"), MEMBER, false, 3).unwrap(),
            "malformed",
        ),
        (
            ca.leaf(Some("N0BAD"), 4, false, 4).unwrap(),
            "not a licensed member",
        ),
        (ca.leaf(Some("N0BAD"), MEMBER, true, 5).unwrap(), "refused"), // member policy under the server-only CA
        (other.member("N0BAD").unwrap(), "refused"),
    ];
    for (leaf, why) in cases {
        let client = Endpoint::new(
            Identity::from_pem(leaf.pem.as_bytes()).unwrap(),
            Trust::with_root_pem(ca.root_pem().as_bytes()).unwrap(),
        );
        let (_, accepted) = meet(&client, &server, None);
        let text = refusal(accepted);
        assert!(text.contains(why), "{why}: {text}");
    }
}

// Tests [@ANCHOR: ham_clear_tls_add_crl]
#[test]
fn a_listed_certificate_is_refused_even_by_an_old_list_and_others_are_not() {
    let ca = Ca::new().unwrap();
    let mut trust = Trust::with_root_pem(ca.root_pem().as_bytes()).unwrap();
    trust
        .add_crl(ca.identity_crl(100).unwrap().as_bytes())
        .unwrap();
    let server = Endpoint::new(
        Identity::from_pem(ca.station("N0SRV").unwrap().pem.as_bytes()).unwrap(),
        trust,
    );
    let (_, revoked) = meet(
        &station(&ca, &ca.member("N0CLI").unwrap().pem),
        &server,
        None,
    );
    assert!(refusal(revoked).contains("Revoked"));
    let fine = ca.leaf(Some("N0OK"), MEMBER, false, 101).unwrap();
    let (c, s) = meet(&station(&ca, &fine.pem), &server, None);
    assert_eq!(s.unwrap().peer_callsign(), "N0OK");
    c.unwrap();
}

#[test]
fn the_caller_gets_the_station_it_asked_for_or_nothing() {
    let ca = Ca::new().unwrap();
    let client = station(&ca, &ca.member("N0CLI").unwrap().pem);
    let server = station(&ca, &ca.station("N0SRV").unwrap().pem);
    let (c, _) = meet(&client, &server, Some("W1AW"));
    assert!(refusal(c).contains("wanted W1AW"));
}

// Tests [@ANCHOR: ham_clear_tls_trust]
// Tests [@ANCHOR: ham_clear_tls_identity]
// Tests [@ANCHOR: ham_clear_tls_error_from_io]
#[test]
fn the_built_in_root_loads_and_refuses_a_foreign_chain() {
    let ca = Ca::new().unwrap();
    let pem = ca.member("N0CLI").unwrap().pem;
    let client = Endpoint::new(
        Identity::from_pem(pem.as_bytes()).unwrap(),
        Trust::hams().unwrap(),
    );
    let (c, _) = meet(
        &client,
        &station(&ca, &ca.station("N0SRV").unwrap().pem),
        None,
    );
    assert!(refusal(c).contains("refused"));
    assert!(Identity::from_pem(b"nothing here").is_err());
}

/// The `openssl` program, when it knows the RFC 9150 suites (3.4 and later); otherwise the test says so and passes.
fn openssl_has_suites() -> bool {
    let out = Command::new("openssl")
        .args([
            "ciphers",
            "-s",
            "-tls1_3",
            "-ciphersuites",
            "TLS_SHA256_SHA256",
            "NULL@SECLEVEL=0",
        ])
        .output();
    let ok = out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("TLS_SHA256_SHA256"));
    if !ok {
        eprintln!("SKIPPED: this openssl has no RFC 9150 suites");
    }
    ok
}

struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct OpensslFiles {
    dir: std::path::PathBuf,
    args: Vec<String>,
}

/// Write the chain, key and root where `openssl` can read them.
fn openssl_files(name: &str, ca: &Ca, pem: &str, suite: &str) -> OpensslFiles {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{suite}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("me.pem"), pem).unwrap();
    std::fs::write(dir.join("root.pem"), ca.root_pem()).unwrap();
    let at = |f: &str| dir.join(f).display().to_string();
    let args = [
        "-tls1_3",
        "-ciphersuites",
        suite,
        "-cipher",
        "NULL@SECLEVEL=0",
        "-cert",
        &at("me.pem"),
        "-cert_chain",
        &at("me.pem"),
        "-key",
        &at("me.pem"),
        "-CAfile",
        &at("root.pem"),
        "-verify_return_error",
        "-quiet",
    ]
    .map(String::from)
    .to_vec();
    OpensslFiles { dir, args }
}

const SUITES: [(&str, u16); 2] = [("TLS_SHA256_SHA256", 0xC0B4), ("TLS_SHA384_SHA384", 0xC0B5)];

// Tests [@ANCHOR: ham_clear_tls_suites]
// Tests [@ANCHOR: ham_clear_tls_expand]
// Tests [@ANCHOR: ham_clear_tls_handle]
// Tests [@ANCHOR: ham_clear_tls_take]
// Tests [@ANCHOR: ham_clear_tls_expand_label]
// Tests [@ANCHOR: ham_clear_tls_build_suite]
// Tests [@ANCHOR: ham_clear_tls_suite_number]
#[test]
fn openssl_calls_us() {
    if !openssl_has_suites() {
        return;
    }
    let ca = Ca::new().unwrap();
    let server = station(&ca, &ca.station("N0SRV").unwrap().pem);
    for (suite, number) in SUITES {
        let files = openssl_files("client", &ca, &ca.member("N0SSL").unwrap().pem, suite);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut child = Kill(
            Command::new("openssl")
                .args([
                    "s_client",
                    "-connect",
                    &listener.local_addr().unwrap().to_string(),
                ])
                .args(&files.args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let tcp = listener.accept().unwrap().0;
        tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut link = server.accept(tcp).unwrap();
        assert_eq!((link.peer_callsign(), link.suite()), ("N0SSL", number));
        child
            .0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"from openssl\n")
            .unwrap();
        let mut got = [0; 13];
        link.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"from openssl\n");
        link.write_all(b"from rust\n").unwrap();
        let mut line = String::new();
        BufReader::new(child.0.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line, "from rust\n");
        std::fs::remove_dir_all(files.dir).unwrap();
    }
}

#[test]
fn we_call_openssl() {
    if !openssl_has_suites() {
        return;
    }
    let ca = Ca::new().unwrap();
    let client = station(&ca, &ca.member("N0CLI").unwrap().pem);
    for (suite, number) in SUITES {
        let files = openssl_files("server", &ca, &ca.station("N0SSL").unwrap().pem, suite);
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut child = Kill(
            Command::new("openssl")
                .args([
                    "s_server",
                    "-accept",
                    &format!("127.0.0.1:{port}"),
                    "-Verify",
                    "4",
                    "-naccept",
                    "1",
                ])
                .args(&files.args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let tcp = (0..100)
            .find_map(|_| {
                thread::sleep(Duration::from_millis(50));
                TcpStream::connect(("127.0.0.1", port)).ok()
            })
            .unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut link = client.connect(tcp, Some("N0SSL")).unwrap();
        assert_eq!(link.suite(), number);
        link.write_all(b"from rust\n").unwrap();
        let mut line = String::new();
        BufReader::new(child.0.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line, "from rust\n");
        child
            .0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"from openssl\n")
            .unwrap();
        let mut got = [0; 13];
        link.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"from openssl\n");
        std::fs::remove_dir_all(files.dir).unwrap();
    }
}

// Tests [@ANCHOR: ham_clear_tls_identity_file]
// Tests [@ANCHOR: ham_clear_tls_get_ref]
// Tests [@ANCHOR: ham_clear_tls_stream_flush]
#[test]
fn a_certificate_loads_from_its_file_and_a_closed_link_ends_cleanly() {
    let ca = Ca::new().unwrap();
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("identity-file.pem");
    std::fs::write(&path, ca.member("N0CLI").unwrap().pem).unwrap();
    let client = Endpoint::new(
        Identity::from_pem_file(&path).unwrap(),
        Trust::with_root_pem(ca.root_pem().as_bytes()).unwrap(),
    );
    std::fs::remove_file(&path).unwrap();
    assert!(Identity::from_pem_file(&path).is_err());
    let (c, s) = meet(
        &client,
        &station(&ca, &ca.station("N0SRV").unwrap().pem),
        None,
    );
    let (mut c, mut s) = (c.unwrap(), s.unwrap());
    assert_eq!(
        s.get_ref().peer_addr().unwrap(),
        c.get_ref().local_addr().unwrap()
    );
    c.write_all(b"73").unwrap();
    c.flush().unwrap();
    c.close().unwrap();
    let mut all = Vec::new();
    s.read_to_end(&mut all).unwrap();
    assert_eq!(all, b"73");
}

// An encrypting suite is never agreed to.
#[test]
fn an_encrypting_peer_gets_no_connection() {
    let ca = Ca::new().unwrap();
    let server = station(&ca, &ca.station("N0SRV").unwrap().pem);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let child = Command::new("openssl")
        .args([
            "s_client",
            "-tls1_3",
            "-ciphersuites",
            "TLS_AES_256_GCM_SHA384",
            "-connect",
            &address,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(child) = child else {
        eprintln!("SKIPPED: no openssl program");
        return;
    };
    let _child = Kill(child);
    let tcp = listener.accept().unwrap().0;
    tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    assert!(refusal(server.accept(tcp)).contains("incompatible"));
}
