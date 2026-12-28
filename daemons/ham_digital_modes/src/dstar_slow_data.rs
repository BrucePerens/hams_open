// SPDX-License-Identifier: AGPL-3.0-or-later

//! The D-STAR slow data text message: the 20 characters carried in the 3 data bytes of each voice frame.
//!
//! Our own implementation: nothing is copied. The layout was read, for facts only, from G4KLX's ircDDBGateway.
//!
//! Frame 0 of each 21-frame superframe carries the sync bytes `55 2D 16`. The frames after it are read in pairs:
//! 6 bytes, the first a type and number (`0x40` to `0x43` for text), then 5 characters. Every data byte is XORed with
//! `70 4F 93` on the air.

/// Characters in a text message.
pub const DSTAR_TEXT_LEN: usize = 20;
/// The data bytes of frame 0.
pub const DSTAR_DATA_SYNC: [u8; 3] = [0x55, 0x2D, 0x16];

const SCRAMBLER: [u8; 3] = [0x70, 0x4F, 0x93];
const TEXT_TYPE: u8 = 0x40;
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
}
