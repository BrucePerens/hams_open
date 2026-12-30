//! RF tap (HAM-0031): pcapng blocks and the bounded in-memory buffer between capture and the collectors.
pub mod redact;

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// pcapng link type "raw IP": each packet starts at its IPv4 or IPv6 header.
pub const LINKTYPE_RAW: u16 = 101;
/// Largest packet kept.
pub const SNAPLEN: usize = 65535;

// [@ANCHOR: hams_rf_tap_option]
fn option(out: &mut Vec<u8>, code: u16, value: &[u8]) {
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(&(value.len() as u16).to_le_bytes());
    out.extend_from_slice(value);
    out.resize(out.len().next_multiple_of(4), 0);
}

// [@ANCHOR: hams_rf_tap_block]
fn block(kind: u32, body: &[u8]) -> Vec<u8> {
    let len = (body.len() + 12) as u32;
    let mut out = Vec::with_capacity(len as usize);
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(body);
    out.extend_from_slice(&len.to_le_bytes());
    out
}

/// The start of a stream: the section header, then one interface description per radio interface
/// (`if_name` = the interface, `if_description` = the node's call sign).
// [@ANCHOR: hams_rf_tap_header]
pub fn header(callsign: &str, ifaces: &[String]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0x1A2B_3C4Du32.to_le_bytes());
    body.extend_from_slice(&1u16.to_le_bytes());
    body.extend_from_slice(&0u16.to_le_bytes());
    body.extend_from_slice(&u64::MAX.to_le_bytes());
    let mut out = block(0x0A0D_0D0A, &body);
    for name in ifaces {
        let mut body = Vec::new();
        body.extend_from_slice(&LINKTYPE_RAW.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(&(SNAPLEN as u32).to_le_bytes());
        option(&mut body, 2, name.as_bytes());
        option(&mut body, 3, callsign.as_bytes());
        option(&mut body, 0, &[]);
        out.extend(block(1, &body));
    }
    out
}

// [@ANCHOR: hams_rf_tap_packet]
/// One captured packet.
#[derive(Debug, Clone)]
pub struct Packet {
    /// Index of the interface in the node's list.
    pub iface: u32,
    /// Microseconds since 1970-01-01 UTC.
    pub micros: u64,
    /// Sent by this node onto the radio (else received from it).
    pub outbound: bool,
    /// Packets the kernel dropped from the capture just before this one.
    pub lost: u64,
    /// Something in `data` was masked (`redact`).
    pub redacted: bool,
    /// The IP packet.
    pub data: Vec<u8>,
}

/// An Enhanced Packet Block; `dropped` is the number of packets missing from the stream just before it.
// [@ANCHOR: hams_rf_tap_packet_block]
pub fn packet_block(p: &Packet, dropped: u64) -> Vec<u8> {
    let mut body = Vec::with_capacity(p.data.len() + 48);
    for word in [
        p.iface,
        (p.micros >> 32) as u32,
        p.micros as u32,
        p.data.len() as u32,
        p.data.len() as u32,
    ] {
        body.extend_from_slice(&word.to_le_bytes());
    }
    body.extend_from_slice(&p.data);
    body.resize(body.len().next_multiple_of(4), 0);
    let direction: u32 = if p.outbound { 2 } else { 1 };
    option(&mut body, 2, &direction.to_le_bytes());
    if dropped > 0 {
        option(&mut body, 4, &dropped.to_le_bytes());
    }
    if p.redacted {
        option(&mut body, 1, b"redacted: Winlink login response");
    }
    option(&mut body, 0, &[]);
    block(6, &body)
}

// [@ANCHOR: hams_rf_tap_held]
#[derive(Default)]
struct Held {
    first: u64,
    bytes: usize,
    packets: VecDeque<Arc<Packet>>,
}

// [@ANCHOR: hams_rf_tap_ring]
/// Packets held for the collectors, in RAM only, never more than `limit` bytes: the oldest are dropped first.
/// Each packet has a sequence number; each collector keeps its own position.
pub struct Ring {
    limit: usize,
    held: Mutex<Held>,
    added: Condvar,
}

/// What one packet costs beyond its bytes.
const OVERHEAD: usize = 64;

impl Ring {
    /// An empty buffer of at most `limit` bytes.
    pub fn new(limit: usize) -> Ring {
        Ring {
            limit,
            held: Mutex::default(),
            added: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a packet; never waits for a collector.
    // [@ANCHOR: hams_rf_tap_ring_push]
    pub fn push(&self, p: Packet) {
        let mut h = self.lock();
        h.bytes += p.data.len() + OVERHEAD;
        h.packets.push_back(Arc::new(p));
        while h.bytes > self.limit {
            let Some(old) = h.packets.pop_front() else {
                break;
            };
            h.bytes -= old.data.len() + OVERHEAD;
            h.first += 1;
        }
        self.added.notify_all();
    }

    /// The packet at `seq`, or the oldest still held after it, with its sequence number and the number skipped.
    /// Waits up to `wait` when there is none yet.
    // [@ANCHOR: hams_rf_tap_ring_next]
    pub fn next(&self, seq: u64, wait: Duration) -> Option<(u64, u64, Arc<Packet>)> {
        let mut h = self.lock();
        if seq >= h.first + h.packets.len() as u64 && !wait.is_zero() {
            h = self
                .added
                .wait_timeout(h, wait)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let at = seq.max(h.first);
        let p = h.packets.get((at - h.first) as usize)?;
        Some((at, at - seq, Arc::clone(p)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(n: u8) -> Packet {
        Packet {
            iface: 0,
            micros: 0x1_0000_0002,
            outbound: n % 2 == 1,
            lost: 0,
            redacted: false,
            data: vec![n; 36],
        }
    }

    // Tests [@ANCHOR: hams_rf_tap_ring_push]
    // Tests [@ANCHOR: hams_rf_tap_ring_next]
    #[test]
    fn ring_drops_oldest_and_reports_the_gap() {
        let r = Ring::new(3 * (36 + OVERHEAD));
        assert!(r.next(0, Duration::from_millis(1)).is_none());
        for n in 0..5 {
            r.push(packet(n));
        }
        let (at, skipped, p) = r.next(0, Duration::ZERO).unwrap();
        assert_eq!((at, skipped, p.data[0]), (2, 2, 2));
        assert_eq!(r.next(4, Duration::ZERO).unwrap().1, 0);
        assert!(r.next(5, Duration::ZERO).is_none());
    }

    // Tests [@ANCHOR: hams_rf_tap_header]
    // Tests [@ANCHOR: hams_rf_tap_packet_block]
    #[test]
    fn blocks_are_aligned_and_carry_their_length() {
        let mut stream = header("K6BP", &["wlan0".into(), "ax0".into()]);
        let mut p = packet(1);
        p.redacted = true;
        p.data.push(9);
        stream.extend(packet_block(&p, 7));
        let mut kinds = Vec::new();
        let mut at = 0;
        while at < stream.len() {
            let word = |o: usize| u32::from_le_bytes(stream[o..o + 4].try_into().unwrap());
            let len = word(at + 4) as usize;
            assert_eq!(len % 4, 0);
            assert_eq!(word(at + len - 4) as usize, len);
            kinds.push(word(at));
            at += len;
        }
        assert_eq!(kinds, [0x0A0D_0D0A, 1, 1, 6]);
        let note = b"redacted: Winlink login response";
        assert!(stream.windows(note.len()).any(|w| w == note));
    }
}
