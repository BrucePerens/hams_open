#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The callsign rule on the RF leg (HAM-0008 section 9): both peers present a callsign-carrying certificate; a listener certificate, a
//! callsign-less one or none is refused inside the handshake, before any application byte.
use ham_proxy::callsign_cert::{
    ham_acceptor_mutual, policies, require_callsign_cert, station_connector, Station,
};
use ham_proxy::dane::connect_ham_server_station;
use ham_proxy::require_integrity_only;
use openssl::hash::{hash, MessageDigest};
use openssl::ssl::{SslAcceptor, SslConnector};
use openssl::x509::X509;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

use crate::common;
use common::{make_ca, make_leaf, make_leaf_eku, make_server_only_ca, LICENSED, LISTENER, STATION};

/// Scratch directory removed when dropped.
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// temp-dir-helper: the returned Scratch removes the directory when dropped
fn scratch(n: &str) -> Scratch {
    let d = std::env::temp_dir().join(format!("ham_proxy_cs_{n}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    Scratch(d)
}

fn cert(p: &Path) -> X509 {
    X509::from_pem(&std::fs::read(p).unwrap()).unwrap()
}

/// Serves each connection: after the handshake reads one line and answers "ok"; reports `Ok(line)` or the handshake error text.
fn serve(acc: SslAcceptor) -> (u16, mpsc::Receiver<Result<String, String>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for s in l.incoming().flatten() {
            match acc.accept(s) {
                Ok(mut t) => {
                    let mut b = [0u8; 64];
                    let n = t.read(&mut b).unwrap_or(0);
                    let _ = t.write_all(b"ok");
                    let _ = tx.send(Ok(String::from_utf8_lossy(&b[..n]).to_string()));
                }
                Err(e) => {
                    let _ = tx.send(Err(format!("{e:?}")));
                }
            }
        }
    });
    (port, rx)
}

/// One request through `conn`; `Some(answer)` only if the whole exchange worked.
fn ask(port: u16, conn: &SslConnector) -> Option<String> {
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut s = conn.connect("localhost", tcp).ok()?;
    require_integrity_only(&s).ok()?;
    s.write_all(b"GET /\r\n\r\n").ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    (!out.is_empty()).then_some(out)
}

#[test]
fn policies_and_callsign_are_read_from_the_certificate() {
    // Tests [@ANCHOR: ham_proxy_cert_policies]
    // Tests [@ANCHOR: ham_proxy_require_callsign_cert]
    // Tests [@ANCHOR: ham_proxy_cert_tlv]
    // Tests [@ANCHOR: ham_proxy_cert_oid_text]
    // Tests [@ANCHOR: ham_proxy_station_load]
    let d = scratch("read");
    let ca = make_ca(&d.0);
    let st = make_leaf(&d.0, &ca, "st", Some(STATION), Some("w1aw"));
    assert_eq!(policies(&cert(&st.0)), vec![STATION]);
    assert_eq!(require_callsign_cert(&cert(&st.0)).unwrap(), "W1AW");
    let mem = make_leaf(&d.0, &ca, "mem", Some(LICENSED), Some("KH6/K6BP"));
    assert_eq!(require_callsign_cert(&cert(&mem.0)).unwrap(), "KH6/K6BP");
    for (name, policy, call) in [
        ("swl", Some(LISTENER), None),
        ("swl_call", Some(LISTENER), Some("W1AW")),
        ("nocall", Some(STATION), None),
        ("nopolicy", None, Some("W1AW")),
        ("shape", Some(STATION), Some("not a call")),
        ("digits", Some(STATION), Some("12345")),
    ] {
        let c = make_leaf(&d.0, &ca, name, policy, call);
        assert!(require_callsign_cert(&cert(&c.0)).is_err(), "{name}");
    }
    assert!(Station::load(&make_leaf(&d.0, &ca, "bad", Some(LISTENER), None).0, &st.1).is_err());
}

#[test]
fn two_callsign_certificates_complete_the_handshake() {
    // Tests [@ANCHOR: ham_proxy_ham_acceptor_mutual]
    // Tests [@ANCHOR: ham_proxy_station_connector]
    // Tests [@ANCHOR: ham_proxy_station]
    // Tests [@ANCHOR: ham_proxy_cert_enforce]
    // Tests [@ANCHOR: ham_proxy_station_present]
    let d = scratch("ok");
    let ca = make_ca(&d.0);
    let srv = make_leaf(&d.0, &ca, "srv", Some(STATION), Some("W1GW"));
    let cli = make_leaf(&d.0, &ca, "cli", Some(STATION), Some("W1NODE"));
    let (port, rx) = serve(ham_acceptor_mutual(&srv.0, &srv.1, &ca.0).unwrap());
    let station = Station::load(&cli.0, &cli.1).unwrap();
    let conn = station_connector(&ca.0, &station).unwrap();
    assert_eq!(ask(port, &conn).as_deref(), Some("ok"));
    assert_eq!(rx.recv().unwrap().unwrap(), "GET /\r\n\r\n");
}

#[test]
fn station_certificates_under_a_server_only_ca_complete_the_handshake_in_both_directions() {
    // Tests [@ANCHOR: ham_proxy_cert_enforce]
    // The relay operating CA that issues station certificates has EKU serverAuth only, so a client-purpose chain check
    // refuses it; the callsign and policy rule, not the EKU of the CA, decide on the RF leg.
    let d = scratch("srvonly");
    let ca = make_server_only_ca(&d.0);
    let srv = make_leaf(&d.0, &ca, "srv", Some(STATION), Some("W1GW"));
    let cli = make_leaf(&d.0, &ca, "cli", Some(STATION), Some("W1NODE"));
    let (port, rx) = serve(ham_acceptor_mutual(&srv.0, &srv.1, &ca.0).unwrap());
    let station = Station::load(&cli.0, &cli.1).unwrap();
    let conn = station_connector(&ca.0, &station).unwrap();
    assert_eq!(ask(port, &conn).as_deref(), Some("ok"));
    assert_eq!(rx.recv().unwrap().unwrap(), "GET /\r\n\r\n");
}

/// One handshake: the gateway serves `srv`, the node presents `cli` and trusts `ca`; the server's reply when it completes.
fn handshake(
    ca: &(PathBuf, PathBuf),
    srv: &(PathBuf, PathBuf),
    cli: &(PathBuf, PathBuf),
) -> Option<String> {
    let (port, _rx) = serve(ham_acceptor_mutual(&srv.0, &srv.1, &ca.0).unwrap());
    let station = Station::load(&cli.0, &cli.1).unwrap();
    ask(port, &station_connector(&ca.0, &station).unwrap())
}

#[test]
fn each_real_certificate_usage_completes_its_leg() {
    // Tests [@ANCHOR: ham_proxy_cert_enforce]
    // Tests [@ANCHOR: ham_proxy_cert_extension_value]
    // Tests [@ANCHOR: ham_proxy_cert_client_usage]
    // Station certificates carry serverAuth only (relay issuing CA), member identity certificates clientAuth only.
    let d = scratch("usage_ok");
    let ca = make_server_only_ca(&d.0);
    let srv = make_leaf_eku(&d.0, &ca, "srv", Some(STATION), Some("W1GW"), "serverAuth");
    let node = make_leaf_eku(
        &d.0,
        &ca,
        "node",
        Some(STATION),
        Some("W1NODE"),
        "serverAuth",
    );
    let member = make_leaf_eku(
        &d.0,
        &ca,
        "member",
        Some(LICENSED),
        Some("W1HAM"),
        "clientAuth",
    );
    assert_eq!(
        handshake(&ca, &srv, &node).as_deref(),
        Some("ok"),
        "station node"
    );
    assert_eq!(
        handshake(&ca, &srv, &member).as_deref(),
        Some("ok"),
        "member identity"
    );
}

#[test]
fn a_certificate_with_the_wrong_usage_is_refused_on_each_leg() {
    // Tests [@ANCHOR: ham_proxy_cert_enforce]
    // Tests [@ANCHOR: ham_proxy_cert_extension_value]
    // Tests [@ANCHOR: ham_proxy_cert_client_usage]
    let d = scratch("usage_bad");
    let ca = make_ca(&d.0);
    let srv = make_leaf_eku(&d.0, &ca, "srv", Some(STATION), Some("W1GW"), "serverAuth");
    let node = make_leaf_eku(
        &d.0,
        &ca,
        "node",
        Some(STATION),
        Some("W1NODE"),
        "serverAuth",
    );
    // Client leg: a client-side certificate whose usage is neither serverAuth nor clientAuth.
    let signer = make_leaf_eku(
        &d.0,
        &ca,
        "signer",
        Some(STATION),
        Some("W1SIGN"),
        "codeSigning",
    );
    assert_eq!(handshake(&ca, &srv, &node).as_deref(), Some("ok"));
    assert_eq!(handshake(&ca, &srv, &signer), None, "client leg");
    // Server leg: a member identity certificate (clientAuth only) must not serve as a server certificate.
    let member_srv = make_leaf_eku(
        &d.0,
        &ca,
        "msrv",
        Some(LICENSED),
        Some("W1HAM"),
        "clientAuth",
    );
    assert_eq!(handshake(&ca, &member_srv, &node), None, "server leg");
}

#[test]
fn the_server_refuses_a_listener_or_callsign_less_or_missing_client_certificate_before_any_request()
{
    let d = scratch("srvside");
    let ca = make_ca(&d.0);
    let srv = make_leaf(&d.0, &ca, "srv", Some(STATION), Some("W1GW"));
    let (port, rx) = serve(ham_acceptor_mutual(&srv.0, &srv.1, &ca.0).unwrap());
    for (name, policy, call) in [
        ("swl", Some(LISTENER), None),
        ("swl_call", Some(LISTENER), Some("W1AW")),
        ("nocall", Some(STATION), None),
        ("nopolicy", None, Some("W1AW")),
    ] {
        let c = make_leaf(&d.0, &ca, name, policy, call);
        // Present the certificate without Station::load (which would refuse it first): a hand-built connector.
        let mut b = SslConnector::builder(openssl::ssl::SslMethod::tls_client()).unwrap();
        b.set_min_proto_version(Some(openssl::ssl::SslVersion::TLS1_2))
            .unwrap();
        b.set_cipher_list("NULL-SHA256:@SECLEVEL=0").unwrap();
        b.set_ciphersuites("TLS_SHA256_SHA256:TLS_SHA384_SHA384")
            .unwrap();
        b.set_ca_file(&ca.0).unwrap();
        b.set_certificate_chain_file(&c.0).unwrap();
        b.set_private_key_file(&c.1, openssl::ssl::SslFiletype::PEM)
            .unwrap();
        assert_eq!(ask(port, &b.build()), None, "{name}");
        let seen = rx.recv().unwrap();
        assert!(
            seen.is_err(),
            "{name}: the server handshake must fail, got {seen:?}"
        );
    }
    // no client certificate at all
    let mut b = SslConnector::builder(openssl::ssl::SslMethod::tls_client()).unwrap();
    b.set_min_proto_version(Some(openssl::ssl::SslVersion::TLS1_2))
        .unwrap();
    b.set_cipher_list("NULL-SHA256:@SECLEVEL=0").unwrap();
    b.set_ciphersuites("TLS_SHA256_SHA256:TLS_SHA384_SHA384")
        .unwrap();
    b.set_ca_file(&ca.0).unwrap();
    assert_eq!(ask(port, &b.build()), None);
    assert!(rx.recv().unwrap().is_err());
}

#[test]
fn the_client_refuses_a_listener_or_callsign_less_server_certificate() {
    let d = scratch("clientside");
    let ca = make_ca(&d.0);
    let cli = make_leaf(&d.0, &ca, "cli", Some(STATION), Some("W1NODE"));
    let station = Station::load(&cli.0, &cli.1).unwrap();
    let conn = station_connector(&ca.0, &station).unwrap();
    for (name, policy, call) in [
        ("swl", Some(LISTENER), None),
        ("swl_call", Some(LISTENER), Some("W1AW")),
        ("nocall", Some(STATION), None),
    ] {
        let srv = make_leaf(&d.0, &ca, name, policy, call);
        // A plain acceptor (no client certificate asked) so only the client's refusal can end the exchange.
        let (port, rx) = serve(ham_proxy::ham_acceptor(&srv.0, &srv.1).unwrap());
        let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        assert!(conn.connect("localhost", tcp).is_err(), "{name}");
        // the server never receives a request line
        assert!(
            !matches!(rx.recv().unwrap(), Ok(l) if !l.is_empty()),
            "{name}"
        );
    }
}

/// Stub DNS answering one TLSA query with a DANE-EE SHA-256 record pinning `cert`.
fn tlsa_for(cert: &X509) -> String {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = s.local_addr().unwrap().to_string();
    let digest = hash(MessageDigest::sha256(), &cert.to_der().unwrap())
        .unwrap()
        .to_vec();
    thread::spawn(move || {
        let mut buf = [0u8; 512];
        let Ok((n, from)) = s.recv_from(&mut buf) else {
            return;
        };
        let mut r = buf[..n].to_vec();
        r[2] = 0x81;
        r[3] = 0xA0;
        r[6..8].copy_from_slice(&1u16.to_be_bytes());
        r.extend_from_slice(&[0xC0, 0x0C, 0, 52, 0, 1, 0, 0, 0, 60]);
        r.extend_from_slice(&((digest.len() + 3) as u16).to_be_bytes());
        r.extend_from_slice(&[3, 0, 1]);
        r.extend_from_slice(&digest);
        s.send_to(&r, from).unwrap();
    });
    addr
}

#[test]
fn a_pinned_ham_server_must_also_carry_a_callsign() {
    // Tests [@ANCHOR: ham_proxy_connect_ham_server_station]
    // Tests [@ANCHOR: ham_proxy_dane_builder]
    // Tests [@ANCHOR: ham_proxy_dane_pinned]
    let d = scratch("dane");
    let ca = make_ca(&d.0);
    let cli = make_leaf(&d.0, &ca, "cli", Some(STATION), Some("W1NODE"));
    let station = Station::load(&cli.0, &cli.1).unwrap();
    for (name, policy, call, accepted) in [
        ("good", Some(STATION), Some("W1HAM"), true),
        ("swl", Some(LISTENER), None, false),
        ("nocall", Some(STATION), None, false),
    ] {
        let srv = make_leaf(&d.0, &ca, name, policy, call);
        // A server that wants no client certificate: the refusal must come from the client's check.
        let (port, _rx) = serve(ham_proxy::ham_acceptor(&srv.0, &srv.1).unwrap());
        let resolver = tlsa_for(&cert(&srv.0));
        let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let r = connect_ham_server_station(tcp, "localhost", port, &resolver, &station);
        assert_eq!(r.is_ok(), accepted, "{name}");
    }
}

/// The vectors both copies of the ham-only callsign rule are held to: (name, policy .2.N, callsign, admitted).
/// The same table is in hams_com `daemons/hams_local_relay/src/member_identity_tests.rs`
/// (`the_callsign_rule_vectors_match_the_proxy`); keep the two identical. Only the licensed profile is listed: this check also
/// admits a station (.2.1) certificate, the relay check is for member identities.
const HAM_ONLY_VECTORS: [(&str, Option<u8>, Option<&str>, bool); 8] = [
    ("licensed", Some(2), Some("K6BP"), true),
    ("listener", Some(3), None, false),
    ("listener_with_call", Some(3), Some("K6BP"), false),
    ("licensed_no_call", Some(2), None, false),
    ("no_policy", None, Some("K6BP"), false),
    ("not_a_call", Some(2), Some("not a call"), false),
    ("digits_only", Some(2), Some("12345"), false),
    ("letters_only", Some(2), Some("ABCDE"), false),
];

#[test]
fn the_callsign_rule_vectors_match_the_relay() {
    // Tests [@ANCHOR: ham_proxy_require_callsign_cert]
    let d = scratch("vectors");
    let ca = make_ca(&d.0);
    for (name, policy, call, admitted) in HAM_ONLY_VECTORS {
        let oid = policy.map(|n| format!("1.3.6.1.4.1.66926.2.{n}"));
        let c = make_leaf(&d.0, &ca, name, oid.as_deref(), call);
        assert_eq!(
            require_callsign_cert(&cert(&c.0)).is_ok(),
            admitted,
            "{name}"
        );
    }
}
