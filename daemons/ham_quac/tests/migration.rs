//! Changes of address during a connection (HAM-0029 sections 3.2 and 7.6): the client and the server move, and copies, replays and late
//! packets try to move the path.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use ham_quac::band::{CLIENT_ADDR, SERVER_ADDR};
use ham_quac::peer::{ClientConn, Event, Server, PATH_LIMIT};
use ham_quac::recovery::{EXEMPT_BYTES, EXEMPT_PACKETS};

const BIG: usize = 900;

/// A connection to a server that answers every request with `BIG` bytes: the world, the connection and the server.
fn connected(resumed: bool) -> (World, Server, Box<ClientConn>) {
    let mut w = world();
    let mut server = Server::new(
        w.sid.clone(),
        w.pki.trust(),
        &[SERVER_NAME],
        NOW - 86400,
        |req| {
            let mut r = req.to_vec();
            r.resize(BIG.max(r.len()), b'.');
            r
        },
    );
    let mut conn = open(&mut w, &mut server, NOW);
    if resumed {
        w.client.keep_ticket(&conn, NOW);
        conn = open(&mut w, &mut server, NOW + 10);
        assert!(conn.resumed);
    }
    (w, server, conn)
}

fn open(w: &mut World, server: &mut Server, now: u64) -> Box<ClientConn> {
    let (mut p, pk) = w.client.open(SERVER_NAME, b"", now);
    let flight = server.handle(CLIENT_ADDR, &pk[0], now);
    let Event::Established(mut conn) = w.client.on_packet(&mut p, &flight[0], now) else {
        panic!("not established")
    };
    for packet in &flight[1..] {
        conn.on_data(SERVER_ADDR, packet).unwrap();
    }
    conn
}

/// Deliver a flight from `from`, then carry the exchange on until both ends are quiet; every server packet goes to `from`.
fn settle(server: &mut Server, conn: &mut ClientConn, from: u64, mut up: Vec<Vec<u8>>) {
    for _ in 0..8 {
        if up.is_empty() {
            return;
        }
        let mut down = Vec::new();
        for packet in std::mem::take(&mut up) {
            let (to, d) = server.handle_routed(from, &packet, NOW);
            if !d.is_empty() {
                assert_eq!(to, from);
            }
            down.extend(d);
        }
        for d in down {
            up.extend(conn.on_data(conn.peer().unwrap(), &d).unwrap());
        }
    }
    panic!("the path exchange does not end");
}

fn expected(request: &[u8]) -> Vec<u8> {
    let mut r = request.to_vec();
    r.resize(BIG.max(r.len()), b'.');
    r
}

// Tests [@ANCHOR: quac_peer_connection_id]
// Tests [@ANCHOR: quac_path_arrived]
// Tests [@ANCHOR: quac_path_frame]
// Tests [@ANCHOR: quac_path_seal]
// Tests [@ANCHOR: quac_client_conn_send_stream]
// Tests [@ANCHOR: quac_server_handle_routed]
// Tests [@ANCHOR: quac_server_add_conn]
// Tests [@ANCHOR: quac_channel_sealed_len]
#[test]
fn a_transfer_survives_a_move_at_every_packet_on_full_and_resumed_connections() {
    for resumed in [false, true] {
        let (_w, mut server, mut conn) = connected(resumed);
        let request: Vec<u8> = (0..4000u32).map(|i| (i % 251) as u8).collect();
        let parts: Vec<&[u8]> = request.chunks(100).collect();
        for (i, part) in parts.iter().enumerate() {
            let fin = i + 1 == parts.len();
            let p = conn.send_stream(1000, (i * 100) as u64, fin, part);
            settle(&mut server, &mut conn, 1000 + i as u64, p);
        }
        assert_eq!(conn.response(1000), Some(&expected(&request)[..]));
        assert_eq!(server.connections(1000 + parts.len() as u64 - 1), 1);
        // and then many requests, each from a new address
        for i in 0..30 {
            let (id, p) = conn.send_request(b"page");
            settle(&mut server, &mut conn, 2000 + i, p);
            assert_eq!(conn.response(id), Some(&expected(b"page")[..]));
        }
    }
}

// Tests [@ANCHOR: quac_path_seal]
#[test]
fn a_new_address_gets_at_most_three_times_what_it_sent_until_it_answers_the_challenge() {
    let (_w, mut server, mut conn) = connected(false);
    let (id, p) = conn.send_request(b"page");
    let p = p[0].clone();
    let (to, down) = server.handle_routed(50, &p, NOW);
    assert_eq!(to, 50);
    let sent: usize = down.iter().map(Vec::len).sum();
    assert!(sent > 0 && sent <= PATH_LIMIT * p.len());
    // the answer of the address releases the held response
    let answer = conn.on_data(SERVER_ADDR, &down[0]).unwrap().remove(0);
    assert_eq!(conn.response(id), None);
    let (_, rest) = server.handle_routed(50, &answer, NOW);
    assert!(rest.iter().map(Vec::len).sum::<usize>() > PATH_LIMIT * p.len() / 2);
    conn.on_data(SERVER_ADDR, &rest[0]).unwrap();
    assert_eq!(conn.response(id), Some(&expected(b"page")[..]));
}

// Tests [@ANCHOR: quac_path_arrived]
// Tests [@ANCHOR: quac_path_frame]
#[test]
fn a_later_move_replaces_the_pending_challenge() {
    let (_w, mut server, mut conn) = connected(false);
    let (id, p) = conn.send_request(b"page");
    let (_, down) = server.handle_routed(50, &p[0], NOW);
    let old_answer = conn.on_data(SERVER_ADDR, &down[0]).unwrap().remove(0);
    // the client moves again before the answer leaves: the old answer arrives from the second address
    let (to, down) = server.handle_routed(60, &old_answer, NOW);
    assert_eq!(to, 60);
    assert!(down[0].len() <= PATH_LIMIT * old_answer.len(), "still held");
    let answer = conn.on_data(SERVER_ADDR, &down[0]).unwrap().remove(0);
    let (_, rest) = server.handle_routed(60, &answer, NOW);
    conn.on_data(SERVER_ADDR, &rest[0]).unwrap();
    assert_eq!(conn.response(id), Some(&expected(b"page")[..]));
}

// Tests [@ANCHOR: quac_path_arrived]
// Tests [@ANCHOR: quac_server_on_data]
#[test]
fn a_spoofed_copy_gets_little_and_the_next_genuine_packet_brings_the_path_back() {
    let (_w, mut server, mut conn) = connected(false);
    let (id, p) = conn.send_request(b"page");
    let p = p[0].clone();
    // the copy overtakes the original
    let (to, down) = server.handle_routed(999, &p, NOW);
    assert_eq!(to, 999);
    assert!(down.iter().map(Vec::len).sum::<usize>() <= PATH_LIMIT * p.len());
    assert!(server.handle(CLIENT_ADDR, &p, NOW).is_empty());
    assert_eq!(server.connections(999), 1);
    // the client never saw the challenge; its next packet moves the path home, challenged in turn, and the response follows
    let ping = conn.ping();
    settle(&mut server, &mut conn, CLIENT_ADDR, ping);
    assert_eq!(server.connections(CLIENT_ADDR), 1);
    assert_eq!(conn.response(id), Some(&expected(b"page")[..]));
}

// Tests [@ANCHOR: quac_channel_open]
// Tests [@ANCHOR: quac_path_arrived]
#[test]
fn a_replay_and_a_late_older_packet_never_move_the_path() {
    let (_w, mut server, mut conn) = connected(false);
    let early = conn.ping().remove(0);
    let late = conn.ping().remove(0);
    settle(&mut server, &mut conn, 50, vec![late.clone()]);
    // a replay from elsewhere
    assert!(server.handle(999, &late, NOW).is_empty());
    assert_eq!(server.connections(50), 1);
    // an older packet, not yet seen, arrives after the move: it is taken, and the path stays
    let (to, _) = server.handle_routed(CLIENT_ADDR, &early, NOW);
    assert_eq!(to, 50);
    assert_eq!(server.connections(50), 1);
    // a changed identifier finds no connection
    let mut wrong = conn.ping().remove(0);
    wrong[1] ^= 1;
    assert!(server.handle(999, &wrong, NOW).is_empty());
    assert_eq!(server.connections(999), 0);
}

// Tests [@ANCHOR: quac_client_conn_on_data]
// Tests [@ANCHOR: quac_client_conn_ping]
#[test]
fn the_client_follows_a_server_that_moves_and_limits_what_it_sends_there() {
    let (_w, mut server, mut conn) = connected(false);
    let (_, p) = conn.send_request(b"page");
    let down = server.handle(CLIENT_ADDR, &p[0], NOW);
    conn.on_data(77, &down[0]).unwrap();
    assert_eq!(conn.peer(), Some(77));
    // a request far over three times the bytes of that one packet waits behind the challenge
    let big = vec![b'q'; 4000];
    let (id, held) = conn.send_request(&big);
    assert!(held.iter().map(Vec::len).sum::<usize>() <= PATH_LIMIT * down[0].len());
    let mut answer = Vec::new();
    for p in &held {
        answer.extend(server.handle(CLIENT_ADDR, p, NOW));
    }
    let body = conn.on_data(77, &answer[0]).unwrap();
    assert!(held.iter().chain(&body).map(Vec::len).sum::<usize>() > big.len());
    assert!(body.iter().all(|p| p.len() <= 1200));
    let mut reply = Vec::new();
    for p in &body {
        reply.extend(server.handle(CLIENT_ADDR, p, NOW));
    }
    for r in &reply {
        conn.on_data(77, r).unwrap();
    }
    assert_eq!(conn.response(id), Some(&big[..]));
}

// Tests [@ANCHOR: quac_flow_control]
// Tests [@ANCHOR: quac_flow_moved]
#[test]
fn beyond_the_limit_only_a_few_small_packets_go_to_an_unproven_address() {
    let (_w, mut server, mut conn) = connected(false);
    let (_, p) = conn.send_request(b"page");
    let down = server.handle(CLIENT_ADDR, &p[0], NOW);
    // a copy of the server's packet comes from a stranger's address, and the client goes on having reasons to speak
    conn.on_data(77, &down[0]).unwrap();
    let spent: usize = conn
        .send_request(&[b'q'; 4000])
        .1
        .iter()
        .map(Vec::len)
        .sum();
    // its timers, until it gives the connection up
    let (mut now, mut probes) = (0, 0);
    while !conn.is_dead() {
        probes += conn.poll(now).iter().map(Vec::len).sum::<usize>();
        now += 1000;
    }
    let beyond = usize::from(EXEMPT_PACKETS) * EXEMPT_BYTES;
    assert!(probes > 0);
    assert!(spent + probes <= PATH_LIMIT * down[0].len() + beyond);
}
