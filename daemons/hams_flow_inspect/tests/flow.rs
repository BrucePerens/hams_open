//! Flow handling: whole flows made of IPv4 packets, with the captured bytes of tests/fixtures as payload.
#![allow(clippy::unwrap_used)]
use hams_flow_inspect::flow::{Decision, Inspector, MAX_FLOWS};
use std::time::{Duration, Instant};

fn fx(name: &str) -> Vec<u8> {
    let p = format!("{}/tests/fixtures/{name}.hex", env!("CARGO_MANIFEST_DIR"));
    let s = std::fs::read_to_string(p).unwrap();
    (0..s.trim().len() / 2)
        .map(|i| u8::from_str_radix(&s.trim()[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

const SYN: u8 = 2;
const ACK: u8 = 0x10;
const RST: u8 = 4;

fn ip(proto: u8, src: [u8; 4], dst: [u8; 4], l4: &[u8]) -> Vec<u8> {
    let mut p = vec![0x45, 0, 0, 0, 0, 0, 0x40, 0, 64, proto, 0, 0];
    p.extend_from_slice(&src);
    p.extend_from_slice(&dst);
    p.extend_from_slice(l4);
    p
}

/// A TCP packet from the client (10.0.0.1:40000) or the server (10.0.0.2:port).
fn tcp(from_client: bool, port: u16, seq: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    let (s, d, sp, dp) = if from_client {
        ([10, 0, 0, 1], [10, 0, 0, 2], 40000, port)
    } else {
        ([10, 0, 0, 2], [10, 0, 0, 1], port, 40000)
    };
    let mut h = Vec::new();
    h.extend_from_slice(&u16::to_be_bytes(sp));
    h.extend_from_slice(&u16::to_be_bytes(dp));
    h.extend_from_slice(&seq.to_be_bytes());
    h.extend_from_slice(&[0; 4]);
    h.push(0x50);
    h.push(flags);
    h.extend_from_slice(&[0xff, 0xff, 0, 0, 0, 0]);
    h.extend_from_slice(data);
    ip(6, s, d, &h)
}

fn udp(sp: u16, dp: u16, data: &[u8]) -> Vec<u8> {
    let mut h = Vec::new();
    h.extend_from_slice(&sp.to_be_bytes());
    h.extend_from_slice(&dp.to_be_bytes());
    h.extend_from_slice(&((8 + data.len()) as u16).to_be_bytes());
    h.extend_from_slice(&[0, 0]);
    h.extend_from_slice(data);
    ip(17, [10, 0, 0, 1], [10, 0, 0, 2], &h)
}

/// The handshake of the three-way kind: SYN, SYN-ACK; the client's ISN is 1000 and the server's 5000.
fn open(i: &mut Inspector, port: u16, now: Instant) {
    assert_eq!(
        i.packet(&tcp(true, port, 1000, SYN, b""), now),
        Decision::Accept
    );
    assert_eq!(
        i.packet(&tcp(false, port, 5000, SYN | ACK, b""), now),
        Decision::Accept
    );
    assert_eq!(
        i.packet(&tcp(true, port, 1001, ACK, b""), now),
        Decision::Accept
    );
}

fn is_drop(d: Decision) -> bool {
    matches!(d, Decision::Drop(..))
}

// Tests [@ANCHOR: hams_flow_inspect_packet]
// Tests [@ANCHOR: hams_flow_inspect_parse_ip]
// Tests [@ANCHOR: hams_flow_inspect_decide]
// Tests [@ANCHOR: hams_flow_inspect_decide_udp]
// Tests [@ANCHOR: hams_flow_inspect_describe]
// Tests [@ANCHOR: hams_flow_inspect_addr_text]
// Tests [@ANCHOR: hams_flow_inspect_kind_name]
// Tests [@ANCHOR: hams_flow_inspect_kind_tcp_port]
#[test]
fn an_rfc9150_tls_flow_passes_and_is_marked_when_the_server_hello_is_in() {
    let (mut i, now) = (Inspector::new(), Instant::now());
    open(&mut i, 8443, now);
    assert_eq!(
        i.packet(&tcp(true, 8443, 1001, ACK, &fx("client_hello_9150")), now),
        Decision::Accept
    );
    let sh = fx("server_hello_9150");
    assert_eq!(
        i.packet(&tcp(false, 8443, 5001, ACK, &sh), now),
        Decision::AcceptMark
    );
    // a packet that was already queued when the mark was set still passes
    let after = 1001 + fx("client_hello_9150").len() as u32;
    assert_eq!(
        i.packet(&tcp(true, 8443, after, ACK, b""), now),
        Decision::AcceptMark
    );
    assert_eq!(i.counts["passed"], 1);
}

#[test]
fn a_real_openssl_client_hello_is_dropped_and_so_is_the_rest_of_the_flow() {
    let (mut i, now) = (Inspector::new(), Instant::now());
    open(&mut i, 8443, now);
    let ch = fx("client_hello_trim");
    assert_eq!(
        i.packet(&tcp(true, 8443, 1001, ACK, &ch), now),
        Decision::Drop("tls", "bad content")
    );
    assert_eq!(
        i.packet(&tcp(true, 8443, 1001, ACK, &ch), now),
        Decision::Drop("tls", "bad flow")
    );
    assert_eq!(
        i.packet(&tcp(false, 8443, 5001, ACK, &fx("server_hello_9150")), now),
        Decision::Drop("tls", "bad flow")
    );
    assert_eq!(i.counts["dropped_tls_bad_content"], 1);
}

#[test]
fn a_real_openssl_server_hello_is_dropped() {
    let (mut i, now) = (Inspector::new(), Instant::now());
    open(&mut i, 8443, now);
    assert_eq!(
        i.packet(&tcp(true, 8443, 1001, ACK, &fx("client_hello_9150")), now),
        Decision::Accept
    );
    assert_eq!(
        i.packet(&tcp(false, 8443, 5001, ACK, &fx("server_hello_trim")), now),
        Decision::Drop("tls", "bad content")
    );
}

#[test]
fn a_hello_in_three_segments_is_read_whole_and_a_bad_second_segment_is_dropped() {
    let (mut i, now) = (Inspector::new(), Instant::now());
    open(&mut i, 8443, now);
    let ch = fx("client_hello_9150");
    let (a, b, c) = (&ch[..20], &ch[20..60], &ch[60..]);
    assert_eq!(
        i.packet(&tcp(true, 8443, 1001, ACK, a), now),
        Decision::Accept
    );
    assert_eq!(
        i.packet(&tcp(true, 8443, 1021, ACK, b), now),
        Decision::Accept
    );
    assert_eq!(
        i.packet(&tcp(true, 8443, 1061, ACK, c), now),
        Decision::Accept
    );
    let mut j = Inspector::new();
    open(&mut j, 8443, now);
    let bad = fx("client_hello_trim");
    assert_eq!(
        j.packet(&tcp(true, 8443, 1001, ACK, &bad[..20]), now),
        Decision::Accept
    );
    assert!(is_drop(
        j.packet(&tcp(true, 8443, 1021, ACK, &bad[20..300]), now)
    ));
}

#[test]
fn a_segment_ahead_of_the_expected_one_is_dropped_and_a_retransmission_passes() {
    let (mut i, now) = (Inspector::new(), Instant::now());
    open(&mut i, 8443, now);
    let ch = fx("client_hello_9150");
    assert_eq!(
        i.packet(&tcp(true, 8443, 1101, ACK, &ch[20..40]), now),
        Decision::Drop("tls", "out of order")
    );
    assert_eq!(
        i.packet(&tcp(true, 8443, 1001, ACK, &ch[..20]), now),
        Decision::Accept
    );
    assert_eq!(
        i.packet(&tcp(true, 8443, 1001, ACK, &ch[..20]), now),
        Decision::Accept
    );
    assert_eq!(
        i.packet(&tcp(true, 8443, 1001, ACK, &ch[..30]), now),
        Decision::Accept,
        "partly new bytes are read"
    );
}

#[test]
fn a_packet_of_a_flow_the_inspector_never_saw_start_is_dropped() {
    let mut i = Inspector::new();
    assert_eq!(
        i.packet(
            &tcp(true, 8443, 1001, ACK, &fx("client_hello_9150")),
            Instant::now()
        ),
        Decision::Drop("-", "no state")
    );
}

#[test]
fn ssh_with_none_in_both_kexinits_passes_and_real_ssh_is_dropped() {
    let (mut i, now) = (Inspector::new(), Instant::now());
    open(&mut i, 2022, now);
    assert_eq!(
        i.packet(&tcp(true, 2022, 1001, ACK, &fx("ssh_client_none")), now),
        Decision::Accept
    );
    assert_eq!(
        i.packet(&tcp(false, 2022, 5001, ACK, &fx("ssh_server_none")), now),
        Decision::AcceptMark
    );
    let mut j = Inspector::new();
    open(&mut j, 2022, now);
    assert_eq!(
        j.packet(&tcp(true, 2022, 1001, ACK, &fx("ssh_client_none")), now),
        Decision::Accept
    );
    assert_eq!(
        j.packet(&tcp(false, 2022, 5001, ACK, &fx("ssh_server_trim")), now),
        Decision::Drop("ssh", "bad content")
    );
}

#[test]
fn tls_on_the_ssh_port_and_ssh_on_the_tls_port_are_dropped() {
    let (mut i, now) = (Inspector::new(), Instant::now());
    open(&mut i, 2022, now);
    assert!(is_drop(i.packet(
        &tcp(true, 2022, 1001, ACK, &fx("client_hello_9150")),
        now
    )));
    open(&mut i, 8443, now);
    assert!(is_drop(i.packet(
        &tcp(true, 8443, 1001, ACK, &fx("ssh_client_none")),
        now
    )));
}

#[test]
fn plain_http_passes_on_the_clients_start_and_tls_ssh_and_connect_are_dropped() {
    let (mut i, now) = (Inspector::new(), Instant::now());
    open(&mut i, 80, now);
    assert_eq!(
        i.packet(
            &tcp(true, 80, 1001, ACK, b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"),
            now
        ),
        Decision::AcceptMark
    );
    for bytes in [
        fx("client_hello_9150"),
        fx("ssh_client_none"),
        b"CONNECT a.example:443 HTTP/1.1\r\n\r\n".to_vec(),
    ] {
        let mut j = Inspector::new();
        open(&mut j, 80, now);
        assert_eq!(
            j.packet(&tcp(true, 80, 1001, ACK, &bytes), now),
            Decision::Drop("plain", "bad content")
        );
    }
}

#[test]
fn dns_datagrams_pass_and_are_marked_or_are_dropped() {
    let mut i = Inspector::new();
    let now = Instant::now();
    let q = [
        0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 3, b'w', b'w', b'w', 0, 0, 1, 0, 1,
    ];
    assert_eq!(i.packet(&udp(5353, 53, &q), now), Decision::AcceptMark);
    assert_eq!(
        i.packet(&udp(5353, 53, &fx("client_hello_9150")[..40]), now),
        Decision::Drop("dns", "bad content")
    );
    assert_eq!(
        i.packet(&udp(5353, 9999, &q), now),
        Decision::Drop("-", "unexpected port")
    );
}

#[test]
fn fragments_and_packets_that_do_not_parse_are_dropped() {
    let mut i = Inspector::new();
    let now = Instant::now();
    let mut frag = tcp(true, 8443, 1000, SYN, b"");
    frag[6] = 0x20;
    assert_eq!(i.packet(&frag, now), Decision::Drop("-", "fragment"));
    assert_eq!(
        i.packet(&[0x45, 0, 0], now),
        Decision::Drop("-", "unparsable")
    );
    assert_eq!(
        i.packet(&ip(1, [1, 1, 1, 1], [2, 2, 2, 2], &[8, 0, 0, 0]), now),
        Decision::Drop("-", "not tcp or udp")
    );
    assert_eq!(
        i.packet(&tcp(true, 9999, 1000, SYN, b""), now),
        Decision::Drop("-", "unexpected port")
    );
}

#[test]
fn the_flow_table_is_bounded_and_sweep_forgets_undecided_and_passed_flows() {
    let (mut i, now) = (Inspector::new(), Instant::now());
    for n in 0..MAX_FLOWS {
        let mut p = tcp(true, 8443, 1000, SYN, b"");
        p[20] = (n >> 8) as u8;
        p[21] = n as u8;
        assert_eq!(i.packet(&p, now), Decision::Accept);
    }
    assert_eq!(i.flows(), MAX_FLOWS);
    assert_eq!(
        i.packet(&tcp(true, 8443, 1000, SYN, b""), now),
        Decision::Drop("tls", "table full")
    );
    i.sweep(now + Duration::from_secs(29));
    assert_eq!(i.flows(), MAX_FLOWS);
    i.sweep(now + Duration::from_secs(31));
    assert_eq!(i.flows(), 0);
}

#[test]
fn a_reset_ends_the_flow() {
    let (mut i, now) = (Inspector::new(), Instant::now());
    open(&mut i, 8443, now);
    assert_eq!(
        i.packet(&tcp(true, 8443, 1001, RST, b""), now),
        Decision::Accept
    );
    assert_eq!(i.flows(), 0);
}

// Tests [@ANCHOR: hams_flow_inspect_sweep]
#[test]
fn a_bad_flow_is_held_for_a_minute_so_its_packets_stay_dropped() {
    let (mut i, now) = (Inspector::new(), Instant::now());
    open(&mut i, 8443, now);
    i.packet(&tcp(true, 8443, 1001, ACK, &fx("client_hello_trim")), now);
    i.sweep(now + Duration::from_secs(59));
    assert_eq!(i.flows(), 1);
    i.sweep(now + Duration::from_secs(61));
    assert_eq!(i.flows(), 0);
}

#[test]
fn broadcast_datagrams_are_judged_each_time_and_never_marked() {
    let mut i = Inspector::new();
    let now = Instant::now();
    let ask = b"HAMS-GOSSIP 7\n";
    assert_eq!(i.packet(&udp(5353, 8444, ask), now), Decision::Accept);
    assert_eq!(i.packet(&udp(8444, 5353, ask), now), Decision::Accept);
    assert_eq!(
        i.packet(&udp(5353, 8444, &fx("client_hello_9150")), now),
        Decision::Drop("bcast", "bad content")
    );
    assert_eq!(i.counts["dropped_bcast_bad_content"], 1);
}
