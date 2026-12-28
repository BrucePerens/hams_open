#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The UDP transport over loopback sockets (no network beyond 127.0.0.1) and the `ip route` arguments.
use hams_net_bcast::daemon::*;
use hams_net_bcast::flood::*;
use hams_net_bcast::iproute::*;
use hams_net_bcast::lsdb::*;
use hams_net_bcast::router::*;
use hams_net_bcast::routing::*;
use hams_net_bcast::*;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use std::cell::RefCell;
use std::collections::HashMap;
use std::net::UdpSocket;
use std::rc::Rc;

const LIST: &str = "hamlink-hubs 1\nhub AAA1 2001:db8:100::/56\nhub BBB1 2001:db8:200::/56\n";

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

fn route_msg(call: &str, seq: u64, file: &[u8]) -> Message {
    let mut m = Message {
        channel: route_channel(call),
        namespace: call.into(),
        name: "hamlink-route".into(),
        seq,
        issued_at: 1,
        pub_call: call.into(),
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

type Runs = Rc<RefCell<Vec<Vec<String>>>>;

fn ip(neighbour: &str, dev: &str, via: Option<&str>) -> (IpRoute, Runs) {
    let runs: Runs = Rc::default();
    let log = runs.clone();
    let hops = HashMap::from([(
        neighbour.to_string(),
        Hop {
            dev: dev.into(),
            via: via.map(|v| v.parse().unwrap()),
        },
    )]);
    let r = IpRoute::with_runner(
        hops,
        METRIC,
        Box::new(move |a| {
            log.borrow_mut().push(a.to_vec());
            Ok(())
        }),
    );
    (r, runs)
}

// Tests [@ANCHOR: hams_net_daemon]
// Tests [@ANCHOR: hams_net_daemon_new]
// Tests [@ANCHOR: hams_net_daemon_step]
// Tests [@ANCHOR: hams_net_daemon_send]
// Tests [@ANCHOR: hams_net_daemon_bring_up]
// Tests [@ANCHOR: hams_net_daemon_neighbour]
// Tests [@ANCHOR: hams_net_iproute]
// Tests [@ANCHOR: hams_net_iproute_install]
// Tests [@ANCHOR: hams_net_iproute_new]
// Tests [@ANCHOR: hams_net_iproute_with_runner]
#[test]
fn two_daemons_flood_a_routing_file_over_udp_and_the_route_is_installed() {
    let (sa, sb) = (
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        UdpSocket::bind("127.0.0.1:0").unwrap(),
    );
    let (aa, ab) = (sa.local_addr().unwrap(), sb.local_addr().unwrap());
    let list = parse_hub_list(LIST.as_bytes()).unwrap();
    let (ipa, runs_a) = ip("BBB1", "wg0", Some("fe80::2"));
    let (ipb, _) = ip("AAA1", "wg0", None);
    let mut a = Daemon::new(
        "AAA1",
        sa,
        vec![Neighbour {
            call: "BBB1".into(),
            addr: ab,
        }],
        Router::new("AAA1", list.clone(), ipa),
        Box::new(resolve),
        Box::new(|_, _| None),
        0,
    )
    .unwrap();
    let mut b = Daemon::new(
        "BBB1",
        sb,
        vec![Neighbour {
            call: "AAA1".into(),
            addr: aa,
        }],
        Router::new("BBB1", list, ipb),
        Box::new(resolve),
        Box::new(|_, _| None),
        0,
    )
    .unwrap();
    // an outsider's datagram is ignored
    let outsider = UdpSocket::bind("127.0.0.1:0").unwrap();
    outsider
        .send_to(&encode_frame("BBB1", &Wire::Hello { root: [0; 32] }), aa)
        .unwrap();
    let afile = b"hub AAA1 2001:db8:100::/56\nlink BBB1 rf 10\n";
    let bfile = b"hub BBB1 2001:db8:200::/56\nlink AAA1 rf 10\n";
    let m = route_msg("AAA1", 1, afile);
    let outs = a
        .router()
        .handle(LOCAL, Wire::Push(m), &resolve, &|_, _| None, 1);
    assert!(outs.len() <= 1);
    let m = route_msg("BBB1", 1, bfile);
    b.router()
        .handle(LOCAL, Wire::Push(m), &resolve, &|_, _| None, 1);
    for t in 1..400 {
        a.step(t / 100).unwrap();
        b.step(t / 100).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        if a.router().installed().len() == 1 && b.router().installed().len() == 1 {
            break;
        }
    }
    assert_eq!(
        a.router().installed().len(),
        1,
        "A learned B's file over UDP and its link back"
    );
    assert_eq!(b.router().installed().len(), 1);
    assert_eq!(
        runs_a.borrow().last().unwrap().join(" "),
        "-6 route replace 2001:db8:200::/56 via fe80::2 dev wg0 metric 50 proto 201"
    );
}

// Tests [@ANCHOR: hams_net_iproute_family]
// Tests [@ANCHOR: hams_net_iproute_remove]
// Tests [@ANCHOR: hams_net_iproute_hop]
#[test]
fn ip_route_arguments_for_a_gateway_a_point_to_point_link_ipv4_and_removal() {
    let (mut r, runs) = ip("BBB1", "tun0", None);
    let route = |p: &str, nh: &str| Route {
        prefix: Prefix::parse(p).unwrap(),
        hub: nh.into(),
        next_hop: nh.into(),
        cost: 10,
    };
    r.install(&route("2001:db8:200::/56", "BBB1")).unwrap();
    assert!(
        r.install(&route("2001:db8:200::/56", "ZZZ9")).is_err(),
        "unknown neighbour"
    );
    r.remove(&Prefix::parse("2001:db8:200::/56").unwrap())
        .unwrap();
    assert_eq!(
        runs.borrow()[0].join(" "),
        "-6 route replace 2001:db8:200::/56 dev tun0 metric 50 proto 201"
    );
    assert_eq!(
        runs.borrow()[1].join(" "),
        "-6 route del 2001:db8:200::/56 proto 201"
    );
    let (mut r4, runs4) = ip("BBB1", "wg0", Some("fe80::9"));
    r4.install(&route("44.0.0.0/9", "BBB1")).unwrap();
    assert_eq!(
        runs4.borrow()[0].join(" "),
        "-4 route replace 44.0.0.0/9 via inet6 fe80::9 dev wg0 metric 50 proto 201"
    );
}

// Tests [@ANCHOR: hams_net_iproute_run_ip]
#[test]
fn the_real_runner_reports_a_failed_ip_command() {
    let r = IpRoute::new(
        HashMap::from([(
            "BBB1".to_string(),
            Hop {
                dev: "no-such-dev0".into(),
                via: None,
            },
        )]),
        METRIC,
    );
    let mut r = r;
    let route = Route {
        prefix: Prefix::parse("2001:db8:200::/56").unwrap(),
        hub: "BBB1".into(),
        next_hop: "BBB1".into(),
        cost: 1,
    };
    assert!(r.install(&route).is_err());
}

// Tests [@ANCHOR: hams_net_daemon_inject]
#[test]
fn inject_does_not_report_a_replayed_seq_with_other_content_as_accepted() {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut d = Daemon::new(
        "AAA1",
        s,
        vec![],
        Router::new(
            "AAA1",
            parse_hub_list(LIST.as_bytes()).unwrap(),
            ip("BBB1", "wg0", None).0,
        ),
        Box::new(resolve),
        Box::new(|_, _| None),
        0,
    )
    .unwrap();
    let first = b"hub AAA1 2001:db8:100::/56\n";
    d.inject(route_msg("AAA1", 1, first), first.to_vec(), 1)
        .unwrap();
    // the same message again is still accepted; the same seq with other content is not what the hub holds
    d.inject(route_msg("AAA1", 1, first), first.to_vec(), 2)
        .unwrap();
    let other = b"hub AAA1 2001:db8:100::/56\nlink BBB1 rf 10\n";
    assert!(d
        .inject(route_msg("AAA1", 1, other), other.to_vec(), 3)
        .is_err());
}

// Tests [@ANCHOR: hams_net_daemon_require_admission]
#[test]
fn a_neighbour_whose_certificate_stops_being_accepted_loses_its_routes() {
    let (s, sp) = (
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        UdpSocket::bind("127.0.0.1:0").unwrap(),
    );
    let (a_addr, p_addr) = (s.local_addr().unwrap(), sp.local_addr().unwrap());
    let (ipa, _) = ip("BBB1", "wg0", Some("fe80::2"));
    let mut d = Daemon::new(
        "AAA1",
        s,
        vec![Neighbour {
            call: "BBB1".into(),
            addr: p_addr,
        }],
        Router::new("AAA1", parse_hub_list(LIST.as_bytes()).unwrap(), ipa),
        Box::new(resolve),
        Box::new(|_, _| None),
        0,
    )
    .unwrap();
    let ok = Rc::new(std::cell::Cell::new(true));
    let judge = ok.clone();
    d.require_admission(&[0], Box::new(move |_, _, _| judge.get()));
    let afile = b"hub AAA1 2001:db8:100::/56\nlink BBB1 rf 10\n";
    let bfile = b"hub BBB1 2001:db8:200::/56\nlink AAA1 rf 10\n";
    d.inject(route_msg("AAA1", 1, afile), afile.to_vec(), 1)
        .unwrap();
    d.inject(route_msg("BBB1", 1, bfile), bfile.to_vec(), 1)
        .unwrap();
    let cert = encode_frame("BBB1", &Wire::Cert { chain: vec![] });
    let settle = || std::thread::sleep(std::time::Duration::from_millis(100));
    sp.send_to(&cert, a_addr).unwrap();
    settle();
    d.step(1).unwrap();
    d.step(1 + HELLO_SECS).unwrap();
    assert_eq!(
        d.router().installed().len(),
        1,
        "an admitted neighbour carries the route"
    );
    ok.set(false);
    sp.send_to(&cert, a_addr).unwrap();
    settle();
    d.step(2 + HELLO_SECS).unwrap();
    d.step(2 + 2 * HELLO_SECS).unwrap();
    assert!(
        d.router().installed().is_empty(),
        "a neighbour judged unfit is down, so no route runs over it"
    );
}

// Tests [@ANCHOR: hams_net_daemon_set_rf]
#[test]
fn a_neighbour_marked_rf_is_sent_no_key_channel() {
    let (s, sp) = (
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        UdpSocket::bind("127.0.0.1:0").unwrap(),
    );
    sp.set_read_timeout(Some(std::time::Duration::from_millis(200)))
        .unwrap();
    let mut d = Daemon::new(
        "AAA1",
        s,
        vec![Neighbour {
            call: "BBB1".into(),
            addr: sp.local_addr().unwrap(),
        }],
        Router::new(
            "AAA1",
            parse_hub_list(LIST.as_bytes()).unwrap(),
            ip("BBB1", "wg0", None).0,
        ),
        Box::new(resolve),
        Box::new(|_, _| None),
        0,
    )
    .unwrap();
    d.set_rf(0);
    d.router().node().set_issuers(&["key:abc", "W6XYZ"]);
    for ns in ["key:abc", "W6XYZ"] {
        let mut m = route_msg("AAA1", 1, LIST.as_bytes());
        m.channel = issuer_list_channel(ns);
        m.namespace = ns.into();
        m.name = "hamlink-hubs".into();
        let sig: Signature = key().sign(&signing_bytes(&m));
        m.signature = sig.to_der().as_bytes().to_vec();
        d.inject(m, LIST.as_bytes().to_vec(), 1).unwrap();
    }
    let mut pushed = Vec::new();
    let mut buf = [0u8; 65536];
    while let Ok(n) = sp.recv(&mut buf) {
        if let Some((_, Wire::Push(m))) = decode_frame(&buf[..n]) {
            pushed.push(m.namespace);
        }
    }
    assert_eq!(pushed, ["W6XYZ"]);
}
