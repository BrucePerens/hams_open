// SPDX-License-Identifier: AGPL-3.0-or-later
//! A minimal pcapng writer for the sample captures: one interface, raw IPv4, UDP. Included by the generator examples.

// [@ANCHOR: ham_quac_pcapng_capture]
/// A capture being built.
pub struct Capture {
    bytes: Vec<u8>,
    micros: u64,
}

// [@ANCHOR: wireshark_pcapng_block]
// Verified by [@ANCHOR: test_wireshark_pcapng_blocks]
fn block(out: &mut Vec<u8>, kind: u32, body: &[u8]) {
    let len = 12 + body.len().div_ceil(4) * 4;
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&(len as u32).to_le_bytes());
    out.extend_from_slice(body);
    out.resize(out.len() + body.len().div_ceil(4) * 4 - body.len(), 0);
    out.extend_from_slice(&(len as u32).to_le_bytes());
}

// [@ANCHOR: wireshark_pcapng_option]
// Verified by [@ANCHOR: test_wireshark_pcapng_blocks]
fn option(out: &mut Vec<u8>, code: u16, value: &str) {
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(&(value.len() as u16).to_le_bytes());
    out.extend_from_slice(value.as_bytes());
    out.resize(out.len().div_ceil(4) * 4, 0);
}

impl Capture {
    // [@ANCHOR: wireshark_pcapng_new]
    // Verified by [@ANCHOR: test_wireshark_pcapng_blocks]
    /// A capture whose interface is named for the stations on it.
    pub fn new(interface: &str, description: &str) -> Capture {
        let mut bytes = Vec::new();
        let mut shb = 0x1A2B_3C4Du32.to_le_bytes().to_vec();
        shb.extend_from_slice(&[1, 0, 0, 0]);
        shb.extend_from_slice(&u64::MAX.to_le_bytes());
        block(&mut bytes, 0x0A0D_0D0A, &shb);
        // link type 101: raw IP
        let mut idb = vec![101, 0, 0, 0, 0, 0, 0, 0];
        option(&mut idb, 2, interface);
        option(&mut idb, 3, description);
        idb.extend_from_slice(&[0; 4]);
        block(&mut bytes, 1, &idb);
        Capture {
            bytes,
            micros: 1_800_000_000_000_000,
        }
    }

    // [@ANCHOR: wireshark_pcapng_udp]
    // Verified by [@ANCHOR: test_wireshark_pcapng_blocks]
    /// One UDP datagram from station number `from` to station number `to`.
    pub fn udp(&mut self, from: u8, sport: u16, to: u8, dport: u16, data: &[u8]) {
        let mut p = vec![0x45, 0];
        p.extend_from_slice(&((28 + data.len()) as u16).to_be_bytes());
        p.extend_from_slice(&[0, 0, 0, 0, 64, 17, 0, 0, 10, 0, 0, from, 10, 0, 0, to]);
        let mut sum: u32 = p
            .chunks(2)
            .map(|c| u32::from(u16::from_be_bytes([c[0], c[1]])))
            .sum();
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        p[10..12].copy_from_slice(&(!(sum as u16)).to_be_bytes());
        for v in [sport, dport, (8 + data.len()) as u16, 0] {
            p.extend_from_slice(&v.to_be_bytes());
        }
        p.extend_from_slice(data);
        self.micros += 100_000;
        let mut epb = 0u32.to_le_bytes().to_vec();
        epb.extend_from_slice(&((self.micros >> 32) as u32).to_le_bytes());
        epb.extend_from_slice(&(self.micros as u32).to_le_bytes());
        epb.extend_from_slice(&(p.len() as u32).to_le_bytes());
        epb.extend_from_slice(&(p.len() as u32).to_le_bytes());
        epb.extend_from_slice(&p);
        block(&mut self.bytes, 6, &epb);
    }

    // [@ANCHOR: wireshark_pcapng_save]
    // Verified by [@ANCHOR: test_wireshark_pcapng_blocks]
    /// Write the file.
    pub fn save(&self, path: &str) -> std::io::Result<()> {
        std::fs::write(path, &self.bytes)
    }
}
