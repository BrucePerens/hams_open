//! The netlink queue message reader.
use hams_flow_inspect::nfq::parse_queued;

fn attr(out: &mut Vec<u8>, kind: u16, data: &[u8]) {
    out.extend_from_slice(&((data.len() + 4) as u16).to_ne_bytes());
    out.extend_from_slice(&kind.to_ne_bytes());
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn packet(id: u32, mark: u32, ip: &[u8]) -> Vec<u8> {
    let mut a = Vec::new();
    attr(&mut a, 1, &[&id.to_be_bytes()[..], &[8, 0, 1]].concat());
    attr(&mut a, 3, &mark.to_be_bytes());
    attr(&mut a, 10, ip);
    let mut m = Vec::new();
    m.extend_from_slice(&((20 + a.len()) as u32).to_ne_bytes());
    m.extend_from_slice(&((3u16 << 8).to_ne_bytes()));
    m.extend_from_slice(&[0; 10]);
    m.extend_from_slice(&[0, 0, 0, 97]);
    m.extend_from_slice(&a);
    m
}

// Tests [@ANCHOR: hams_flow_inspect_parse_queued]
// Tests [@ANCHOR: hams_flow_inspect_main]
// Tests [@ANCHOR: hams_flow_inspect_run_loop]
// Tests [@ANCHOR: hams_flow_inspect_write_counts]
// Tests [@ANCHOR: hams_flow_inspect_queue_config]
// Tests [@ANCHOR: hams_flow_inspect_queue_open]
// Tests [@ANCHOR: hams_flow_inspect_queue_recv]
// Tests [@ANCHOR: hams_flow_inspect_queue_send]
// Tests [@ANCHOR: hams_flow_inspect_queue_verdict]
// Tests [@ANCHOR: hams_flow_inspect_nl_attr]
// Tests [@ANCHOR: hams_flow_inspect_nl_message]
#[test]
fn two_queued_packets_in_one_datagram_are_read_with_their_ids_marks_and_bytes() {
    let mut d = packet(7, 0x55, &[0x45, 1, 2, 3, 4]);
    d.extend(packet(8, 0, &[0x60, 9]));
    let q = parse_queued(&d);
    assert_eq!(q.len(), 2);
    assert_eq!(
        (q[0].id, q[0].mark, q[0].ip),
        (7, 0x55, &[0x45, 1, 2, 3, 4][..])
    );
    assert_eq!((q[1].id, q[1].mark, q[1].ip), (8, 0, &[0x60, 9][..]));
}

#[test]
fn a_cut_short_or_foreign_message_yields_nothing() {
    let d = packet(1, 0, &[0x45; 30]);
    assert!(parse_queued(&d[..d.len() - 3]).is_empty());
    assert!(parse_queued(&[1, 2, 3]).is_empty());
    let mut other = d.clone();
    other[5] = 4; // a different subsystem
    assert!(parse_queued(&other).is_empty());
}
