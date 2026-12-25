//! UDP 8443: a ham_quac connection that changed address passes; encrypted QUIC and random bytes are not admitted.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hams_flow_inspect::flow::{Decision, Inspector};
use std::time::{Duration, Instant};

fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

type Section = (String, Vec<(bool, Vec<u8>)>);

/// The sections of a fixture: a heading and datagrams, each marked true when to the server.
fn sections(text: &str) -> Vec<Section> {
    let mut out: Vec<Section> = vec![(String::new(), Vec::new())];
    for line in text.lines() {
        match line.split_at(1) {
            ("#", h) => out.push((h.trim().into(), Vec::new())),
            (d, p) => out.last_mut().unwrap().1.push((d == ">", hex(p.trim()))),
        }
    }
    out.retain(|s| !s.1.is_empty());
    out
}

/// An IPv4 UDP datagram between client 10.0.0.<client> and server 10.0.1.<server>.
fn ip(client: u8, server: u8, up: bool, payload: &[u8]) -> Vec<u8> {
    let (c, s) = ([10, 0, 0, client], [10, 0, 1, server]);
    let (cp, sp) = (40000u16, 8443u16);
    let (src, dst, sport, dport) = if up { (c, s, cp, sp) } else { (s, c, sp, cp) };
    let mut p = vec![0u8; 28];
    p[0] = 0x45;
    p[9] = 17;
    p[12..16].copy_from_slice(&src);
    p[16..20].copy_from_slice(&dst);
    p[20..22].copy_from_slice(&sport.to_be_bytes());
    p[22..24].copy_from_slice(&dport.to_be_bytes());
    p.extend_from_slice(payload);
    p
}

// Tests [@ANCHOR: hams_flow_inspect_quac_packet]
// Tests [@ANCHOR: hams_flow_inspect_quac_frames]
// Tests [@ANCHOR: hams_flow_inspect_end]
#[test]
fn a_moved_ham_quac_connection_passes_every_packet() {
    let all = sections(include_str!("fixtures/quac_moved.hex"));
    let mut i = Inspector::new();
    let now = Instant::now();
    let mut count = 0;
    for (n, (heading, packets)) in all.iter().enumerate() {
        // each move is a flow the inspector has never seen; the third section is the server moving
        let n = u8::try_from(n).unwrap();
        for (up, p) in packets {
            let d = i.packet(&ip(n, n, *up, p), now);
            assert_eq!(d, Decision::Accept, "{heading}: {p:02x?}");
            count += 1;
        }
    }
    assert!(count > 20);
    assert_eq!(i.flows(), 3);
}

// Tests [@ANCHOR: hams_flow_inspect_quac_packet]
#[test]
fn encrypted_quic_v1_is_not_admitted() {
    let all = sections(include_str!("fixtures/quic_v1_short.hex"));
    assert_eq!(all.len(), 5);
    for (heading, packets) in &all {
        assert!(packets.len() > 40, "{heading}");
        // as recorded, and with the worst type byte header protection could produce
        for force in [false, true] {
            let mut i = Inspector::new();
            let now = Instant::now();
            let mut passed = 0;
            for (up, p) in packets {
                let mut p = p.clone();
                if force {
                    p[0] = if *up { 0x42 } else { 0x40 };
                }
                passed += u32::from(i.packet(&ip(1, 1, *up, &p), now) == Decision::Accept);
            }
            assert_eq!(passed, 0, "{heading} forced={force}");
        }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

// Tests [@ANCHOR: hams_flow_inspect_quac_packet]
#[test]
fn random_bytes_are_never_admitted() {
    let mut r = Rng(0x2545_f491_4f6c_dd1d);
    let mut i = Inspector::new();
    let now = Instant::now();
    let mut passed = 0u32;
    // 2000 flows of 50 datagrams, every one with a data type byte and the same identifier in each flow
    for flow in 0..2000u32 {
        let [_, _, a, b] = flow.to_be_bytes();
        for _ in 0..50 {
            let len = 20 + (r.next() % 1100) as usize;
            let mut p: Vec<u8> = (0..len).map(|_| r.next() as u8).collect();
            let up = r.next() & 1 == 0;
            p[0] = if up { 0x42 } else { 0x40 };
            if up {
                p[1..5].copy_from_slice(&[1, 2, 3, 4]);
            }
            passed += u32::from(i.packet(&ip(a, b, up, &p), now) == Decision::Accept);
        }
        i.sweep(now + Duration::from_secs(3600));
    }
    assert_eq!(passed, 0);
}

fn packet(up: bool, number: u32, frames: &[u8]) -> Vec<u8> {
    let mut p = if up {
        vec![0x42, 9, 9, 9, 9]
    } else {
        vec![0x40]
    };
    p.extend_from_slice(&number.to_be_bytes());
    p.extend_from_slice(frames);
    p.extend_from_slice(&[0; 8]);
    p
}

fn hello(ty: u8) -> Vec<u8> {
    let mut p = vec![ty, 0x48, 0x41, 0x4d, 0x33, 0, 0, 0, 0, 0, 3];
    p.extend_from_slice(b"abc");
    p
}

// Tests [@ANCHOR: hams_flow_inspect_quac_packet]
// Tests [@ANCHOR: hams_flow_inspect_quac_hello]
// Tests [@ANCHOR: hams_flow_inspect_quac_sweep]
// Tests [@ANCHOR: hams_flow_inspect_quac_take]
// Tests [@ANCHOR: hams_flow_inspect_quac_varint]
// Tests [@ANCHOR: hams_flow_inspect_quac_varints]
// Tests [@ANCHOR: hams_flow_inspect_quac_data]
#[test]
fn the_rules_of_admission() {
    let now = Instant::now();
    let bad = Decision::Drop("quac", "bad content");
    let mut i = Inspector::new();
    let send = |i: &mut Inspector, flow: u8, up: bool, p: &[u8]| i.packet(&ip(flow, 1, up, p), now);
    // class 3 is dropped in an admitted flow as anywhere
    assert_eq!(send(&mut i, 1, true, &hello(0xC0)), Decision::Accept);
    assert_eq!(send(&mut i, 1, false, &hello(0xC1)), Decision::Accept);
    assert_eq!(send(&mut i, 1, true, &[0x42, 1, 2, 3]), Decision::Accept);
    for (up, ty) in [(false, 0x41), (true, 0x43)] {
        assert_eq!(
            send(&mut i, 1, up, &[ty; 40]),
            Decision::Drop("quac", "class 3")
        );
    }
    // a hello of another version, or going the wrong way, is nothing
    let mut other = hello(0xC0);
    other[1..5].copy_from_slice(&[0, 0, 0, 1]);
    assert_eq!(send(&mut i, 2, true, &other), bad);
    assert_eq!(send(&mut i, 3, false, &hello(0xC0)), bad);
    // without a hello the numbers rise in small steps, and two packets admit
    assert_eq!(
        send(&mut i, 4, true, &packet(true, 500, &[1])),
        Decision::Accept
    );
    let order = Decision::Drop("quac", "out of order");
    assert_eq!(send(&mut i, 4, true, &packet(true, 500, &[1])), order);
    assert_eq!(send(&mut i, 4, true, &packet(true, 5000, &[1])), order);
    assert_eq!(
        send(&mut i, 4, true, &packet(true, 501, &[1])),
        Decision::Accept
    );
    assert_eq!(send(&mut i, 4, true, &[0x42; 30]), Decision::Accept);
    assert_eq!(send(&mut i, 5, true, &packet(true, 1 << 24, &[1])), order);
    // unknown frame, no frame, cut frame, changed identifier: the flow is bad until a hello
    for (flow, frames) in [(6, &[0x03u8][..]), (7, &[]), (8, &[0x1a, 0])] {
        assert_eq!(send(&mut i, flow, true, &packet(true, 1, frames)), bad);
        assert_eq!(
            send(&mut i, flow, true, &packet(true, 2, &[1])),
            Decision::Drop("quac", "bad flow")
        );
    }
    assert_eq!(
        send(&mut i, 9, true, &packet(true, 1, &[1])),
        Decision::Accept
    );
    let mut id = packet(true, 2, &[1]);
    id[1] = 0;
    assert_eq!(send(&mut i, 9, true, &id), bad);
    assert_eq!(send(&mut i, 6, true, &hello(0xC5)), Decision::Accept);
    // every listed frame
    let all = [
        1, 2, 5, 0, 1, 0, 0, 0, 4, 0, 1, 2, 5, 0, 1, 0x0e, 0, 0, 1, 7, 0x1a, 0, 0, 0, 0, 0, 0, 0,
        0, 0x20, 1, 0x21, 4, 1, 9, 0x22, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x31, 1, 7, 0x30, 7,
    ];
    assert!(hams_flow_inspect::quac::frames(&all));
    // idle flows go: bad ones soon, admitted ones later
    let before = i.flows();
    i.sweep(now + Duration::from_secs(60));
    assert!(i.flows() < before && i.flows() > 0);
    i.sweep(now + Duration::from_secs(601));
    assert_eq!(i.flows(), 0);
}
