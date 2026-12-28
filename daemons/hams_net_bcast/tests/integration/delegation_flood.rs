//! Delegation records flooding between two nodes over loopback UDP, discovered from the neighbour, and their withdrawal.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hams_net_bcast::daemon::{Daemon, Neighbour};
use hams_net_bcast::delegation::{Delegation, Proof};
use hams_net_bcast::delegation_files::{record_signer, Delegations, WITHDRAWN};
use hams_net_bcast::flood::{delegation_channel, issuer_list_channel, Wire, LOCAL};
use hams_net_bcast::iproute::IpRoute;
use hams_net_bcast::router::Router;
use hams_net_bcast::routing::{parse_hub_list, Prefix};
use hams_net_bcast::{issuer_signer, sha256, signing_bytes, Message, FORMAT_WHOLE};
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use std::collections::HashMap;
use std::net::UdpSocket;

fn point(k: &SigningKey) -> [u8; 65] {
    let mut p = [0u8; 65];
    p.copy_from_slice(k.verifying_key().to_sec1_point(false).as_bytes());
    p
}

fn anchor() -> SigningKey {
    SigningKey::from_slice(&[9; 32]).unwrap()
}

/// An anchor-approved record of `prefix` for K1ABC, whose key is `key`.
fn record(prefix: &str, key: &SigningKey) -> String {
    let hex: String = point(key).iter().map(|b| format!("{b:02x}")).collect();
    let text = format!("hamlink-delegation 1\nprefix {prefix}\nissuer K1ABC\nkey {hex}\n");
    let sig: Signature = anchor().sign(text.as_bytes());
    format!(
        "{text}anchor {}\n",
        STANDARD.encode(sig.to_der().as_bytes())
    )
}

fn head(prefix: &str, seq: u64, file: &str, key: &SigningKey) -> Message {
    let mut m = Message {
        channel: delegation_channel("K1ABC", prefix),
        namespace: "K1ABC".into(),
        name: format!("hamlink-delegation {prefix}"),
        seq,
        issued_at: 1,
        pub_call: "K1ABC".into(),
        file_sha256: sha256(file.as_bytes()),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: issuer_signer(&point(key)).0,
        payload: file.as_bytes().to_vec(),
        signature: Vec::new(),
        chain: Vec::new(),
    };
    let sig: Signature = key.sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

fn daemon(me: &str, sock: UdpSocket, other: &str, addr: std::net::SocketAddr) -> Daemon<IpRoute> {
    let list = parse_hub_list(b"hamlink-hubs 1\n").unwrap();
    let ip = IpRoute::with_runner(HashMap::new(), 50, Box::new(|_| Ok(())));
    Daemon::new(
        me,
        sock,
        vec![Neighbour {
            call: other.into(),
            addr,
        }],
        Router::new(me, list, ip),
        Box::new(|m| record_signer(m, &[point(&anchor())], 0).flatten()),
        Box::new(|_, _| None),
        0,
    )
    .unwrap()
}

fn run(a: &mut Daemon<IpRoute>, b: &mut Daemon<IpRoute>, from: u64) {
    for i in 0..40 {
        // hellos come every 60 s of the daemons' clock
        let now = from + i * 10;
        a.step(now).unwrap();
        b.step(now).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
// Tests [@ANCHOR: hams_net_flood_delegation_channel]
// Tests [@ANCHOR: hams_net_flood_delegation_files]
// Tests [@ANCHOR: hams_net_delegation_files_flooded]
// Tests [@ANCHOR: hams_net_delegation_files_record_signer]
fn a_delegation_record_floods_to_a_neighbour_and_its_withdrawal_follows() {
    let (sa, sb) = (
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        UdpSocket::bind("127.0.0.1:0").unwrap(),
    );
    let (aa, ab) = (sa.local_addr().unwrap(), sb.local_addr().unwrap());
    let mut a = daemon("AAA1", sa, "BBB1", ab);
    let key = SigningKey::from_slice(&[7; 32]).unwrap();
    let other = SigningKey::from_slice(&[8; 32]).unwrap();
    let p = "44.0.0.0/24";
    let text = record(p, &key);

    // refused: another key's envelope, another prefix's channel, a proof that does not verify
    let h = head(p, 1, &text, &other);
    assert!(a.inject(h, text.clone().into_bytes(), 1).is_err());
    let h = head("44.0.1.0/24", 1, &text, &key);
    assert!(a.inject(h, text.clone().into_bytes(), 1).is_err());
    let forged = text.replace(p, "44.0.2.0/24");
    let h = head("44.0.2.0/24", 1, &forged, &key);
    assert!(a.inject(h, forged.into_bytes(), 1).is_err());

    // held before B is up, so B meets the channel only through A's list
    a.inject(head(p, 1, &text, &key), text.clone().into_bytes(), 1)
        .unwrap();
    let mut b = daemon("BBB1", sb, "AAA1", aa);
    run(&mut a, &mut b, 2);
    let files = b.router().node().delegation_files();
    assert_eq!(files, vec![text.clone().into_bytes()]);
    let pinned = [point(&anchor())];
    let mut held = Delegations::default();
    assert!(held.reload(&[], &files, &pinned, 0).is_empty());
    assert_eq!(held.list().len(), 1);
    assert_eq!(held.list()[0].issuer, "K1ABC");
    // followed from now on, also across a new set of issuers
    b.router().set_delegations(held.list());
    assert_eq!(b.router().node().delegation_files(), files);

    let gone = format!("{text}{WITHDRAWN}");
    a.inject(head(p, 2, &gone, &key), gone.clone().into_bytes(), 500)
        .unwrap();
    run(&mut a, &mut b, 500);
    let files = b.router().node().delegation_files();
    assert_eq!(files, vec![gone.into_bytes()]);
    // the withdrawal also beats the same record configured as a file
    let path = std::env::temp_dir().join(format!("hams-delegflood-{}", std::process::id()));
    std::fs::write(&path, &text).unwrap();
    assert!(held
        .reload(std::slice::from_ref(&path), &files, &pinned, 0)
        .is_empty());
    assert!(held.list().is_empty());
    std::fs::remove_file(path).unwrap();
}

#[test]
// Tests [@ANCHOR: hams_net_daemon_step]
fn a_list_file_larger_than_a_radio_frame_arrives_over_udp() {
    let (sa, sb) = (
        UdpSocket::bind("127.0.0.1:0").unwrap(),
        UdpSocket::bind("127.0.0.1:0").unwrap(),
    );
    let (aa, ab) = (sa.local_addr().unwrap(), sb.local_addr().unwrap());
    let key = SigningKey::from_slice(&[7; 32]).unwrap();
    let mk = |me: &str, sock, other: &str, addr| {
        let mut d = daemon(me, sock, other, addr);
        d.router().set_delegations(vec![Delegation {
            prefix: Prefix::parse("44.0.0.0/8").unwrap(),
            issuer: "K1ABC".into(),
            proof: Proof::Anchor,
        }]);
        d
    };
    let mut a = mk("AAA1", sa, "BBB1", ab);
    let file: String = (0..200)
        .map(|i| format!("hub K{i}XYZ 44.{i}.0.0/16\n"))
        .collect();
    let file = format!("hamlink-hubs 1\n{file}");
    assert!(file.len() > 2048);
    // the test's resolver: the list is signed by the key the daemon below is given
    let signer = issuer_signer(&point(&key)).1;
    let mut m = head("44.0.0.0/8", 1, &file, &key);
    m.name = "hamlink-hubs".into();
    m.channel = issuer_list_channel("K1ABC");
    m.signature = Signature::to_der(&key.sign(&signing_bytes(&m)))
        .as_bytes()
        .to_vec();
    let resolve = move |_: &Message| Some(signer.clone());
    a.router()
        .handle(LOCAL, Wire::Push(m.clone()), &resolve, &|_, _| None, 1);
    let mut b = Daemon::new(
        "BBB1",
        sb,
        vec![Neighbour {
            call: "AAA1".into(),
            addr: aa,
        }],
        Router::new(
            "BBB1",
            parse_hub_list(b"hamlink-hubs 1\n").unwrap(),
            IpRoute::with_runner(HashMap::new(), 50, Box::new(|_| Ok(()))),
        ),
        Box::new(resolve),
        Box::new(|_, _| None),
        0,
    )
    .unwrap();
    b.router().set_delegations(vec![Delegation {
        prefix: Prefix::parse("44.0.0.0/8").unwrap(),
        issuer: "K1ABC".into(),
        proof: Proof::Anchor,
    }]);
    run(&mut a, &mut b, 2);
    assert_eq!(
        b.router()
            .node()
            .file(&issuer_list_channel("K1ABC"))
            .map(|(_, f)| f.len()),
        Some(file.len())
    );
}
