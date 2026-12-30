// SPDX-License-Identifier: AGPL-3.0-or-later

//! NXDN traffic channel frames (the NXDN common air interface, 4800 bit/s): frame sync word, scrambler, link
//! information channel, slow and fast associated control channels and user data channel with their CRCs,
//! convolutional code, puncturing and interleaving. Voice is carried as its coded AMBE+2 bits (this module does not
//! decode voice). Bit layouts are checked against MMDVMHost by a test-only oracle.

/// The frame sync word, in the top 20 bits of the first three bytes.
pub const NXDN_FSW: [u8; 3] = [0xcd, 0xf5, 0x90];
/// Bytes in a frame: 384 bits, 192 symbols, 80 ms.
pub const NXDN_FRAME_LEN: usize = 48;

const LICH: usize = 20;
const SACCH: usize = 36;
const HALVES: [usize; 2] = [96, 240];

/// Link information channel: what the rest of the frame carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:NxdnLich]
pub struct NxdnLich {
    /// RF channel type, 0 to 3 (1 traffic, 2 direct traffic).
    pub channel_type: u8,
    /// Functional channel: 0 and 2 SACCH (non-superframe, superframe), 1 user data, 3 idle SACCH.
    pub functional: u8,
    /// For SACCH frames, bit 1: the first half is voice; bit 0: the second half is voice.
    pub option: u8,
    /// Set for repeater to mobile.
    pub outbound: bool,
}

impl NxdnLich {
    // [@ANCHOR: ham_digital_modes:nxdn_lich_to_byte]
    fn to_byte(self) -> u8 {
        let top = (self.channel_type & 3) << 6 | (self.functional & 3) << 4;
        // Parity over the top four bits: set only for 1000 and 1011.
        let parity = u8::from(matches!(top, 0x80 | 0xb0));
        top | (self.option & 3) << 2 | u8::from(self.outbound) << 1 | parity
    }

    // [@ANCHOR: ham_digital_modes:nxdn_lich_from_byte]
    fn from_byte(b: u8) -> Option<Self> {
        let lich = NxdnLich {
            channel_type: b >> 6,
            functional: (b >> 4) & 3,
            option: (b >> 2) & 3,
            outbound: b & 2 != 0,
        };
        (lich.to_byte() == b).then_some(lich)
    }
}

/// Half of the voice area of a SACCH frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:NxdnHalf]
pub enum NxdnHalf {
    /// Two coded AMBE+2 frames, 144 bits.
    Voice([u8; 18]),
    /// Fast associated control channel: 10 octets of layer 3. None when received beyond repair.
    Control(Option<[u8; 10]>),
}

/// The slow associated control channel: 6 bit RAN, superframe position and 18 bits of layer 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:NxdnSacch]
pub struct NxdnSacch {
    pub ran: u8,
    /// 0 to 3; in a superframe it counts down: 3, 2, 1, 0 are the first to the last quarter.
    pub structure: u8,
    /// The 18 layer 3 bits, the first sent in bit 17.
    pub data: u32,
}

/// A frame's contents after the link information channel.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:NxdnBody]
pub enum NxdnBody {
    Traffic {
        sacch: Option<NxdnSacch>,
        halves: [NxdnHalf; 2],
    },
    /// User data channel: RAN, structure and 22 octets; None when beyond repair.
    UserData(Option<(u8, u8, [u8; 22])>),
}

/// A group or individual voice call, as layer 3 announces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:NxdnVoiceCall]
pub struct NxdnVoiceCall {
    pub group: bool,
    pub source: u16,
    pub destination: u16,
}

impl NxdnVoiceCall {
    /// The layer 3 VCALL message (message type 1, half duplex, 4800 bit/s half rate voice).
    // [@ANCHOR: ham_digital_modes:nxdn_vcall_encode]
    pub fn to_message(self) -> [u8; 10] {
        let [s1, s0] = self.source.to_be_bytes();
        let [d1, d0] = self.destination.to_be_bytes();
        let kind = if self.group { 0x20 } else { 0x80 };
        [1, 0, kind, s1, s0, d1, d0, 0, 0, 0]
    }

    /// Read a layer 3 message; None unless it is a voice call.
    // [@ANCHOR: ham_digital_modes:nxdn_vcall_parse]
    pub fn from_message(m: &[u8]) -> Option<Self> {
        (m.len() >= 7 && m[0] & 0x3f == 1).then(|| NxdnVoiceCall {
            group: m[2] & 0xe0 != 0x80,
            source: u16::from_be_bytes([m[3], m[4]]),
            destination: u16::from_be_bytes([m[5], m[6]]),
        })
    }
}

/// Bit `i` of `bytes`, most significant first.
// [@ANCHOR: ham_digital_modes:nxdn_bit]
fn bit(bytes: &[u8], i: usize) -> u8 {
    (bytes[i / 8] >> (7 - i % 8)) & 1
}

// [@ANCHOR: ham_digital_modes:nxdn_set]
fn set(bytes: &mut [u8], i: usize, value: u8) {
    bytes[i / 8] |= value << (7 - i % 8);
}

/// Exclusive-or the scrambler onto the symbols after the sync word: a PN9 sequence (x^9 + x^4 + 1, seed 0x0E4)
/// that inverts the polarity of a symbol (its first bit). Its own inverse.
// [@ANCHOR: ham_digital_modes:nxdn_scramble]
pub fn nxdn_scramble(frame: &mut [u8; NXDN_FRAME_LEN]) {
    let mut register = 0x0e4u16;
    for symbol in 10..192 {
        frame[symbol / 4] ^= ((register & 1) as u8) << (7 - 2 * (symbol % 4));
        let feedback = (register ^ (register >> 4)) & 1;
        register = (register >> 1) | (feedback << 8);
    }
}

/// CRC over `bits` (one per element), MSB first, register preset to ones.
// [@ANCHOR: ham_digital_modes:nxdn_crc]
fn crc(bits: &[u8], width: u32, polynomial: u16) -> u16 {
    let mask = (1u16 << width) - 1;
    bits.iter().fold(mask, |r, &b| {
        let out = (r >> (width - 1)) & 1;
        let shifted = (r << 1) & mask;
        if out ^ u16::from(b) != 0 {
            shifted ^ polynomial
        } else {
            shifted
        }
    })
}

/// The rate 1/2, K=5 code: (first, second) output bit for input `d` after the four previous bits `state`
/// (the latest in bit 0).
// [@ANCHOR: ham_digital_modes:nxdn_conv_outputs]
fn outputs(state: u8, d: u8) -> (u8, u8) {
    let (d1, d2, d3, d4) = (state & 1, state >> 1 & 1, state >> 2 & 1, state >> 3 & 1);
    (d ^ d3 ^ d4, d ^ d1 ^ d2 ^ d4)
}

/// A control channel's code: its interleaver (rows of `columns` bits are written `stride` apart) and which coded
/// bits are left out.
// [@ANCHOR: ham_digital_modes:NxdnCode]
struct Code {
    info: usize,
    crc_width: u32,
    polynomial: u16,
    air: usize,
    columns: usize,
    punctured: fn(usize) -> bool,
}

const SACCH_CODE: Code = Code {
    info: 26,
    crc_width: 6,
    polynomial: 0x27,
    air: 60,
    columns: 12,
    punctured: |i| i % 6 == 5,
};
const FACCH1_CODE: Code = Code {
    info: 80,
    crc_width: 12,
    polynomial: 0x80f,
    air: 144,
    columns: 16,
    punctured: |i| i % 4 == 1,
};
const UDCH_CODE: Code = Code {
    info: 184,
    crc_width: 15,
    polynomial: 0x4cc5,
    air: 348,
    columns: 12,
    punctured: |i| i % 14 == 3 || i % 14 == 11,
};

impl Code {
    /// The air bit where coded bit `i` (after puncturing) goes.
    // [@ANCHOR: ham_digital_modes:nxdn_interleave]
    fn position(&self, i: usize) -> usize {
        (i % self.columns) * (self.air / self.columns) + i / self.columns
    }

    /// Add CRC and four zero tail bits, encode, puncture, interleave into the frame from air bit `at`.
    // [@ANCHOR: ham_digital_modes:nxdn_code_encode]
    fn encode(&self, info: &[u8], frame: &mut [u8], at: usize) {
        let mut bits = info.to_vec();
        let check = crc(info, self.crc_width, self.polynomial);
        bits.extend((0..self.crc_width).rev().map(|b| ((check >> b) & 1) as u8));
        bits.extend([0; 4]);
        let mut state = 0u8;
        let coded = bits.iter().flat_map(|&d| {
            let (a, b) = outputs(state, d);
            state = (state << 1 | d) & 0xf;
            [a, b]
        });
        let kept = coded
            .enumerate()
            .filter(|&(i, _)| !(self.punctured)(i))
            .map(|(_, b)| b);
        for (i, b) in kept.enumerate() {
            set(frame, at + self.position(i), b);
        }
    }

    /// The information bits, after Viterbi decoding, or none if the CRC fails.
    // [@ANCHOR: ham_digital_modes:nxdn_code_decode]
    fn decode(&self, frame: &[u8], at: usize) -> Option<Vec<u8>> {
        let steps = self.info + self.crc_width as usize + 4;
        let mut air = (0..self.air).map(|i| bit(frame, at + self.position(i)));
        let received: Vec<Option<u8>> = (0..2 * steps)
            .map(|i| {
                if (self.punctured)(i) {
                    None
                } else {
                    air.next()
                }
            })
            .collect();
        let mut cost = [u32::MAX / 2; 16];
        cost[0] = 0;
        // For each step and new state, the oldest bit of the best previous state.
        let mut choices = Vec::with_capacity(steps);
        for pair in received.chunks(2) {
            let mut next = [u32::MAX; 16];
            let mut choice = [0u8; 16];
            for (state, &so_far) in cost.iter().enumerate() {
                for d in 0..2u8 {
                    let (a, b) = outputs(state as u8, d);
                    let miss =
                        |want: Option<u8>, got: u8| u32::from(want.is_some_and(|w| w != got));
                    let total = so_far + miss(pair[0], a) + miss(pair[1], b);
                    let to = (state << 1 | usize::from(d)) & 0xf;
                    if total < next[to] {
                        next[to] = total;
                        choice[to] = (state >> 3) as u8;
                    }
                }
            }
            cost = next;
            choices.push(choice);
        }
        // The tail bits bring the encoder back to state 0.
        let mut state = 0usize;
        let mut bits = vec![0u8; steps];
        for (k, choice) in choices.iter().enumerate().rev() {
            bits[k] = (state & 1) as u8;
            state = state >> 1 | usize::from(choice[state]) << 3;
        }
        let sent = bits[self.info..self.info + self.crc_width as usize]
            .iter()
            .fold(0u16, |v, &b| v << 1 | u16::from(b));
        bits.truncate(self.info);
        (crc(&bits, self.crc_width, self.polynomial) == sent).then_some(bits)
    }
}

// [@ANCHOR: ham_digital_modes:nxdn_to_bits]
fn to_bits(bytes: &[u8]) -> Vec<u8> {
    (0..bytes.len() * 8).map(|i| bit(bytes, i)).collect()
}

// [@ANCHOR: ham_digital_modes:nxdn_to_bytes]
fn to_bytes<const N: usize>(bits: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    for (i, &b) in bits.iter().enumerate() {
        set(&mut out, i, b);
    }
    out
}

/// A scrambled frame ready for the modem. The LICH's `functional` and `option` are taken from the body: traffic
/// frames keep a SACCH `functional` (0, 2 or 3) and get the option their halves imply; user data frames get 1.
// [@ANCHOR: ham_digital_modes:nxdn_frame_build]
pub fn nxdn_frame(mut lich: NxdnLich, body: &NxdnBody) -> [u8; NXDN_FRAME_LEN] {
    let mut frame = [0u8; NXDN_FRAME_LEN];
    frame[..3].copy_from_slice(&NXDN_FSW);
    match body {
        NxdnBody::Traffic { halves, .. } => {
            let voice = |h: &NxdnHalf| u8::from(matches!(h, NxdnHalf::Voice(_)));
            lich.option = voice(&halves[0]) << 1 | voice(&halves[1]);
        }
        NxdnBody::UserData(_) => lich.functional = 1,
    }
    let byte = lich.to_byte();
    for i in 0..8 {
        set(&mut frame, LICH + 2 * i, (byte >> (7 - i)) & 1);
        set(&mut frame, LICH + 2 * i + 1, 1);
    }
    match body {
        NxdnBody::Traffic { sacch, halves } => {
            if let Some(s) = sacch {
                let word = u32::from(s.structure & 3) << 24
                    | u32::from(s.ran & 0x3f) << 18
                    | (s.data & 0x3_ffff);
                SACCH_CODE.encode(&to_bits(&word.to_be_bytes())[6..], &mut frame, SACCH);
            }
            for (&at, half) in HALVES.iter().zip(halves) {
                match half {
                    NxdnHalf::Voice(v) => {
                        for (i, b) in to_bits(v).into_iter().enumerate() {
                            set(&mut frame, at + i, b);
                        }
                    }
                    NxdnHalf::Control(Some(m)) => FACCH1_CODE.encode(&to_bits(m), &mut frame, at),
                    NxdnHalf::Control(None) => {}
                }
            }
        }
        NxdnBody::UserData(Some((ran, structure, data))) => {
            let mut octets = vec![(structure & 3) << 6 | (ran & 0x3f)];
            octets.extend_from_slice(data);
            UDCH_CODE.encode(&to_bits(&octets), &mut frame, SACCH);
        }
        NxdnBody::UserData(None) => {}
    }
    nxdn_scramble(&mut frame);
    frame
}

/// The link information channel of a received (still scrambled) frame, if it passes its parity.
// [@ANCHOR: ham_digital_modes:nxdn_read_lich]
pub fn nxdn_read_lich(frame: &[u8; NXDN_FRAME_LEN]) -> Option<NxdnLich> {
    let mut clear = *frame;
    nxdn_scramble(&mut clear);
    let byte = (0..8).fold(0, |b, i| b << 1 | bit(&clear, LICH + 2 * i));
    NxdnLich::from_byte(byte)
}

/// Parse a frame as received (scrambled, sync included). None when the link information channel fails its parity.
// [@ANCHOR: ham_digital_modes:nxdn_parse]
pub fn nxdn_parse(frame: &[u8; NXDN_FRAME_LEN]) -> Option<(NxdnLich, NxdnBody)> {
    let lich = nxdn_read_lich(frame)?;
    let mut clear = *frame;
    nxdn_scramble(&mut clear);
    if lich.functional == 1 {
        let data = UDCH_CODE.decode(&clear, SACCH).map(|bits| {
            let o: [u8; 23] = to_bytes(&bits);
            (o[0] & 0x3f, o[0] >> 6, std::array::from_fn(|i| o[i + 1]))
        });
        return Some((lich, NxdnBody::UserData(data)));
    }
    let sacch = SACCH_CODE.decode(&clear, SACCH).map(|bits| {
        let word = bits.iter().fold(0u32, |v, &b| v << 1 | u32::from(b));
        NxdnSacch {
            structure: (word >> 24) as u8,
            ran: (word >> 18) as u8 & 0x3f,
            data: word & 0x3_ffff,
        }
    });
    let halves = [0, 1].map(|h| {
        let at = HALVES[h];
        if lich.option & (2 >> h) != 0 {
            let bits: Vec<u8> = (at..at + 144).map(|i| bit(&clear, i)).collect();
            NxdnHalf::Voice(to_bytes(&bits))
        } else {
            NxdnHalf::Control(FACCH1_CODE.decode(&clear, at).map(|b| to_bytes(&b)))
        }
    });
    Some((lich, NxdnBody::Traffic { sacch, halves }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LICH_T: NxdnLich = NxdnLich {
        channel_type: 2,
        functional: 2,
        option: 3,
        outbound: false,
    };

    fn flip(frame: &mut [u8], i: usize) {
        frame[i / 8] ^= 0x80 >> (i % 8);
    }

    // Tests [@ANCHOR: ham_digital_modes:nxdn_frame_build]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_parse]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_read_lich]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_code_encode]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_code_decode]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_interleave]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_conv_outputs]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_crc]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_bit]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_set]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_to_bits]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_to_bytes]
    // Tests [@ANCHOR: ham_digital_modes:NxdnBody]
    // Tests [@ANCHOR: ham_digital_modes:NxdnSacch]
    // Tests [@ANCHOR: ham_digital_modes:NxdnHalf]
    // Tests [@ANCHOR: ham_digital_modes:NxdnCode]
    #[test]
    fn every_kind_of_frame_comes_back_through_scattered_errors() {
        let sacch = Some(NxdnSacch {
            ran: 0x2a,
            structure: 3,
            data: 0x2_5a5a,
        });
        let control = NxdnHalf::Control(Some([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]));
        let voice = NxdnHalf::Voice([0x5a; 18]);
        let bodies = [
            NxdnBody::Traffic {
                sacch,
                halves: [voice, voice],
            },
            NxdnBody::Traffic {
                sacch,
                halves: [control, voice],
            },
            NxdnBody::Traffic {
                sacch,
                halves: [voice, control],
            },
            NxdnBody::Traffic {
                sacch,
                halves: [control, control],
            },
            NxdnBody::UserData(Some((5, 1, std::array::from_fn(|i| i as u8 * 11)))),
        ];
        for body in bodies {
            let mut frame = nxdn_frame(LICH_T, &body);
            assert_eq!(frame[..2], NXDN_FSW[..2]);
            // One error in the SACCH and one in each half's coded channel (or one user data error each).
            let mut hit = vec![50];
            if let NxdnBody::Traffic { halves, .. } = &body {
                for (h, half) in halves.iter().enumerate() {
                    if matches!(half, NxdnHalf::Control(_)) {
                        hit.push(HALVES[h] + 37);
                    }
                }
            }
            hit.iter().for_each(|&i| flip(&mut frame, i));
            let (lich, got) = nxdn_parse(&frame).unwrap();
            assert_eq!(got, body);
            assert_eq!((lich.channel_type, lich.outbound), (2, false));
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:nxdn_scramble]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_lich_to_byte]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_lich_from_byte]
    // Tests [@ANCHOR: ham_digital_modes:NxdnLich]
    #[test]
    fn the_scrambler_undoes_itself_and_a_bad_link_channel_is_refused() {
        let mut frame = [0u8; NXDN_FRAME_LEN];
        nxdn_scramble(&mut frame);
        assert_eq!(frame[..4], [0, 0, 0, 0x82]);
        nxdn_scramble(&mut frame);
        assert_eq!(frame, [0u8; NXDN_FRAME_LEN]);
        let body = NxdnBody::UserData(None);
        let mut frame = nxdn_frame(LICH_T, &body);
        flip(&mut frame, LICH + 14); // the parity bit
        assert_eq!(nxdn_parse(&frame), None);
    }

    // Tests [@ANCHOR: ham_digital_modes:nxdn_vcall_encode]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_vcall_parse]
    // Tests [@ANCHOR: ham_digital_modes:NxdnVoiceCall]
    #[test]
    fn a_voice_call_message_round_trips() {
        for group in [true, false] {
            let call = NxdnVoiceCall {
                group,
                source: 1234,
                destination: 65000,
            };
            assert_eq!(NxdnVoiceCall::from_message(&call.to_message()), Some(call));
        }
        assert_eq!(NxdnVoiceCall::from_message(&[8; 10]), None);
        assert_eq!(NxdnVoiceCall::from_message(&[1; 3]), None);
    }
}
