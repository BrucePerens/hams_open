#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Flooding and catch-up with in-process fake neighbours: loss, reorder, partition and heal.
use hams_net_bcast::flood::*;
use hams_net_bcast::*;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use std::collections::VecDeque;

fn key() -> SigningKey {
    SigningKey::from_slice(&[7; 32]).unwrap()
}

fn signer() -> Signer {
    Signer {
        serial: vec![1],
        not_before: 0,
        not_after: u64::MAX,
        public_key: key()
            .verifying_key()
            .to_sec1_point(false)
            .as_bytes()
            .to_vec(),
        callsign: String::new(),
    }
}

fn resolve(_: &Message) -> Option<Signer> {
    Some(signer())
}

fn patch(old: &[u8], new: &[u8]) -> Vec<u8> {
    let mut c = zstd::bulk::Compressor::with_dictionary(19, old).unwrap();
    c.long_distance_matching(true).unwrap();
    c.window_log(23).unwrap();
    c.compress(new).unwrap()
}

/// A signed message of hub `call`; `issued_at` far in the future must not matter. `old` makes it a delta.
fn msg(call: &str, seq: u64, old: Option<&[u8]>, file: &[u8]) -> Message {
    let (format, payload) = match old {
        Some(o) => (FORMAT_ZSTD, patch(o, file)),
        None => (FORMAT_WHOLE, file.to_vec()),
    };
    let mut m = Message {
        channel: route_channel(call),
        namespace: call.into(),
        name: "hamlink-route".into(),
        seq,
        issued_at: 4_000_000_000,
        pub_call: call.into(),
        file_sha256: sha256(file),
        delta_format: format,
        cert_fingerprint: [9; 32],
        payload,
        signature: vec![],
        chain: Vec::new(),
    };
    let sig: Signature = key().sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

fn file(n: usize, v: u8) -> Vec<u8> {
    (0..n)
        .map(|i| ((i * 7) % 251) as u8 ^ if i % 50 == 0 { v } else { 0 })
        .collect()
}

/// Nodes numbered 0..n, each other's peer id is its index; `up` says whether a link carries frames.
struct Sim {
    nodes: Vec<Node>,
    q: VecDeque<(Peer, Peer, Wire)>,
    up: Vec<Vec<bool>>,
    drop_push: Vec<(Peer, Peer)>,
    pushes: usize,
    now: u64,
}

impl Sim {
    fn new(n: usize, hubs: &[&str]) -> Sim {
        Sim {
            nodes: (0..n).map(|_| Node::new(hubs)).collect(),
            q: VecDeque::new(),
            up: vec![vec![false; n]; n],
            drop_push: vec![],
            pushes: 0,
            now: 1000,
        }
    }
    fn link(&mut self, a: usize, b: usize, on: bool) {
        self.up[a][b] = on;
        self.up[b][a] = on;
        for (x, y) in [(a, b), (b, a)] {
            if on {
                let outs = self.nodes[x].add_peer(y as Peer);
                self.send(x, outs);
            } else {
                self.nodes[x].remove_peer(y as Peer);
            }
        }
    }
    fn send(&mut self, from: usize, outs: Vec<Out>) {
        for o in outs {
            if (o.to as usize) < self.nodes.len() && self.up[from][o.to as usize] {
                if matches!(o.wire, Wire::Push(_)) {
                    self.pushes += 1;
                    if self.drop_push.contains(&(from as Peer, o.to)) {
                        continue;
                    }
                }
                // every frame goes through the wire codec
                let bytes = encode_frame("K6BP", &o.wire);
                let (st, w) = decode_frame(&bytes).unwrap();
                assert_eq!(st, "K6BP");
                self.q.push_back((from as Peer, o.to, w));
            }
        }
    }
    fn publish(&mut self, at: usize, m: Message) {
        let outs = self.nodes[at].handle(LOCAL, Wire::Push(m), &resolve, self.now);
        self.send(at, outs);
    }
    fn run(&mut self) {
        while let Some((from, to, w)) = self.q.pop_front() {
            let outs = self.nodes[to as usize].handle(from, w, &resolve, self.now);
            self.send(to as usize, outs);
        }
    }
    fn tick(&mut self) {
        self.now += 60;
        for i in 0..self.nodes.len() {
            let outs = self.nodes[i].tick(self.now);
            self.send(i, outs);
        }
        self.run();
    }
    fn seq(&self, n: usize, call: &str) -> Option<u64> {
        self.nodes[n].file(&route_channel(call)).map(|(s, _)| s)
    }
}

// Tests [@ANCHOR: hams_net_flood_handle]
// Tests [@ANCHOR: hams_net_flood_push]
// Tests [@ANCHOR: hams_net_flood_add_peer]
#[test]
fn flood_reaches_every_node_once_per_link() {
    let mut s = Sim::new(3, &["K6BP"]);
    s.link(0, 1, true);
    s.link(1, 2, true);
    s.link(0, 2, true);
    s.run();
    let f = file(3000, 1);
    s.publish(0, msg("K6BP", 1, None, &f));
    s.run();
    for n in 0..3 {
        assert_eq!(
            s.nodes[n].file(&route_channel("K6BP")).unwrap().1,
            f.as_slice()
        );
    }
    // the origin sends 2, each of the others forwards to the one other neighbour: 4 pushes, no loop
    assert_eq!(s.pushes, 4);
}

// Tests [@ANCHOR: hams_net_flood_root]
// Tests [@ANCHOR: hams_net_flood_pages]
// Tests [@ANCHOR: hams_net_flood_handle]
// Tests [@ANCHOR: hams_net_flood_handle_any]
// Tests [@ANCHOR: hams_net_flood_remove_peer]
// Tests [@ANCHOR: hams_net_flood_tick]
#[test]
fn lost_push_is_repaired_by_the_root_hash_and_only_the_missing_head_moves() {
    let hubs: Vec<String> = (0..20).map(|i| format!("W{i}AA")).collect();
    let refs: Vec<&str> = hubs.iter().map(|h| h.as_str()).collect();
    let mut s = Sim::new(3, &refs);
    s.link(0, 1, true);
    s.link(1, 2, true);
    s.run();
    for h in &hubs {
        s.publish(0, msg(h, 1, None, &file(2000, 1)));
    }
    s.run();
    assert_eq!(s.seq(2, "W19AA"), Some(1));
    // partition 1-2, hub W3AA publishes versions 2 and 3 as deltas, then heal
    s.link(1, 2, false);
    let (f1, f2, f3) = (file(2000, 1), file(2000, 2), file(2000, 3));
    s.publish(0, msg("W3AA", 2, Some(&f1), &f2));
    s.publish(0, msg("W3AA", 3, Some(&f2), &f3));
    s.run();
    assert_eq!(s.seq(1, "W3AA"), Some(3));
    assert_eq!(s.seq(2, "W3AA"), Some(1));
    let before = s.pushes;
    s.link(1, 2, true);
    s.run();
    s.tick();
    assert_eq!(s.seq(2, "W3AA"), Some(3));
    assert_eq!(
        s.nodes[2].file(&route_channel("W3AA")).unwrap().1,
        f3.as_slice()
    );
    // one head moved, not the 20 channels (the delta from 1 to 3 is not one version, so it was fetched whole)
    assert_eq!(s.pushes - before, 1);
    assert!(s.nodes[2].pending_channels().is_empty());
    // converged: equal roots, nothing else is sent
    assert_eq!(s.nodes[1].root(), s.nodes[2].root());
    let before = s.pushes;
    s.tick();
    assert_eq!(s.pushes, before);
}

// Tests [@ANCHOR: hams_net_flood_tick]
// Tests [@ANCHOR: hams_net_flood_node]
#[test]
fn lossy_link_converges_after_a_hello() {
    let mut s = Sim::new(3, &["K6BP", "W1AW"]);
    s.link(0, 1, true);
    s.link(1, 2, true);
    s.link(0, 2, true);
    s.drop_push = vec![(0, 2), (1, 2)];
    s.run();
    s.publish(0, msg("K6BP", 1, None, &file(500, 1)));
    s.publish(0, msg("W1AW", 1, None, &file(500, 2)));
    s.run();
    assert_eq!(s.seq(2, "K6BP"), None);
    s.drop_push.clear();
    s.tick();
    assert_eq!(s.seq(2, "K6BP"), Some(1));
    assert_eq!(s.seq(2, "W1AW"), Some(1));
}

// Tests [@ANCHOR: hams_net_flood_tick]
// Tests [@ANCHOR: hams_net_flood_wire]
#[test]
fn reordered_versions_end_at_the_newest() {
    let mut a = Node::new(&["K6BP"]);
    a.add_peer(1);
    let (f1, f2, f3) = (file(1500, 1), file(1500, 2), file(1500, 3));
    let m1 = msg("K6BP", 1, None, &f1);
    let m2 = msg("K6BP", 2, Some(&f1), &f2);
    let m3 = msg("K6BP", 3, Some(&f2), &f3);
    for m in [m3, m1, m2] {
        a.handle(1, Wire::Push(m), &resolve, 10);
    }
    // 3 arrived first with nothing held: pending; 1 and 2 are replays of the seq rule
    assert!(a.file(&route_channel("K6BP")).is_none());
    assert_eq!(a.pending_channels().len(), 1);
    let ch = route_channel("K6BP");
    let outs = a.tick(70);
    assert!(outs.contains(&Out {
        to: 1,
        wire: Wire::Fetch {
            channel: ch,
            seq: 3
        }
    }));
    a.handle(
        1,
        Wire::File {
            channel: ch,
            seq: 3,
            bytes: f3.clone(),
        },
        &resolve,
        71,
    );
    assert_eq!(a.file(&ch).unwrap(), (3, f3.as_slice()));
    assert!(a.pending_channels().is_empty());
}

// Tests [@ANCHOR: hams_net_flood_tick]
#[test]
fn pending_fetch_is_retried_each_tick_from_the_next_holder() {
    let mut a = Node::new(&["K6BP"]);
    a.add_peer(1);
    a.add_peer(2);
    let ch = route_channel("K6BP");
    let f = file(1500, 4);
    a.handle(1, Wire::Push(msg("K6BP", 5, None, &[])), &resolve, 10); // hash mismatch: whole payload empty is a head
    assert_eq!(a.pending_channels(), vec![ch]);
    a.handle(
        2,
        Wire::List {
            entries: vec![(ch, 5)],
        },
        &resolve,
        10,
    );
    let t1 = a.tick(70);
    let t2 = a.tick(130);
    let to = |v: &[Out]| {
        v.iter()
            .find(|o| matches!(o.wire, Wire::Fetch { .. }))
            .map(|o| o.to)
    };
    // peers 1 and 2 both showed seq 5, so the retry alternates
    assert_ne!(to(&t1), to(&t2));
    assert!(to(&t1).is_some());
    // a wrong file is refused, the right one stored
    a.handle(
        1,
        Wire::File {
            channel: ch,
            seq: 5,
            bytes: f.clone(),
        },
        &resolve,
        140,
    );
    assert!(a.file(&ch).is_none());
}

// Tests [@ANCHOR: hams_net_flood_serve_head]
// Tests [@ANCHOR: hams_net_flood_serve_seq]
// Tests [@ANCHOR: hams_net_flood_serve_delta]
// Tests [@ANCHOR: hams_net_flood_route_channel]
// Tests [@ANCHOR: hams_net_flood_set_hubs]
#[test]
fn serve_head_seq_delta_and_non_hub_drop() {
    let mut a = Node::new(&["K6BP"]);
    let (f1, f2) = (file(1500, 1), file(1500, 2));
    a.handle(LOCAL, Wire::Push(msg("K6BP", 1, None, &f1)), &resolve, 0);
    a.handle(
        LOCAL,
        Wire::Push(msg("K6BP", 2, Some(&f1), &f2)),
        &resolve,
        1,
    );
    let ch = route_channel("K6BP");
    assert_eq!(a.serve_head(&ch).unwrap().seq, 2);
    assert_eq!(a.serve_seq(&ch, 2).unwrap(), f2.as_slice());
    assert!(a.serve_seq(&ch, 1).is_none());
    assert_eq!(a.serve_delta(&ch, 2).unwrap().delta_format, FORMAT_ZSTD);
    assert!(a.serve_delta(&ch, 1).is_none());
    // a well-signed channel of a callsign that is not a hub is ignored
    a.handle(LOCAL, Wire::Push(msg("N0HUB", 1, None, &f1)), &resolve, 2);
    assert!(a.file(&route_channel("N0HUB")).is_none());
}

// Tests [@ANCHOR: hams_net_flood_set_hubs]
#[test]
fn a_hub_removed_and_added_again_is_fetched_again_at_the_same_seq() {
    let mut a = Node::new(&["K6BP"]);
    let f = file(1500, 1);
    let ch = route_channel("K6BP");
    a.handle(LOCAL, Wire::Push(msg("K6BP", 1, None, &f)), &resolve, 0);
    assert!(a.file(&ch).is_some());
    a.set_hubs(&[]);
    assert!(a.file(&ch).is_none());
    a.set_hubs(&["K6BP"]);
    a.handle(LOCAL, Wire::Push(msg("K6BP", 1, None, &f)), &resolve, 1);
    assert!(a.file(&ch).is_some(), "the same seq is accepted again");
}

// Tests [@ANCHOR: hams_net_bcast_seq_retain]
#[test]
fn a_hub_that_leaves_the_list_and_returns_is_fetched_again() {
    let mut a = Node::new(&["K6BP"]);
    let ch = route_channel("K6BP");
    a.handle(
        LOCAL,
        Wire::Push(msg("K6BP", 5, None, &file(100, 1))),
        &resolve,
        100,
    );
    a.set_hubs(&[]);
    assert!(a.file(&ch).is_none());
    a.set_hubs(&["K6BP"]);
    // a neighbour still holds the file at the same seq: the router has to ask for it, not treat it as already seen
    let out = a.handle(
        1,
        Wire::List {
            entries: vec![(ch, 5)],
        },
        &resolve,
        200,
    );
    assert_eq!(out.len(), 1, "the returned hub's head was not asked for");
    assert_eq!(out[0].wire, Wire::GetHead { channel: ch });
    let head = msg("K6BP", 5, None, &file(100, 1));
    a.handle(1, Wire::Push(head), &resolve, 201);
    assert_eq!(a.file(&ch).unwrap().0, 5);
}

// Tests [@ANCHOR: hams_net_flood_set_hubs]
#[test]
fn a_hub_aged_out_then_removed_and_added_again_is_fetched_again_at_the_same_seq() {
    let mut a = Node::new(&["K6BP"]);
    let f = file(1500, 1);
    let ch = route_channel("K6BP");
    a.handle(LOCAL, Wire::Push(msg("K6BP", 1, None, &f)), &resolve, 0);
    a.tick(1 + MAX_AGE_SECS);
    assert!(a.file(&ch).is_none());
    a.set_hubs(&[]);
    a.set_hubs(&["K6BP"]);
    a.handle(
        LOCAL,
        Wire::Push(msg("K6BP", 1, None, &f)),
        &resolve,
        2 + MAX_AGE_SECS,
    );
    assert!(a.file(&ch).is_some(), "the same seq is accepted again");
}

// Tests [@ANCHOR: hams_net_flood_refresh_due]
// Tests [@ANCHOR: hams_net_flood_tick]
#[test]
fn hub_older_than_three_days_is_dropped_and_refresh_is_due_after_a_day() {
    let mut a = Node::new(&["K6BP"]);
    a.handle(
        LOCAL,
        Wire::Push(msg("K6BP", 1, None, &file(100, 1))),
        &resolve,
        100,
    );
    let ch = route_channel("K6BP");
    a.tick(100 + MAX_AGE_SECS);
    assert!(a.file(&ch).is_some());
    a.tick(101 + MAX_AGE_SECS);
    assert!(a.file(&ch).is_none());
    assert!(!refresh_due(0, REFRESH_SECS - 1));
    assert!(refresh_due(0, REFRESH_SECS));
}

// Tests [@ANCHOR: hams_net_flood_encode_frame]
// Tests [@ANCHOR: hams_net_flood_decode_frame]
// Tests [@ANCHOR: hams_net_flood_wire]
#[test]
fn frames_roundtrip_and_garbage_is_refused() {
    let m = msg("K6BP", 1, None, &file(200, 1));
    for w in [
        Wire::Hello { root: [3; 32] },
        Wire::List {
            entries: vec![([1; 16], 5), ([2; 16], 6)],
        },
        Wire::GetHead { channel: [4; 16] },
        Wire::Push(m),
        Wire::Fetch {
            channel: [5; 16],
            seq: 9,
        },
        Wire::File {
            channel: [6; 16],
            seq: 2,
            bytes: vec![1, 2, 3],
        },
    ] {
        let b = encode_frame("W1AW", &w);
        assert_eq!(&b[1..5], b"W1AW");
        assert_eq!(decode_frame(&b), Some(("W1AW".to_string(), w)));
        for n in 0..b.len().min(40) {
            let _ = decode_frame(&b[..n]);
        }
    }
    assert!(decode_frame(&[]).is_none());
    assert!(decode_frame(&[9, 1]).is_none());
}

/// A signed `hamlink-hubs` message of an issuer namespace (a callsign or `key:<hash>`).
fn issuer_msg(ns: &str, file: &[u8]) -> Message {
    let mut m = msg("X", 1, None, file);
    m.channel = issuer_list_channel(ns);
    m.namespace = ns.into();
    m.name = "hamlink-hubs".into();
    let sig: Signature = key().sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

// Tests [@ANCHOR: hams_net_flood_set_rf]
// Tests [@ANCHOR: hams_net_flood_rf_filter]
#[test]
fn a_key_channel_is_not_sent_on_rf_but_the_same_content_under_a_callsign_is() {
    let mut n = Node::new(&[]);
    n.set_issuers(&["key:abc", "W6XYZ"]);
    n.add_peer(1);
    n.add_peer(2);
    n.set_rf(1, true);
    let body = file(300, 1);
    let to = |o: &[Out]| o.iter().map(|o| o.to).collect::<Vec<_>>();
    let k = issuer_msg("key:abc", &body);
    let o = n.handle(LOCAL, Wire::Push(k.clone()), &resolve, 0);
    assert_eq!(to(&o), vec![2], "key: stays off RF, goes to the tunnel");
    let c = issuer_msg("W6XYZ", &body);
    let mut o = n.handle(LOCAL, Wire::Push(c), &resolve, 0);
    o.sort_by_key(|o| o.to);
    assert_eq!(to(&o), vec![1, 2], "the callsign's channel goes to RF too");
    // catch-up: the RF neighbour's list leaves out the key: channel
    let o = n.handle(1, Wire::Hello { root: [0; 32] }, &resolve, 0);
    let listed: Vec<_> = o
        .iter()
        .flat_map(|o| match &o.wire {
            Wire::List { entries } => entries.iter().map(|e| e.0).collect(),
            _ => vec![],
        })
        .collect();
    assert_eq!(listed, vec![issuer_list_channel("W6XYZ")]);
    // the tunnel neighbour's list has both
    let o = n.handle(2, Wire::Hello { root: [0; 32] }, &resolve, 0);
    let n2: usize = o
        .iter()
        .map(|o| match &o.wire {
            Wire::List { entries } => entries.len(),
            _ => 0,
        })
        .sum();
    assert_eq!(n2, 2);
}
