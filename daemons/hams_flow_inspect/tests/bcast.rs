//! UDP 8444: what the real encoders send passes; anything else, and any truncation of a strict format, does not.
#![allow(clippy::unwrap_used)]
use hams_flow_inspect::bcast::datagram;
use hams_net_bcast::flood::{encode_frame, Wire};
use hams_net_bcast::{crl_sub::CrlSub, encode, Message};

fn message(chain: Vec<Vec<u8>>) -> Message {
    Message {
        channel: [7; 16],
        namespace: "hams.com".into(),
        name: "crl-identity".into(),
        seq: 3,
        issued_at: 1_800_000_000,
        pub_call: "K6BP".into(),
        file_sha256: [1; 32],
        delta_format: 0,
        cert_fingerprint: [2; 32],
        payload: vec![9; 300],
        signature: vec![5; 72],
        chain,
    }
}

// Tests [@ANCHOR: hams_flow_inspect_bcast]
// Tests [@ANCHOR: hams_flow_inspect_bcast_control]
// Tests [@ANCHOR: hams_flow_inspect_bcast_frame]
// Tests [@ANCHOR: hams_flow_inspect_bcast_certs]
// Tests [@ANCHOR: hams_flow_inspect_bcast_sized]
// Tests [@ANCHOR: hams_flow_inspect_bcast_message]
// Tests [@ANCHOR: hams_flow_inspect_bcast_message_fields]
#[test]
fn what_hams_net_bcast_encodes_passes_and_a_cut_or_padded_copy_does_not() {
    let channel = [7; 16];
    let strict = [
        CrlSub::new(&[]).sub("crl-identity", 4),
        encode(&message(vec![])),
        encode(&message(vec![vec![3; 500], vec![4; 400]])),
        encode_frame("K6BP", &Wire::Hello { root: [0; 32] }),
        encode_frame("K6BP", &Wire::GetHead { channel }),
        encode_frame("KJ6NEW", &Wire::Push(message(vec![]))),
        encode_frame("K6BP", &Wire::Fetch { channel, seq: 2 }),
        encode_frame(
            "K6BP",
            &Wire::Cert {
                chain: vec![vec![1; 200]],
            },
        ),
    ];
    for d in &strict {
        assert!(datagram(d), "{d:02x?}");
        assert!(!datagram(&d[..d.len() - 1]), "cut {d:02x?}");
        let mut long = d.clone();
        long.push(0);
        assert!(!datagram(&long), "padded {d:02x?}");
    }
    let entries = vec![(channel, 1); 45];
    assert!(datagram(&encode_frame("K6BP", &Wire::List { entries })));
    let file = Wire::File {
        channel,
        seq: 2,
        bytes: vec![8; 40_000],
    };
    assert!(datagram(&encode_frame("K6BP", &file)));
}

#[test]
// Tests [@ANCHOR: hams_flow_inspect_bcast_gossip]
fn gossip_and_probe_text_passes_and_other_traffic_does_not() {
    let reply = b"full 0 aGVsbG8= c2ln\ndelta 3 aGVsbG8= c2ln\n";
    for ok in [
        &b"HAMS-GOSSIP 0\n"[..],
        b"HAMS-GOSSIP 12 0123456789ab\n",
        b"HAMS-COOKIE 0123456789ab\n",
        reply,
        b"hams-net-probe-ping",
    ] {
        assert!(datagram(ok), "{ok:?}");
    }
    // a WireGuard handshake initiation, a QUIC long header, an ssh banner and near misses
    let mut wireguard = vec![0u8; 148];
    wireguard[0] = 1;
    let mut quic = [0x41u8; 1200];
    quic[0] = 0xc3;
    for bad in [
        &wireguard[..],
        &quic,
        b"",
        b"SSH-2.0-OpenSSH_9\r\n",
        b"HAMS-GOSSIP x\n",
        b"HAMS-GOSSIP 1\nsecret\n",
        b"HAMS-COOKIE not-hex\n",
        b"full 0 a*b c2ln\n",
    ] {
        assert!(!datagram(bad), "{bad:?}");
    }
}
