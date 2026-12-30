// SPDX-License-Identifier: AGPL-3.0-or-later

//! D-STAR slow data, carried in the 3 data bytes of each voice frame: the 20 character text message, the GPS
//! sentence stream and the replay of the radio header.
//!
//! Our own implementation: nothing is copied. The layout was read, for facts only, from G4KLX's ircDDBGateway.
//!
//! Frame 0 of each 21-frame superframe carries the sync bytes `55 2D 16`. The frames after it are read in pairs:
//! 6 bytes, the first a type and number (`0x40` to `0x43` for text), then 5 characters. Every data byte is XORed with
//! `70 4F 93` on the air. In a GPS block (`0x31` to `0x35`) and a header block (`0x51` to `0x55`) the low half of the
//! first byte counts the bytes used of the 5.

use crate::dstar::{dstar_checksum_verify, DSTAR_HEADER_LEN};

/// Characters in a text message.
pub const DSTAR_TEXT_LEN: usize = 20;
/// The data bytes of frame 0.
pub const DSTAR_DATA_SYNC: [u8; 3] = [0x55, 0x2D, 0x16];

const SCRAMBLER: [u8; 3] = [0x70, 0x4F, 0x93];
const TEXT_TYPE: u8 = 0x40;
const GPS_TYPE: u8 = 0x30;
const HEADER_TYPE: u8 = 0x50;
/// The longest GPS sentence collected; NMEA's own limit is 82, D-PRS position reports run longer.
const GPS_MAX: usize = 256;
/// What an unused byte holds before scrambling.
const FILLER: u8 = 0x66;

// [@ANCHOR: ham_digital_modes:dstar_slow_scramble]
fn scramble(bytes: [u8; 3]) -> [u8; 3] {
    [
        bytes[0] ^ SCRAMBLER[0],
        bytes[1] ^ SCRAMBLER[1],
        bytes[2] ^ SCRAMBLER[2],
    ]
}

/// The slow data bytes for the frame at `seq` (0..=20) of a superframe that carries `text`. Text is cut or space
/// padded to 20; characters outside printable ASCII become spaces.
// [@ANCHOR: ham_digital_modes:dstar_text_slow_data]
pub fn dstar_text_slow_data(text: &str, seq: u8) -> [u8; 3] {
    let seq = usize::from(seq % 21);
    if seq == 0 {
        return DSTAR_DATA_SYNC;
    }
    if seq > 8 {
        return scramble([FILLER; 3]);
    }
    let mut chars = [b' '; DSTAR_TEXT_LEN];
    for (to, c) in chars.iter_mut().zip(text.chars()) {
        if c == ' ' || c.is_ascii_graphic() {
            *to = c as u8;
        }
    }
    let block = (seq - 1) / 2;
    let five = &chars[block * 5..block * 5 + 5];
    scramble(if seq % 2 == 1 {
        [TEXT_TYPE | block as u8, five[0], five[1]]
    } else {
        [five[2], five[3], five[4]]
    })
}

/// Collects the text message from the slow data of received frames. Use one per transmission.
#[derive(Debug, Clone, Default)]
// [@ANCHOR: ham_digital_modes:DStarTextCollector]
pub struct DStarTextCollector {
    first: Option<(u8, [u8; 3])>,
    text: [u8; DSTAR_TEXT_LEN],
    have: u8,
    reported: Option<[u8; DSTAR_TEXT_LEN]>,
}

impl DStarTextCollector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the data bytes of the frame at `seq`; returns the message once all four blocks have arrived and it
    /// differs from the last one returned. A lost frame only drops its own block.
    // [@ANCHOR: ham_digital_modes:DStarTextCollector_push]
    pub fn push(&mut self, seq: u8, data: [u8; 3]) -> Option<String> {
        if seq == 0 || seq > 20 {
            self.first = None;
            return None;
        }
        let bytes = scramble(data);
        if seq % 2 == 1 {
            self.first = Some((seq, bytes));
            return None;
        }
        let (first_seq, [kind, c0, c1]) = self.first.take()?;
        if first_seq + 1 != seq || kind & 0xF0 != TEXT_TYPE || kind & 0x0F >= 4 {
            return None;
        }
        let block = usize::from(kind & 0x0F);
        let at = block * 5;
        let five = [c0, c1, bytes[0], bytes[1], bytes[2]];
        for (to, b) in self.text[at..at + 5].iter_mut().zip(five) {
            *to = b & 0x7F;
        }
        self.have |= 1 << block;
        if self.have != 0x0F || self.reported == Some(self.text) {
            return None;
        }
        self.reported = Some(self.text);
        Some(
            self.text
                .iter()
                .map(|&b| {
                    if (0x20..0x7F).contains(&b) {
                        b as char
                    } else {
                        ' '
                    }
                })
                .collect(),
        )
    }
}

/// The frame data for `bytes` as blocks of one type: two frames for each 5 bytes, scrambled, ready for frames
/// (1, 2), (3, 4) and so on of superframes.
// [@ANCHOR: ham_digital_modes:dstar_slow_blocks]
fn blocks(kind: u8, bytes: &[u8]) -> Vec<[u8; 3]> {
    bytes
        .chunks(5)
        .flat_map(|chunk| {
            let mut five = [FILLER; 5];
            five[..chunk.len()].copy_from_slice(chunk);
            let [a, b, c, d, e] = five;
            [
                scramble([kind | chunk.len() as u8, a, b]),
                scramble([c, d, e]),
            ]
        })
        .collect()
}

/// The frame data that sends a GPS sentence (NMEA or D-PRS, without its line end; a carriage return is added).
// [@ANCHOR: ham_digital_modes:dstar_gps_slow_data]
pub fn dstar_gps_slow_data(sentence: &str) -> Vec<[u8; 3]> {
    let mut bytes = sentence.as_bytes().to_vec();
    bytes.push(b'\r');
    blocks(GPS_TYPE, &bytes)
}

/// The frame data that replays a radio header, for a receiver that joined late.
// [@ANCHOR: ham_digital_modes:dstar_header_slow_data]
pub fn dstar_header_slow_data(header: &[u8; DSTAR_HEADER_LEN]) -> Vec<[u8; 3]> {
    blocks(HEADER_TYPE, header)
}

/// What the slow data has delivered besides the text message.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DStarSlowItem]
pub enum DStarSlowItem {
    /// One line of the GPS stream, without its line end. NMEA sentences (`$GP...*hh`) have passed their checksum.
    Gps(String),
    /// A replayed radio header whose frame check sequence is good.
    Header([u8; DSTAR_HEADER_LEN]),
}

/// Collects GPS sentences and header replays from the slow data of received frames. Use one per transmission,
/// beside [`DStarTextCollector`].
#[derive(Debug, Clone, Default)]
// [@ANCHOR: ham_digital_modes:DStarSlowCollector]
pub struct DStarSlowCollector {
    first: Option<(u8, [u8; 3])>,
    line: Vec<u8>,
    overflow: bool,
    header: Vec<u8>,
}

impl DStarSlowCollector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the data bytes of the frame at `seq`; returns what this frame completed.
    // [@ANCHOR: ham_digital_modes:DStarSlowCollector_push]
    pub fn push(&mut self, seq: u8, data: [u8; 3]) -> Vec<DStarSlowItem> {
        let mut out = Vec::new();
        if seq == 0 || seq > 20 {
            self.first = None;
            return out;
        }
        let bytes = scramble(data);
        if seq % 2 == 1 {
            self.first = Some((seq, bytes));
            return out;
        }
        let Some((first_seq, [kind, c0, c1])) = self.first.take() else {
            return out;
        };
        let used = usize::from(kind & 0x0F);
        if first_seq + 1 != seq || used == 0 || used > 5 {
            return out;
        }
        let five = [c0, c1, bytes[0], bytes[1], bytes[2]];
        match kind & 0xF0 {
            GPS_TYPE => {
                for &b in &five[..used] {
                    self.gps_byte(b, &mut out);
                }
            }
            HEADER_TYPE => self.header_bytes(&five[..used], &mut out),
            _ => {}
        }
        out
    }

    // [@ANCHOR: ham_digital_modes:DStarSlowCollector_gps_byte]
    fn gps_byte(&mut self, byte: u8, out: &mut Vec<DStarSlowItem>) {
        if byte == b'\r' || byte == b'\n' {
            let line = std::mem::take(&mut self.line);
            let overflow = std::mem::take(&mut self.overflow);
            if !overflow && !line.is_empty() && nmea_checksum_good(&line) {
                out.push(DStarSlowItem::Gps(
                    String::from_utf8_lossy(&line).into_owned(),
                ));
            }
        } else if self.line.len() < GPS_MAX {
            self.line.push(byte);
        } else {
            self.overflow = true;
        }
    }

    /// The replay runs in order and repeats; a lost block fails the check and the next copy is taken. A copy starts
    /// afresh after every full or short run.
    // [@ANCHOR: ham_digital_modes:DStarSlowCollector_header_bytes]
    fn header_bytes(&mut self, bytes: &[u8], out: &mut Vec<DStarSlowItem>) {
        self.header.extend_from_slice(bytes);
        // Keep the latest 41 bytes, so that a copy is found again after a lost block.
        let excess = self.header.len().saturating_sub(DSTAR_HEADER_LEN);
        self.header.drain(..excess);
        if let Ok(header) = <[u8; DSTAR_HEADER_LEN]>::try_from(self.header.as_slice()) {
            if dstar_checksum_verify(&header) {
                out.push(DStarSlowItem::Header(header));
                self.header.clear();
            }
        }
    }
}

/// An NMEA sentence (`$G...`) must carry a matching `*hh` checksum; other lines (D-PRS, free text) pass.
// [@ANCHOR: ham_digital_modes:dstar_nmea_checksum_good]
fn nmea_checksum_good(line: &[u8]) -> bool {
    if !line.starts_with(b"$G") {
        return true;
    }
    let Some(star) = line.iter().rposition(|&b| b == b'*') else {
        return false;
    };
    let sum = line[1..star].iter().fold(0u8, |a, &b| a ^ b);
    std::str::from_utf8(&line[star + 1..])
        .ok()
        .filter(|h| h.len() == 2)
        .and_then(|h| u8::from_str_radix(h, 16).ok())
        == Some(sum)
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: ham_digital_modes:DStarTextCollector]
    use super::*;

    fn feed(c: &mut DStarTextCollector, text: &str, skip: &[u8]) -> Vec<String> {
        (0..21)
            .filter(|s| !skip.contains(s))
            .filter_map(|s| c.push(s, dstar_text_slow_data(text, s)))
            .collect()
    }

    // Tests [@ANCHOR: ham_digital_modes:dstar_text_slow_data]
    // Tests [@ANCHOR: ham_digital_modes:dstar_slow_scramble]
    #[test]
    fn frames_hold_the_sync_the_scrambled_blocks_and_filler() {
        let text = "ABCDEFGHIJKLMNOPQRST";
        assert_eq!(dstar_text_slow_data(text, 0), [0x55, 0x2D, 0x16]);
        assert_eq!(
            dstar_text_slow_data(text, 1),
            [0x40 ^ 0x70, b'A' ^ 0x4F, b'B' ^ 0x93]
        );
        assert_eq!(
            dstar_text_slow_data(text, 2),
            [b'C' ^ 0x70, b'D' ^ 0x4F, b'E' ^ 0x93]
        );
        assert_eq!(
            dstar_text_slow_data(text, 7),
            [0x43 ^ 0x70, b'P' ^ 0x4F, b'Q' ^ 0x93]
        );
        assert_eq!(dstar_text_slow_data(text, 9), [0x16, 0x29, 0xF5]);
    }

    // Tests [@ANCHOR: ham_digital_modes:DStarTextCollector_push]
    #[test]
    fn a_message_comes_out_once_and_a_lost_frame_is_made_good_next_time() {
        let mut c = DStarTextCollector::new();
        assert!(feed(&mut c, "Bruce K6BP Berkeley", &[4]).is_empty());
        assert_eq!(
            feed(&mut c, "Bruce K6BP Berkeley", &[]),
            ["Bruce K6BP Berkeley "]
        );
        assert!(feed(&mut c, "Bruce K6BP Berkeley", &[]).is_empty());
        let mut c = DStarTextCollector::new();
        assert_eq!(feed(&mut c, "h\u{e9}", &[]), ["h                   "]);
        for seq in 0..=255 {
            c.push(seq, [seq; 3]);
        }
    }

    /// Feed pairs of frames, numbering them as superframes do; `lose` are indexes of blocks dropped.
    fn feed_slow(
        c: &mut DStarSlowCollector,
        data: &[[u8; 3]],
        lose: &[usize],
    ) -> Vec<DStarSlowItem> {
        data.iter()
            .enumerate()
            .filter(|(i, _)| !lose.contains(&(i / 2)))
            .flat_map(|(i, &d)| c.push((i % 20) as u8 + 1, d))
            .collect()
    }

    // Tests [@ANCHOR: ham_digital_modes:dstar_gps_slow_data]
    // Tests [@ANCHOR: ham_digital_modes:dstar_slow_blocks]
    // Tests [@ANCHOR: ham_digital_modes:DStarSlowCollector]
    // Tests [@ANCHOR: ham_digital_modes:DStarSlowCollector_push]
    // Tests [@ANCHOR: ham_digital_modes:DStarSlowCollector_gps_byte]
    // Tests [@ANCHOR: ham_digital_modes:dstar_nmea_checksum_good]
    // Tests [@ANCHOR: ham_digital_modes:DStarSlowItem]
    #[test]
    fn gps_sentences_come_out_and_a_bad_checksum_or_endless_line_does_not() {
        let good = "$GPGGA,1,2*55";
        assert!(nmea_checksum_good(good.as_bytes()));
        for bad in ["$GPGGA,1,2*00", "$GPGGA,1,2", "$GPGGA,1,2*5"] {
            let mut c = DStarSlowCollector::new();
            assert!(feed_slow(&mut c, &dstar_gps_slow_data(bad), &[]).is_empty());
        }
        let mut c = DStarSlowCollector::new();
        for text in [good, "$$CRC1234,K6BP>API510:!3752.00N/12215.00W>"] {
            assert_eq!(
                feed_slow(&mut c, &dstar_gps_slow_data(text), &[]),
                [DStarSlowItem::Gps(text.to_string())]
            );
        }
        let long = "x".repeat(GPS_MAX + 40);
        assert!(feed_slow(&mut c, &dstar_gps_slow_data(&long), &[]).is_empty());
        assert_eq!(feed_slow(&mut c, &dstar_gps_slow_data(good), &[]).len(), 1);
        for seq in 0..=255 {
            c.push(seq, [seq; 3]);
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:dstar_header_slow_data]
    // Tests [@ANCHOR: ham_digital_modes:DStarSlowCollector_header_bytes]
    #[test]
    fn a_header_replay_is_checked_and_found_again_after_a_lost_block() {
        let header: [u8; DSTAR_HEADER_LEN] = crate::dstar::dstar_checksum_append(&[b'A'; 39])
            .try_into()
            .unwrap();
        let data = dstar_header_slow_data(&header);
        assert_eq!(data.len(), 18);
        let mut c = DStarSlowCollector::new();
        assert_eq!(
            feed_slow(&mut c, &data, &[]),
            [DStarSlowItem::Header(header)]
        );
        assert!(feed_slow(&mut c, &data, &[3]).is_empty());
        assert_eq!(
            feed_slow(&mut c, &data, &[]),
            [DStarSlowItem::Header(header)]
        );
    }
}
