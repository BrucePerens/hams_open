// SPDX-License-Identifier: AGPL-3.0-or-later
//! What the tap masks (HAM-0031): the digits of a Winlink secure-login response (`;PR:`) and the hashes on a `;FW:` line, in a
//! TCP or UDP payload, become `X` in the copy, never in what is sent or delivered. The TCP or UDP checksum is adjusted to match.
use std::collections::VecDeque;

/// Original bytes of a flow kept, so a line split across segments, or resent, is still found.
const WINDOW: usize = 512;
const FLOWS: usize = 256;

/// Finds `;PR:` and its digits, and on a `;FW:` line what follows each `|` (the calls stay), and turns them into `X`.
// [@ANCHOR: hams_rf_tap_scan]
#[derive(Clone, Copy, Default)]
struct Scan(u8);

impl Scan {
    // [@ANCHOR: hams_rf_tap_scan_mask]
    fn mask(&mut self, data: &mut [u8]) -> bool {
        let mut masked = false;
        for b in data {
            // 1: ';'. 2, 3: ";P", ";PR". 4: ";PR:" and spaces. 5: its digits. 6, 7: ";F", ";FW".
            // 8: in a ";FW:" line. 9: in a hash on that line.
            let (next, hide) = match (self.0, *b) {
                (4 | 5, b'0'..=b'9') => (5, true),
                (4, b' ') => (4, false),
                (8 | 9, b'\r' | b'\n') => (0, false),
                (9, b' ') => (8, false),
                (9, _) => (9, true),
                (8, b'|') => (9, false),
                (8, _) => (8, false),
                (1, b'P') => (2, false),
                (2, b'R') => (3, false),
                (3, b':') => (4, false),
                (1, b'F') => (6, false),
                (6, b'W') => (7, false),
                (7, b':') => (8, false),
                (_, b';') => (1, false),
                _ => (0, false),
            };
            self.0 = next;
            if hide {
                *b = b'X';
                masked = true;
            }
        }
        masked
    }
}

/// The last bytes of one flow, the first of them at position `start` (a TCP sequence number, else a count).
// [@ANCHOR: hams_rf_tap_flow_struct]
struct Flow {
    key: Vec<u8>,
    start: u32,
    bytes: Vec<u8>,
}

/// Where the parts of an IP packet are.
// [@ANCHOR: hams_rf_tap_parts_struct]
struct Parts {
    /// Source and destination.
    addresses: Vec<u8>,
    protocol: u8,
    /// Start and end of what follows the IP headers.
    body: usize,
    end: usize,
    /// The fragment's offset in bytes and its identification, when it is one.
    fragment: Option<(u32, Vec<u8>)>,
}

// [@ANCHOR: hams_rf_tap_ip_parts]
fn parts(p: &[u8]) -> Option<Parts> {
    let be16 = |at: usize| Some(u16::from_be_bytes([*p.get(at)?, *p.get(at + 1)?]));
    let (addresses, protocol, body, end, fragment) = match p.first()? >> 4 {
        4 => {
            let flags = be16(6)?;
            let fragment = (flags & 0x3FFF != 0)
                .then(|| Some((u32::from(flags & 0x1FFF) * 8, p.get(4..6)?.to_vec())));
            (
                p.get(12..20)?.to_vec(),
                *p.get(9)?,
                usize::from(p[0] & 15) * 4,
                usize::from(be16(2)?),
                fragment.flatten(),
            )
        }
        6 => {
            let (mut next, mut at, mut fragment) = (*p.get(6)?, 40, None);
            loop {
                match next {
                    0 | 43 | 60 => {
                        let len = (usize::from(*p.get(at + 1)?) + 1) * 8;
                        next = *p.get(at)?;
                        at += len;
                    }
                    44 => {
                        let offset = u32::from(be16(at + 2)? & 0xFFF8);
                        fragment = Some((offset, p.get(at + 4..at + 8)?.to_vec()));
                        next = *p.get(at)?;
                        at += 8;
                        if offset != 0 {
                            break;
                        }
                    }
                    _ => break,
                }
            }
            let end = 40 + usize::from(be16(4)?);
            (p.get(8..40)?.to_vec(), next, at, end, fragment)
        }
        _ => return None,
    };
    let end = end.min(p.len());
    (body <= end).then_some(Parts {
        addresses,
        protocol,
        body,
        end,
        fragment,
    })
}

/// The masking state of one interface.
// [@ANCHOR: hams_rf_tap_redactor_struct]
#[derive(Default)]
pub struct Redactor {
    flows: VecDeque<Flow>,
}

impl Redactor {
    /// Masks `data`, which starts at position `at` of the flow `key` (None: it follows what was last seen).
    // [@ANCHOR: hams_rf_tap_flow_mask]
    fn flow(&mut self, key: Vec<u8>, at: Option<u32>, data: &mut [u8]) -> bool {
        let found = self.flows.iter().position(|f| f.key == key);
        let mut flow = found
            .and_then(|i| self.flows.remove(i))
            .unwrap_or_else(|| Flow {
                key,
                start: at.unwrap_or(0),
                bytes: Vec::new(),
            });
        let at = at.unwrap_or(flow.start.wrapping_add(flow.bytes.len() as u32));
        let mut skip = at.wrapping_sub(flow.start) as usize;
        if skip > flow.bytes.len() {
            flow.bytes.clear();
            flow.start = at;
            skip = 0;
        }
        let mut scan = Scan::default();
        scan.mask(&mut flow.bytes[..skip].to_vec());
        let end = (skip + data.len()).min(flow.bytes.len());
        flow.bytes.splice(skip..end, data.iter().copied());
        if flow.bytes.len() > WINDOW {
            let old = flow.bytes.len() - WINDOW;
            flow.bytes.drain(..old);
            flow.start = flow.start.wrapping_add(old as u32);
        }
        let masked = scan.mask(data);
        self.flows.push_back(flow);
        if self.flows.len() > FLOWS {
            self.flows.pop_front();
        }
        masked
    }

    /// Masks the copy of one IP packet in place; true when something was masked.
    // [@ANCHOR: hams_rf_tap_redact]
    pub fn redact(&mut self, packet: &mut [u8]) -> bool {
        let Some(ip) = parts(packet) else {
            return false;
        };
        if ip.protocol != 6 && ip.protocol != 17 {
            return false;
        }
        let body = &mut packet[ip.body..ip.end];
        let fragment_key = ip
            .fragment
            .as_ref()
            .map(|(_, id)| [&[b'f', ip.protocol], &ip.addresses[..], id].concat());
        // a later fragment has no TCP or UDP header
        if let (Some((offset @ 1.., _)), Some(key)) = (&ip.fragment, &fragment_key) {
            return self.flow(key.clone(), Some(*offset), body);
        }
        let (header, check, at) = if ip.protocol == 6 {
            let Some(h) = body.get(..20) else {
                return false;
            };
            let seq = u32::from_be_bytes([h[4], h[5], h[6], h[7]]);
            // a SYN takes one sequence number
            let at = seq.wrapping_add(u32::from(h[13] >> 1 & 1));
            (usize::from(h[12] >> 4) * 4, 16, Some(at))
        } else {
            (8, 6, None)
        };
        if header > body.len() || check + 2 > header {
            return false;
        }
        let key = [&[ip.protocol], &ip.addresses[..], &body[..4]].concat();
        let before = body.to_vec();
        let masked = self.flow(key, at, &mut body[header..]);
        if let Some(key) = fragment_key {
            // the next fragment goes on from here
            let tail = before.len().saturating_sub(WINDOW).max(header);
            self.flow(key, Some(tail as u32), &mut before[tail..].to_vec());
        }
        if masked {
            adjust_checksum(&before, body, check, ip.protocol == 17);
        }
        masked
    }
}

/// The Internet checksum at `at`, changed by the difference between `old` and `new` (RFC 1624).
// [@ANCHOR: hams_rf_tap_adjust_checksum]
fn adjust_checksum(old: &[u8], new: &mut [u8], at: usize, udp: bool) {
    let was = u16::from_be_bytes([old[at], old[at + 1]]);
    if udp && was == 0 {
        return;
    }
    let word = |b: &[u8]| u32::from(b[0]) << 8 | u32::from(*b.get(1).unwrap_or(&0));
    let mut sum = u32::from(!was);
    for (o, n) in old.chunks(2).zip(new.chunks(2)) {
        if o != n {
            sum += (!word(o) & 0xFFFF) + word(n);
        }
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    let mut now = !(sum as u16);
    if udp && now == 0 {
        now = 0xFFFF;
    }
    new[at..at + 2].copy_from_slice(&now.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(data: &[u8]) -> u16 {
        let mut s: u32 = data
            .chunks(2)
            .map(|c| u32::from(c[0]) << 8 | u32::from(*c.get(1).unwrap_or(&0)))
            .sum();
        while s >> 16 != 0 {
            s = (s & 0xFFFF) + (s >> 16);
        }
        !(s as u16)
    }

    /// An IPv4 or IPv6 packet with a TCP or UDP payload and a correct checksum.
    fn packet(v6: bool, protocol: u8, seq: u32, payload: &[u8]) -> Vec<u8> {
        let (header, check) = if protocol == 6 { (20, 16) } else { (8, 6) };
        let mut l4 = vec![0u8; header];
        l4[..4].copy_from_slice(&[0x80, 1, 0x22, 0x44]);
        if protocol == 6 {
            l4[4..8].copy_from_slice(&seq.to_be_bytes());
            l4[12] = 0x50;
        } else {
            l4[4..6].copy_from_slice(&((8 + payload.len()) as u16).to_be_bytes());
        }
        l4.extend_from_slice(payload);
        let mut ip = if v6 {
            let mut h = vec![0x60, 0, 0, 0, 0, l4.len() as u8, protocol, 64];
            h.extend([7u8; 32]);
            h
        } else {
            let mut h = vec![
                0x45,
                0,
                0,
                (20 + l4.len()) as u8,
                0,
                1,
                0x40,
                0,
                64,
                protocol,
                0,
                0,
            ];
            h.extend([10, 0, 0, 1, 10, 0, 0, 2]);
            h
        };
        let c = checksum_of(&ip, &l4);
        l4[check..check + 2].copy_from_slice(&c.to_be_bytes());
        ip.extend(l4);
        ip
    }

    /// The checksum over the pseudo-header and `l4`.
    fn checksum_of(ip: &[u8], l4: &[u8]) -> u16 {
        let (addresses, protocol) = if ip[0] >> 4 == 6 {
            (&ip[8..40], ip[6])
        } else {
            (&ip[12..20], ip[9])
        };
        let mut all = addresses.to_vec();
        all.extend([0, protocol, 0, l4.len() as u8]);
        all.extend_from_slice(l4);
        sum(&all)
    }

    fn verified(p: &[u8]) -> bool {
        let at = if p[0] >> 4 == 6 { 40 } else { 20 };
        checksum_of(&p[..at], &p[at..]) == 0
    }

    // Tests [@ANCHOR: hams_rf_tap_scan]
    // Tests [@ANCHOR: hams_rf_tap_flow_struct]
    // Tests [@ANCHOR: hams_rf_tap_parts_struct]
    // Tests [@ANCHOR: hams_rf_tap_redactor_struct]
    // Tests [@ANCHOR: hams_rf_tap_redact]
    // Tests [@ANCHOR: hams_rf_tap_scan_mask]
    // Tests [@ANCHOR: hams_rf_tap_ip_parts]
    // Tests [@ANCHOR: hams_rf_tap_adjust_checksum]
    #[test]
    fn the_response_is_masked_and_the_checksum_still_holds() {
        for v6 in [false, true] {
            for protocol in [6, 17] {
                let mut p = packet(v6, protocol, 100, b";FW: K6BP\r;PR: 01234567\rFF\r");
                let length = p.len();
                assert!(Redactor::default().redact(&mut p));
                assert_eq!(p.len(), length);
                assert!(p.ends_with(b";FW: K6BP\r;PR: XXXXXXXX\rFF\r"));
                assert!(verified(&p), "v6 {v6} protocol {protocol}");
                let mut other = packet(v6, protocol, 100, b"PR 1234 ;PQ: 5678\r");
                let before = other.clone();
                assert!(!Redactor::default().redact(&mut other));
                assert_eq!(other, before);
            }
        }
    }

    // Tests [@ANCHOR: hams_rf_tap_scan_mask]
    #[test]
    fn the_hashes_on_a_forwarding_line_are_masked_and_the_calls_stay() {
        let mut p = packet(
            false,
            6,
            5,
            b";FW: K6BP AB1CD|01234567 W1AW|89ABCDEF\r[x|1]\r",
        );
        assert!(Redactor::default().redact(&mut p));
        assert!(p.ends_with(b";FW: K6BP AB1CD|XXXXXXXX W1AW|XXXXXXXX\r[x|1]\r"));
        assert!(verified(&p));
    }

    // Tests [@ANCHOR: hams_rf_tap_flow_mask]
    #[test]
    fn a_line_split_across_segments_is_masked_also_when_resent() {
        let line = b"x\r;PR: 01234567\ry";
        for cut in 1..line.len() {
            let mut r = Redactor::default();
            let mut a = packet(false, 6, 1000, &line[..cut]);
            let mut b = packet(false, 6, 1000 + cut as u32, &line[cut..]);
            // resent from a different cut
            let mut again = packet(false, 6, 1000 + cut as u32 / 2, &line[cut / 2..]);
            r.redact(&mut a);
            r.redact(&mut b);
            r.redact(&mut again);
            let want = b"x\r;PR: XXXXXXXX\ry";
            assert_eq!(&a[40..], &want[..cut], "cut {cut}");
            assert_eq!(&b[40..], &want[cut..], "cut {cut}");
            assert_eq!(&again[40..], &want[cut / 2..], "cut {cut}");
            assert!(verified(&a) && verified(&b) && verified(&again));
        }
    }

    // Tests [@ANCHOR: hams_rf_tap_flow_mask]
    #[test]
    fn a_line_split_across_ip_fragments_is_masked() {
        let whole = packet(false, 17, 0, b";PR: 01234567\r");
        let fragment = |offset: usize, data: &[u8], more: bool| {
            let mut p = whole[..20].to_vec();
            p[2..4].copy_from_slice(&((20 + data.len()) as u16).to_be_bytes());
            let flags = (offset / 8) as u16 | if more { 0x2000 } else { 0 };
            p[6..8].copy_from_slice(&flags.to_be_bytes());
            p.extend_from_slice(data);
            p
        };
        let mut r = Redactor::default();
        let mut a = fragment(0, &whole[20..36], true);
        let mut b = fragment(16, &whole[36..], false);
        assert!(r.redact(&mut a) && r.redact(&mut b));
        assert_eq!([&a[28..], &b[20..]].concat(), b";PR: XXXXXXXX\r");
    }
}
