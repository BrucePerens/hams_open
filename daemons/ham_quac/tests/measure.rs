//! The measurement of HAM-0029 section 16.5 on the simulated band: the bytes and turnarounds of the opening of one request, full, with the
//! certificate cache, resumed, and ticket unknown then cache, at 300, 1200 and 9600 bits per second, checked against the RFC's table.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use ham_quac::band::{fetch, Band, Dir};

const RATES: [u32; 3] = [300, 1200, 9600];

struct Run {
    name: &'static str,
    up: usize,
    down: usize,
    turnarounds: usize,
}

fn run(w: &mut World, req: &[u8], now: u64) -> (Band, Option<Vec<u8>>) {
    let mut band = Band::new();
    let got = fetch(
        &mut band,
        &mut w.client,
        &mut w.server,
        SERVER_NAME,
        req,
        now,
    );
    (band, got)
}

fn rec(name: &'static str, b: &Band) -> Run {
    Run {
        name,
        up: b.opening_bytes(Dir::Up),
        down: b.opening_bytes(Dir::Down),
        turnarounds: b.turnarounds(),
    }
}

/// The four openings of the table, each for one request, in worlds of their own.
fn openings(req: &[u8]) -> Vec<Run> {
    let mut out = Vec::new();
    // full: the first contact, no ticket
    let mut w = world();
    let (b, got) = run(&mut w, req, NOW);
    assert!(got.is_some());
    out.push(rec("full", &b));
    // cache: both certificates held, no ticket issued
    let mut w = world();
    run(&mut w, req, NOW);
    let (b, got) = run(&mut w, req, NOW + 10);
    assert!(got.is_some());
    out.push(rec("cache", &b));
    // resumed
    let mut w = world();
    w.server.ticket_minutes = 10_080;
    run(&mut w, req, NOW);
    let (b, got) = run(&mut w, req, NOW + 10);
    assert!(got.is_some());
    out.push(rec("resumed", &b));
    // ticket unknown (the server lost its tickets, not its certificates), then the cache hello
    let mut w = world();
    w.server.ticket_minutes = 10_080;
    run(&mut w, req, NOW);
    w.server.forget_tickets();
    let (b, got) = run(&mut w, req, NOW + 10);
    assert!(got.is_some());
    out.push(rec("ticket unknown, then cache", &b));
    out
}

// Tests [@ANCHOR: quac_fetch]
// Tests [@ANCHOR: quac_band_opening_bytes]
// Tests [@ANCHOR: quac_server_issue_ticket]
#[test]
fn the_openings_measure_1505_283_82_and_349_bytes_and_their_airtime_matches_the_table() {
    let runs = openings(GET);
    let want = [
        (758, 747, 1),
        (151, 132, 1),
        (44, 38, 1),
        (44 + 151, 22 + 132, 2),
    ];
    println!("\n| opening | client hello | server hello | total | turnarounds | 300 bps | 1200 bps | 9600 bps |\n|---|---|---|---|---|---|---|---|");
    for (r, (up, down, turns)) in runs.iter().zip(want) {
        assert_eq!(
            (r.up, r.down, r.turnarounds),
            (up, down, turns),
            "{}",
            r.name
        );
        let t: Vec<String> = RATES
            .iter()
            .map(|b| format!("{:.2} s", Band::airtime(r.up + r.down, *b)))
            .collect();
        println!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |",
            r.name,
            r.up,
            r.down,
            r.up + r.down,
            r.turnarounds,
            t[0],
            t[1],
            t[2]
        );
    }
    let total: Vec<usize> = runs.iter().map(|r| r.up + r.down).collect();
    assert_eq!(total, [1505, 283, 82, 349]);
    // the savings of the RFC, in seconds: cache against full, resumed against cache, resumed against full
    let saved = |a: usize, b: usize, bps: u32| Band::airtime(a - b, bps);
    for (bps, cache, resume, both) in [
        (300, 32.6, 5.4, 37.9),
        (1200, 8.1, 1.3, 9.5),
        (9600, 1.0, 0.17, 1.2),
    ] {
        let got = [
            saved(total[0], total[1], bps),
            saved(total[1], total[2], bps),
            saved(total[0], total[2], bps),
        ];
        for (g, w) in got.iter().zip([cache, resume, both]) {
            assert!(
                (g - w).abs() < 0.06,
                "{bps} bps: {g:.2} s against the RFC's {w}"
            );
        }
    }
}

// Tests [@ANCHOR: quac_fetch]
#[test]
fn the_ticket_frame_costs_11_bytes_on_a_cache_opening_and_a_small_exchange_matches_the_rfc_within_3_bytes(
) {
    // both certificates known, no ticket yet: the server's first flight carries the TICKET frame, 11 bytes
    let mut with = world();
    run(&mut with, GET, NOW);
    with.server.ticket_minutes = 10_080;
    let (b_with, _) = run(&mut with, GET, NOW + 10);
    let mut without = world();
    run(&mut without, GET, NOW);
    let (b_without, _) = run(&mut without, GET, NOW + 10);
    assert_eq!(b_with.opening_bytes(Dir::Up), 151);
    assert_eq!(b_with.opening_bytes(Dir::Down), 132);
    assert_eq!(b_with.total_bytes() - b_without.total_bytes(), 11);
    // a request of 100 bytes and a response of 100 bytes: the RFC counts 1722, 500 and 299 bytes for the whole exchange
    let mut req = b"GET /".to_vec();
    req.resize(96, b'a');
    req.extend_from_slice(b"\r\n\r\n");
    assert_eq!(req.len(), 101 - 1);
    let mut sizes = Vec::new();
    for (tickets, warm) in [(false, false), (false, true), (true, true)] {
        let mut w = world();
        w.server.ticket_minutes = if tickets { 10_080 } else { 0 };
        if warm {
            run(&mut w, &req, NOW);
        }
        let (b, got) = run(&mut w, &req, NOW + 10);
        assert!(got.is_some());
        sizes.push(b.total_bytes());
    }
    println!(
        "whole exchange, 100-byte request: full {} cache {} resumed {} (RFC 1722, 500, 299)",
        sizes[0], sizes[1], sizes[2]
    );
    // the response here is the 6 bytes of the test server; the RFC adds 100 bytes of response and 17 of overhead
    let rfc = [1722usize, 500, 299];
    for (got, want) in sizes.iter().zip(rfc) {
        let est = got + 100 - 6;
        assert!(
            est.abs_diff(want) <= 3,
            "{est} bytes against the RFC's {want}"
        );
    }
}
