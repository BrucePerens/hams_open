//! Writes the UDP 8444 sample capture of `wireshark/samples/` with the crate's own encoders: every neighbour frame kind, a pushed
//! message, and the routing, grant, hub-list and CRL channels. The relay's `SUB` and cookie datagrams and the gossip lines are written
//! out here as HAM-0006 and HAM-0025 give them. Test keys, no radio and no socket. `cargo run --example wireshark_capture -- OUT.pcapng`
#![allow(clippy::unwrap_used, clippy::expect_used)]
#[path = "../../ham_quac/examples/support/pcapng.rs"]
mod pcapng;

use hams_net_bcast::flood::{encode_frame, Wire};
use hams_net_bcast::*;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};

fn message(namespace: &str, name: &str, seq: u64, file: &[u8]) -> Message {
    let mut m = Message {
        channel: channel_id(namespace, name),
        namespace: namespace.into(),
        name: name.into(),
        seq,
        issued_at: 1_800_000_000,
        pub_call: namespace.into(),
        file_sha256: sha256(file),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: [9; 32],
        payload: file.to_vec(),
        signature: Vec::new(),
        chain: Vec::new(),
    };
    let key = SigningKey::from_slice(&[7; 32]).unwrap();
    let sig: Signature = key.sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

fn main() {
    let out = std::env::args().nth(1).expect("output path");
    let mut cap = pcapng::Capture::new(
        "W1HUB-K1ABC",
        "Hamlink test traffic: W1HUB (10.0.0.1) and K1ABC (10.0.0.2)",
    );
    let mut route = message(
        "W1HUB",
        "hamlink-route",
        7,
        b"hamlink-route 1\nlink K1ABC 10\n",
    );
    route.chain = vec![vec![0x30, 3, 2, 1, 1]];
    let hubs = message(
        "hams.com",
        "hamlink-hubs",
        3,
        b"hamlink-hubs 1\nhub W1HUB fd00:1::/56\n",
    );
    let grants = message(
        "W1HUB",
        "hamlink-grants",
        4,
        b"hamlink-grants 1\ngrant K1ABC fd00:1:0:10::/60 1\n",
    );
    let crl = message("hams.com", "crl-identity", 5, &[0x30, 0x82, 0x00, 0x00]);
    let mut head = message("W1HUB", "hamlink-route", 8, b"x");
    head.payload.clear();
    let channel = route.channel;
    let frames = [
        Wire::Hello { root: [0xaa; 32] },
        Wire::List {
            entries: vec![(route.channel, 7), (hubs.channel, 3)],
        },
        Wire::GetHead { channel },
        Wire::Push(route),
        Wire::Push(hubs),
        Wire::Push(grants),
        Wire::Push(head),
        Wire::Fetch { channel, seq: 8 },
        Wire::File {
            channel,
            seq: 8,
            bytes: b"hamlink-route 1\nlink K1ABC 20\n".to_vec(),
        },
        Wire::Cert {
            chain: vec![vec![0x30, 3, 2, 1, 1], vec![0x30, 3, 2, 1, 2]],
        },
    ];
    for f in &frames {
        cap.udp(1, 8444, 2, 8444, &encode_frame("W1HUB", f));
    }
    cap.udp(1, 8444, 2, 8444, &encode(&crl));
    let mut sub = vec![1];
    sub.extend_from_slice(&crl.channel);
    sub.extend_from_slice(&4u64.to_be_bytes());
    sub.extend_from_slice(&[0; 8]);
    cap.udp(2, 8444, 1, 8444, &sub);
    let mut cookie = vec![2];
    cookie.extend_from_slice(&crl.channel);
    cookie.extend_from_slice(&[0x5a; 8]);
    cap.udp(1, 8444, 2, 8444, &cookie);
    // base64 of {"kind":"full","seq":42}
    for (from, to, line) in [
        (2, 1, "HAMS-GOSSIP 41\n"),
        (1, 2, "HAMS-COOKIE 0123456789ab\n"),
        (2, 1, "HAMS-GOSSIP 41 0123456789ab\n"),
        (1, 2, "full 0 eyJraW5kIjoiZnVsbCIsInNlcSI6NDJ9 c2ln\n"),
    ] {
        cap.udp(from, 8444, to, 8444, line.as_bytes());
    }
    cap.save(&out).expect("write");
}
