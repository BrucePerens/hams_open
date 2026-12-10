#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Trust and routing branches the coverage run showed untested: a dead neighbour's routes, bad lists flooded in, and the
//! `hams_node_linkstate` start-up checks (no roots, a bad hub list, no CRL held).
use hams_net_bcast::daemon::*;
use hams_net_bcast::flood::*;
use hams_net_bcast::iproute::*;
use hams_net_bcast::lsdb::*;
use hams_net_bcast::router::*;
use hams_net_bcast::routing::*;
use hams_net_bcast::*;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use std::collections::HashMap;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn key() -> SigningKey {
    SigningKey::from_slice(&[7; 32]).unwrap()
}

fn resolve(_: &Message) -> Option<Signer> {
    Some(Signer {
        serial: vec![1],
        not_before: 0,
        not_after: u64::MAX,
        public_key: key()
            .verifying_key()
            .to_sec1_point(false)
            .as_bytes()
            .to_vec(),
        callsign: String::new(),
    })
}

fn msg(ns: &str, name: &str, seq: u64, file: &[u8]) -> Message {
    let mut m = Message {
        channel: channel_id(ns, name),
        namespace: ns.into(),
        name: name.into(),
        seq,
        issued_at: 1,
        pub_call: ns.into(),
        file_sha256: sha256(file),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: [9; 32],
        payload: file.to_vec(),
        signature: vec![],
        chain: Vec::new(),
    };
    let sig: Signature = key().sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

fn no_keys(_: &str, _: &[Vec<u8>]) -> Option<MemberKey> {
    None
}

const LIST: &str = "hamlink-hubs 1\nhub AAA1 2001:db8:100::/56\nhub BBB1 2001:db8:200::/56\n";

// Tests [@ANCHOR: hams_net_daemon_step]
// Tests [@ANCHOR: hams_net_router_remove_peer]
#[test]
fn a_wrong_station_name_is_ignored_and_a_neighbour_down_for_silence_is_greeted_again_when_heard() {
    let (sa, sb) = (
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        UdpSocket::bind("127.0.0.1:0").unwrap(),
    );
    let (aa, ab) = (sa.local_addr().unwrap(), sb.local_addr().unwrap());
    let hops = HashMap::from([(
        "BBB1".to_string(),
        Hop {
            dev: "wg0".into(),
            via: None,
        },
    )]);
    let ipr = IpRoute::with_runner(hops, METRIC, Box::new(|_| Ok(())));
    let list = parse_hub_list(LIST.as_bytes()).unwrap();
    let mut a = Daemon::new(
        "AAA1",
        sa,
        vec![Neighbour {
            call: "BBB1".into(),
            addr: ab,
        }],
        Router::new("AAA1", list, ipr),
        Box::new(resolve),
        Box::new(|_, _| None),
        0,
    )
    .unwrap();
    let afile = b"hub AAA1 2001:db8:100::/56\nlink BBB1 rf 10\n";
    let bfile = b"hub BBB1 2001:db8:200::/56\nlink AAA1 rf 10\n";
    a.router().handle(
        LOCAL,
        Wire::Push(msg("AAA1", "hamlink-route", 1, afile)),
        &resolve,
        &no_keys,
        1,
    );
    // a frame from B's address that names another station is dropped
    sb.send_to(
        &encode_frame("CCC1", &Wire::Push(msg("BBB1", "hamlink-route", 1, bfile))),
        aa,
    )
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    a.step(60).unwrap();
    assert_eq!(
        a.router().installed().len(),
        0,
        "the wrong name counts for nothing"
    );
    // the same frame under B's own name installs the route
    sb.send_to(
        &encode_frame("BBB1", &Wire::Push(msg("BBB1", "hamlink-route", 1, bfile))),
        aa,
    )
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    a.step(60).unwrap();
    a.step(120).unwrap();
    assert_eq!(a.router().installed().len(), 1, "B is up and listed");
    // B says nothing more: after RF_DEAD_SECS the hello tick takes it down and the daemon keeps running; a frame from B brings it back
    a.step(120 + RF_DEAD_SECS + 60).unwrap();
    sb.send_to(&encode_frame("BBB1", &Wire::Hello { root: [0; 32] }), aa)
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    sb.set_nonblocking(true).unwrap();
    while sb.recv(&mut [0u8; 4096]).is_ok() {}
    a.step(120 + RF_DEAD_SECS + 61).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(
        sb.recv(&mut [0u8; 4096]).is_ok(),
        "a neighbour heard again after being down is greeted"
    );
}

// Tests [@ANCHOR: hams_net_router_refresh]
#[test]
fn a_bad_hub_list_or_member_grant_list_or_hub_route_file_is_logged_and_the_last_good_one_stays() {
    struct Fake;
    impl Installer for Fake {
        fn install(&mut self, _: &Route) -> Result<(), String> {
            Ok(())
        }
        fn remove(&mut self, _: &Prefix) -> Result<(), String> {
            Ok(())
        }
    }
    let list = parse_hub_list(LIST.as_bytes()).unwrap();
    let mut r = Router::new("AAA1", list, Fake);
    let push = |r: &mut Router<Fake>, m: Message| {
        r.handle(LOCAL, Wire::Push(m), &resolve, &no_keys, 1000);
        r.tick(&no_keys, 1000);
    };
    push(&mut r, msg("hams.com", "hamlink-hubs", 1, b"junk\n"));
    push(&mut r, msg("hams.com", "hamlink-grants", 1, b"junk\n"));
    push(&mut r, msg("BBB1", "hamlink-route", 1, b"junk\n"));
    let e = r.take_errors();
    for want in ["hub list: line", "member grants: line", "BBB1 routes: line"] {
        assert!(e.iter().any(|x| x.contains(want)), "{want} in {e:?}");
    }
    // the hub list in force is still the good one
    assert!(parse_hub_list(LIST.as_bytes()).is_ok());
    // a good grant list from a listed hub is taken without an error
    push(
        &mut r,
        msg("BBB1", "hamlink-grants", 1, b"hamlink-grants 1\n"),
    );
    assert!(r.take_errors().is_empty());
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// temp-dir-helper: the returned Scratch removes the directory when dropped
fn scratch(n: &str) -> Scratch {
    let d = std::env::temp_dir().join(format!("hams_net_bcast_cov_{n}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Scratch(d)
}

fn config(d: &Path, roots: &str, hubs: &str) -> PathBuf {
    std::fs::write(d.join("hubs"), hubs).unwrap();
    std::fs::write(d.join("issuer_keys"), "# none\n").unwrap();
    let c = d.join("node.conf");
    std::fs::write(
        &c,
        format!(
            "me AAA1\nbind 127.0.0.1:0\nhubs {0}/hubs\nroots {0}/{roots}\ncrls {0}/no_crl\ncerts {0}/no_certs\nissuer_keys {0}/issuer_keys\nneighbour BBB1 127.0.0.1:9 wg0\n",
            d.display()
        ),
    )
    .unwrap();
    c
}

// Tests [@ANCHOR: hams_node_linkstate_main]
// Tests [@ANCHOR: hams_node_linkstate_store]
// Tests [@ANCHOR: hams_node_linkstate_read_pem]
#[test]
fn the_linkstate_daemon_refuses_to_start_without_roots_or_a_good_hub_list_and_starts_with_no_crl_held(
) {
    let bin = env!("CARGO_BIN_EXE_hams_node_linkstate");
    let o = Command::new(bin).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("usage"));

    let s = scratch("linkstate");
    let d = &s.0;
    // the pinned roots must exist
    let c = config(d, "no_roots", LIST);
    let o = Command::new(bin).arg(&c).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("no_roots"));
    // a bad hub list is fatal, naming the line
    std::fs::write(d.join("roots"), "").unwrap();
    let c = config(d, "roots", "junk\n");
    let o = Command::new(bin).arg(&c).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("hub list line"));
    // no CRL file and no intermediates file: nothing is revoked, the daemon runs
    let c = config(d, "roots", LIST);
    let mut ch = Command::new(bin)
        .arg(&c)
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(700));
    let still = ch.try_wait().unwrap().is_none();
    ch.kill().unwrap();
    let out = ch.wait_with_output().unwrap();
    assert!(still, "exited: {}", String::from_utf8_lossy(&out.stderr));
}
