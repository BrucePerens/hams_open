#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A router reads the X.509 facts of a hub-issued router certificate and decides with `hub_cert` (HAM-0026 section 4). Certificates are
//! made with the openssl tool in a scratch directory: a root, a hub certificate (policy .2.5, hub-callsign extension) and router
//! certificates signed by the hub certificate's key.
use hams_net_bcast::certs::*;
use hams_net_bcast::hub_cert::Refusal;
use hams_net_bcast::routing::*;
use hams_net_bcast::*;
use openssl::x509::X509;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(d: &Path, args: &[&str]) {
    let o = Command::new("openssl")
        .current_dir(d)
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// `name.pem` / `name.key`: a P-256 certificate with callsign `call`, signed by `issuer` (or self-signed when `issuer` is empty), with
/// `ext` as extension lines.
fn make(d: &Path, name: &str, call: &str, issuer: &str, serial: u32, ext: &str) {
    make_days(d, name, call, issuer, serial, ext, "90")
}
fn make_days(d: &Path, name: &str, call: &str, issuer: &str, serial: u32, ext: &str, days: &str) {
    std::fs::write(
        d.join(format!("{name}.cnf")),
        format!("oid_section=oids\n[oids]\ncallsign=1.3.6.1.4.1.66926.1.1\n[req]\ndistinguished_name=dn\nprompt=no\n[dn]\ncallsign={call}\nCN={name}\n[x]\n{ext}\n"),
    )
    .unwrap();
    let key = format!("{name}.key");
    let csr = format!("{name}.csr");
    let cnf = format!("{name}.cnf");
    run(
        d,
        &[
            "req",
            "-new",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-nodes",
            "-config",
            &cnf,
            "-keyout",
            &key,
            "-out",
            &csr,
        ],
    );
    let pem = format!("{name}.pem");
    let sn = serial.to_string();
    if issuer.is_empty() {
        run(
            d,
            &[
                "x509",
                "-req",
                "-in",
                &csr,
                "-signkey",
                &key,
                "-days",
                "3650",
                "-set_serial",
                &sn,
                "-extfile",
                &cnf,
                "-extensions",
                "x",
                "-out",
                &pem,
            ],
        );
    } else {
        run(
            d,
            &[
                "x509",
                "-req",
                "-in",
                &csr,
                "-CA",
                &format!("{issuer}.pem"),
                "-CAkey",
                &format!("{issuer}.key"),
                "-days",
                days,
                "-set_serial",
                &sn,
                "-extfile",
                &cnf,
                "-extensions",
                "x",
                "-out",
                &pem,
            ],
        );
    }
}

fn der(d: &Path, name: &str) -> Vec<u8> {
    X509::from_pem(&std::fs::read(d.join(format!("{name}.pem"))).unwrap())
        .unwrap()
        .to_der()
        .unwrap()
}

fn hub_ext(call: &str) -> String {
    format!("1.3.6.1.4.1.66926.1.7=ASN1:UTF8String:{call}")
}

struct World {
    _s: Scratch,
    d: PathBuf,
    store: CertStore,
    list: HubList,
    grants: Grants,
    member: Prefix,
}

/// A root, hubs K6BP and N0CALL with hub certificates, K6BP's router certificate `r` for KJ6NEW, and N0CALL's `r_other`.
fn world(n: &str) -> World {
    // temp-dir-helper: the Scratch made below removes the directory when dropped
    let d = std::env::temp_dir().join(format!(
        "hams_net_bcast_hubrouter_{n}_{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    let s = Scratch(d.clone());
    make(
        &d,
        "root",
        "ROOT",
        "",
        1,
        "basicConstraints=critical,CA:TRUE",
    );
    for (name, call, sn) in [("hub", "K6BP", 2), ("hub2", "N0CALL", 3)] {
        make(
            &d,
            name,
            call,
            "root",
            sn,
            &format!(
                "basicConstraints=CA:FALSE\ncertificatePolicies=1.3.6.1.4.1.66926.2.5\n{}",
                hub_ext(call)
            ),
        );
    }
    make(
        &d,
        "r",
        "KJ6NEW",
        "hub",
        0x0abc,
        &format!(
            "basicConstraints=CA:FALSE\ncertificatePolicies=1.3.6.1.4.1.66926.2.1\n{}",
            hub_ext("K6BP")
        ),
    );
    make(
        &d,
        "r_other",
        "KJ6NEW",
        "hub2",
        0x0abd,
        &format!(
            "basicConstraints=CA:FALSE\ncertificatePolicies=1.3.6.1.4.1.66926.2.1\n{}",
            hub_ext("N0CALL")
        ),
    );
    let store = CertStore::new(&std::fs::read(d.join("root.pem")).unwrap(), b"", b"", &[]).unwrap();
    let member = Prefix::parse("2001:db8:ab00:4010::/60").unwrap();
    let mut grants = Grants::default();
    grants.hub.entry("K6BP".into()).or_default().insert(member);
    let list = parse_hub_list(
        b"hamlink-hubs 1\nhub K6BP 2001:db8:ab00:4000::/56\nhub N0CALL 2001:db8:ab00:5000::/56\n",
    )
    .unwrap();
    World {
        _s: s,
        d,
        store,
        list,
        grants,
        member,
    }
}

/// A message of the hub at `t` (only `pub_call` and `issued_at` matter here).
fn hub_msg(hub: &str, t: u64) -> Message {
    Message {
        channel: channel_id(hub, "hamlink-route"),
        namespace: hub.into(),
        name: "hamlink-route".into(),
        seq: 1,
        issued_at: t,
        pub_call: hub.into(),
        file_sha256: sha256(b""),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: [0; 32],
        payload: vec![],
        signature: vec![],
        chain: vec![],
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

impl World {
    fn judge(
        &self,
        router: &str,
        hub: &str,
        attached: &str,
        revoked: Option<&[u8]>,
        msgs: &[Message],
        clock: Option<u64>,
    ) -> Result<(), Refusal> {
        self.store.accept_hub_router(
            &der(&self.d, router),
            &der(&self.d, hub),
            &HubAdmission {
                attached_hub: attached,
                list: &self.list,
                grants: &self.grants,
                member: self.member,
                hub_revoked: revoked,
                messages: msgs,
                now: clock,
            },
        )
    }
}

// Tests [@ANCHOR: hams_net_certs_accept_hub_router]
// Tests [@ANCHOR: hams_net_certs_admission]
// Tests [@ANCHOR: hams_net_certs_hub_callsign]
// Tests [@ANCHOR: hams_net_certs_has_policy]
// Tests [@ANCHOR: hams_net_certs_extension]
// Tests [@ANCHOR: hams_net_certs_tlv]
// Tests [@ANCHOR: hams_net_certs_oid_text]
// Tests [@ANCHOR: hams_net_certs_hex_serial]
#[test]
fn a_router_accepts_a_certificate_of_its_own_hub_and_refuses_one_from_another_hub() {
    let w = world("accept");
    let t = now();
    assert_eq!(w.judge("r", "hub", "K6BP", None, &[], Some(t)), Ok(()));
    // the same certificate seen by a router attached to another hub
    assert_eq!(
        w.judge("r", "hub", "N0CALL", None, &[], Some(t)),
        Err(Refusal::NotAttached)
    );
    // N0CALL's certificate for a router attached to K6BP
    assert_eq!(
        w.judge("r_other", "hub2", "K6BP", None, &[], Some(t)),
        Err(Refusal::NotAttached)
    );
    // the router certificate presented with the other hub's hub certificate: it does not verify under that key
    assert!(w.judge("r", "hub2", "K6BP", None, &[], Some(t)).is_err());
    // a hub certificate without the issuing policy (a plain router certificate in its place)
    assert_eq!(
        w.judge("r", "r", "K6BP", None, &[], Some(t)),
        Err(Refusal::HubMayNotIssue)
    );
}

// Tests [@ANCHOR: hams_net_certs_accept_hub_router]
#[test]
fn a_serial_on_the_hubs_revocation_list_is_refused_and_no_list_accepts() {
    let w = world("revoked");
    let t = now();
    // serial 0x0abc: the lower-case hex the list carries
    let listed: &[u8] = b"hamlink-hub-revoked 1\nrevoked 0abc\n";
    assert_eq!(
        w.judge("r", "hub", "K6BP", Some(listed), &[], Some(t)),
        Err(Refusal::RouterRevoked)
    );
    let other: &[u8] = b"hamlink-hub-revoked 1\nrevoked 0abd\n";
    assert_eq!(
        w.judge("r", "hub", "K6BP", Some(other), &[], Some(t)),
        Ok(())
    );
    // no list held, or one that does not parse: not revoked
    assert_eq!(w.judge("r", "hub", "K6BP", None, &[], Some(t)), Ok(()));
    assert_eq!(
        w.judge("r", "hub", "K6BP", Some(b"junk"), &[], Some(t)),
        Ok(())
    );
}

// Tests [@ANCHOR: hams_net_certs_accept_hub_router]
#[test]
fn an_expired_certificate_is_refused() {
    let w = world("expired");
    let after = now() + 91 * 86_400;
    assert_eq!(
        w.judge("r", "hub", "K6BP", None, &[], Some(after)),
        Err(Refusal::NotValidAtHubTime)
    );
}

// Tests [@ANCHOR: hams_net_certs_accept_hub_router]
#[test]
fn a_router_with_no_clock_judges_validity_by_the_hubs_latest_message() {
    let w = world("clockless");
    let t = now();
    // the hub's messages say it is now: valid
    assert_eq!(
        w.judge(
            "r",
            "hub",
            "K6BP",
            None,
            &[hub_msg("K6BP", t - 5), hub_msg("K6BP", t)],
            None
        ),
        Ok(())
    );
    // the hub's latest message is past the 90 days: expired, however old an earlier message is; another hub's time is not used
    assert_eq!(
        w.judge(
            "r",
            "hub",
            "K6BP",
            None,
            &[hub_msg("K6BP", t), hub_msg("K6BP", t + 91 * 86_400)],
            None
        ),
        Err(Refusal::NotValidAtHubTime)
    );
    assert_eq!(
        w.judge("r", "hub", "K6BP", None, &[hub_msg("N0CALL", t)], None),
        Err(Refusal::NotValidAtHubTime)
    );
    // a router with a clock stuck at 1970 would refuse; the hub's time is what the clockless router uses
    assert_eq!(
        w.judge("r", "hub", "K6BP", None, &[], Some(0)),
        Err(Refusal::NotValidAtHubTime)
    );
}

struct NoRoutes;
impl hams_net_bcast::lsdb::Installer for NoRoutes {
    fn install(&mut self, _: &hams_net_bcast::lsdb::Route) -> Result<(), String> {
        Ok(())
    }
    fn remove(&mut self, _: &Prefix) -> Result<(), String> {
        Ok(())
    }
}

fn test_key() -> p256::ecdsa::SigningKey {
    p256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap()
}

fn any_signer(_: &Message) -> Option<Signer> {
    Some(Signer {
        serial: vec![1],
        not_before: 0,
        not_after: u64::MAX,
        public_key: test_key()
            .verifying_key()
            .to_sec1_point(false)
            .as_bytes()
            .to_vec(),
        callsign: String::new(),
    })
}

/// A signed message of the hub's channel `name` (the signer is the test key, which `any_signer` accepts).
fn channel_msg(hub: &str, name: &str, file: &[u8]) -> Message {
    use p256::ecdsa::signature::Signer as _;
    let mut m = Message {
        channel: channel_id(hub, name),
        namespace: hub.into(),
        name: name.into(),
        seq: 1,
        issued_at: now(),
        pub_call: hub.into(),
        file_sha256: sha256(file),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: [9; 32],
        payload: file.to_vec(),
        signature: vec![],
        chain: vec![],
    };
    let sig: p256::ecdsa::Signature = test_key().sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

/// A fresh router (hub N0CALL's) attached to `attached` that holds K6BP's grant list (KJ6NEW's /60) and, when given, its revocation
/// list, meets a neighbour KJ6NEW that presents `chain`. True when the neighbour is admitted (the router greets it).
fn admits(w: &World, attached: &str, revoked: Option<&str>, chain: Vec<Vec<u8>>) -> bool {
    admits_as(w, "KJ6NEW", "", attached, revoked, chain)
}
fn admits_as(
    w: &World,
    nbr: &str,
    more_grants: &str,
    attached: &str,
    revoked: Option<&str>,
    chain: Vec<Vec<u8>>,
) -> bool {
    use hams_net_bcast::daemon::*;
    use hams_net_bcast::router::Router;
    let (sr, sp) = (
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
    );
    sp.set_read_timeout(Some(std::time::Duration::from_millis(300)))
        .unwrap();
    let (ar, ap) = (sr.local_addr().unwrap(), sp.local_addr().unwrap());
    let router = Router::new("N0CALL", w.list.clone(), NoRoutes);
    let mut d = Daemon::new(
        "N0CALL",
        sr,
        vec![Neighbour {
            call: nbr.into(),
            addr: ap,
        }],
        router,
        Box::new(any_signer),
        Box::new(|_, _| None),
        0,
    )
    .unwrap();
    let t = now();
    let grants = format!(
        "hamlink-grants 1\ngrant KJ6NEW {} 1\n{more_grants}",
        w.member
    );
    let mut pushes = vec![channel_msg("K6BP", "hamlink-grants", grants.as_bytes())];
    if let Some(r) = revoked {
        pushes.push(channel_msg("K6BP", "hamlink-hub-revoked", r.as_bytes()));
    }
    for m in pushes {
        d.router().handle(
            hams_net_bcast::flood::LOCAL,
            hams_net_bcast::flood::Wire::Push(m),
            &any_signer,
            &|_, _| None,
            t,
        );
    }
    let root = std::fs::read(w.d.join("root.pem")).unwrap();
    let store = std::rc::Rc::new(CertStore::new(&root, b"", b"", &[]).unwrap());
    let (s, hub) = (store.clone(), attached.to_string());
    // the router has no clock: the hub's time comes from its messages
    assert_eq!(
        d.router().hub_revoked_file("K6BP").is_some(),
        revoked.is_some()
    );
    d.require_admission(
        &[0],
        Box::new(move |r, p, c| r.admit_hub_issued(&s, p, c, &hub, None).is_ok()),
    );
    // what the greeting at start-up put on the wire is not the admission
    let mut buf = [0u8; 2048];
    while sp.recv_from(&mut buf).is_ok() {}
    let frame =
        hams_net_bcast::flood::encode_frame(nbr, &hams_net_bcast::flood::Wire::Cert { chain });
    sp.send_to(&frame, ar).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    d.step(1).unwrap();
    sp.recv_from(&mut buf).is_ok()
}

// Tests [@ANCHOR: hams_net_router_admit_hub_issued]
// Tests [@ANCHOR: hams_net_router_hub_revoked_file]
// Tests [@ANCHOR: hams_net_daemon_require_admission]
// Tests [@ANCHOR: hams_net_daemon_admit]
// Tests [@ANCHOR: hams_net_daemon_present]
// Tests [@ANCHOR: hams_net_flood_hub_revoked_channel]
// Tests [@ANCHOR: hams_net_certs_cert_callsign]
#[test]
fn a_fresh_router_admits_a_peer_of_its_own_hub_refuses_another_hubs_and_a_revoked_one() {
    let w = world("admit");
    let own = vec![der(&w.d, "r"), der(&w.d, "hub")];
    assert!(admits(&w, "K6BP", None, own.clone()));
    // the router is attached to N0CALL; the certificate names K6BP
    assert!(!admits(&w, "N0CALL", None, own.clone()));
    // a certificate N0CALL issued, shown to a router attached to K6BP
    assert!(!admits(
        &w,
        "K6BP",
        None,
        vec![der(&w.d, "r_other"), der(&w.d, "hub2")]
    ));
    // revoked on the hub's channel (serial 0x0abc) and not
    assert!(!admits(
        &w,
        "K6BP",
        Some("hamlink-hub-revoked 1\nrevoked 0abc\n"),
        own.clone()
    ));
    assert!(admits(
        &w,
        "K6BP",
        Some("hamlink-hub-revoked 1\nrevoked 0abd\n"),
        own.clone()
    ));
    // a chain without the hub certificate
    assert!(!admits(&w, "K6BP", None, vec![der(&w.d, "r")]));
}

// Tests [@ANCHOR: hams_net_flood_encode_frame]
// Tests [@ANCHOR: hams_net_flood_decode_frame]
#[test]
fn a_cert_frame_round_trips() {
    let f = hams_net_bcast::flood::Wire::Cert {
        chain: vec![vec![1, 2, 3], vec![4; 300]],
    };
    let b = hams_net_bcast::flood::encode_frame("K6BP", &f);
    assert_eq!(
        hams_net_bcast::flood::decode_frame(&b),
        Some(("K6BP".to_string(), f))
    );
}

#[test]
fn a_router_presents_its_chain_to_its_neighbours() {
    use hams_net_bcast::daemon::*;
    use hams_net_bcast::flood::{decode_frame, Wire};
    let w = world("present");
    let (sr, sp) = (
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
    );
    sp.set_read_timeout(Some(std::time::Duration::from_millis(500)))
        .unwrap();
    let ap = sp.local_addr().unwrap();
    let mut d = Daemon::new(
        "KJ6NEW",
        sr,
        vec![Neighbour {
            call: "N0CALL".into(),
            addr: ap,
        }],
        hams_net_bcast::router::Router::new("N0CALL", w.list.clone(), NoRoutes),
        Box::new(any_signer),
        Box::new(|_, _| None),
        0,
    )
    .unwrap();
    let chain = vec![der(&w.d, "r"), der(&w.d, "hub")];
    d.present(chain.clone());
    let mut buf = [0u8; 4096];
    let mut seen = false;
    while let Ok((n, _)) = sp.recv_from(&mut buf) {
        if let Some((_, Wire::Cert { chain: c })) = decode_frame(&buf[..n]) {
            seen = c == chain;
        }
    }
    assert!(seen);
}

// A hub certificate that has expired at the hub's time admits no router, whatever the router certificate's own dates.
#[test]
fn a_router_certificate_is_refused_after_its_hub_certificate_expired() {
    let w = world("hubexp");
    make_days(
        &w.d,
        "hubshort",
        "K6BP",
        "root",
        7,
        &format!(
            "basicConstraints=CA:FALSE\ncertificatePolicies=1.3.6.1.4.1.66926.2.5\n{}",
            hub_ext("K6BP")
        ),
        "1",
    );
    make(
        &w.d,
        "rs",
        "KJ6NEW",
        "hubshort",
        0x0abe,
        &format!(
            "basicConstraints=CA:FALSE\ncertificatePolicies=1.3.6.1.4.1.66926.2.1\n{}",
            hub_ext("K6BP")
        ),
    );
    // the hub certificate (1 day) is long expired, the router certificate (90 days) is not
    assert_eq!(
        w.judge(
            "rs",
            "hubshort",
            "K6BP",
            None,
            &[],
            Some(now() + 10 * 86_400)
        ),
        Err(Refusal::NotValidAtHubTime)
    );
    assert_eq!(
        w.judge("rs", "hubshort", "K6BP", None, &[], Some(now())),
        Ok(())
    );
}

// A neighbour must present its own certificate: W1XYZ shows KJ6NEW's valid chain.
#[test]
fn a_neighbour_cannot_present_another_operators_certificate() {
    let w = world("bind");
    let own = vec![der(&w.d, "r"), der(&w.d, "hub")];
    assert!(admits_as(&w, "KJ6NEW", "", "K6BP", None, own.clone()));
    assert!(!admits_as(
        &w,
        "W1XYZ",
        "grant W1XYZ 2001:db8:ab00:4020::/60 1\n",
        "K6BP",
        None,
        own
    ));
}

// Tests [@ANCHOR: hams_net_daemon_require_admission]
// Tests [@ANCHOR: hams_net_daemon_step]
#[test]
fn a_neighbour_that_went_silent_is_judged_again_when_it_comes_back() {
    use hams_net_bcast::channel_id;
    use hams_net_bcast::daemon::*;
    use hams_net_bcast::flood::{encode_frame, Wire};
    let w = world("readmit");
    let (sr, sp) = (
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
    );
    let (ar, ap) = (sr.local_addr().unwrap(), sp.local_addr().unwrap());
    let router = hams_net_bcast::router::Router::new("N0CALL", w.list.clone(), NoRoutes);
    let mut d = Daemon::new(
        "N0CALL",
        sr,
        vec![Neighbour {
            call: "KJ6NEW".into(),
            addr: ap,
        }],
        router,
        Box::new(any_signer),
        Box::new(|_, _| None),
        0,
    )
    .unwrap();
    let t = now();
    let grants = format!("hamlink-grants 1\ngrant KJ6NEW {} 1\n", w.member);
    d.router().handle(
        hams_net_bcast::flood::LOCAL,
        Wire::Push(channel_msg("K6BP", "hamlink-grants", grants.as_bytes())),
        &any_signer,
        &|_, _| None,
        t,
    );
    let root = std::fs::read(w.d.join("root.pem")).unwrap();
    let store = std::rc::Rc::new(CertStore::new(&root, b"", b"", &[]).unwrap());
    let s = store.clone();
    d.require_admission(
        &[0],
        Box::new(move |r, p, c| r.admit_hub_issued(&s, p, c, "K6BP", None).is_ok()),
    );
    let send = |w: Wire| {
        sp.send_to(&encode_frame("KJ6NEW", &w), ar).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let cert = Wire::Cert {
        chain: vec![der(&w.d, "r"), der(&w.d, "hub")],
    };
    let push = |name: &str| Wire::Push(channel_msg("K6BP", name, b"x"));
    let held = |d: &mut Daemon<NoRoutes>, name: &str| {
        d.router().node().file(&channel_id("K6BP", name)).is_some()
    };
    send(cert);
    d.step(1).unwrap();
    send(push("hamlink-route"));
    d.step(2).unwrap();
    assert!(
        held(&mut d, "hamlink-route"),
        "an admitted neighbour is heard"
    );
    // silent until the router takes it down, then a plain frame, with no certificate: not admitted again
    d.step(1 + HELLO_SECS * 4).unwrap();
    send(push("hamlink-hub-revoked"));
    d.step(2 + HELLO_SECS * 4).unwrap();
    assert!(
        !held(&mut d, "hamlink-hub-revoked"),
        "a neighbour taken down is gated again until it presents its certificate"
    );
}
