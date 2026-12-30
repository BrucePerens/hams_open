// SPDX-License-Identifier: AGPL-3.0-or-later

//! The D-STAR DV bit stream: header channel coding, voice frame layout and frame sync. Bits in, bits out; the GMSK modem
//! is a separate module and no vocoder is involved.
//!
//! A transmission is a bit sync (64 bits of `1010`), the 15 bit frame sync `111011001010000`, the 41 byte routing header
//! coded to 660 bits, then 96 bit frames (72 bits AMBE, 24 bits slow data) and the end pattern. In the first frame of
//! every 21 the slow data field carries the data sync (`55 2D 16`). Bytes go out least significant bit first.
//!
//! Header coding: a rate 1/2, constraint length 3 convolutional code (generators `d+d1+d2`, then `d+d2`) over the 328
//! header bits and 2 zero tail bits, a 24 row interleaver, and the scrambler `x^7+x^4+1` starting from all ones.
//!
//! Our own implementation: nothing is copied. The layout follows JARL's D-STAR specification; the numeric details were
//! read, for facts only, from G4KLX's MMDVM firmware.

use crate::dstar::{dstar_checksum_verify, DStarHeader, DStarHeaderError, DSTAR_HEADER_LEN};

/// Coded header length in bits.
pub const DSTAR_CODED_HEADER_BITS: usize = 660;
/// Slow data field that marks the first frame of each superframe.
pub const DSTAR_DATA_SYNC: [u8; 3] = [0x55, 0x2D, 0x16];
/// Frames in a superframe.
pub const DSTAR_SUPERFRAME: u8 = 21;

const FRAME_BITS: usize = 96;
const BIT_SYNC_BITS: usize = 64;
/// The end of the bit sync followed by the frame sync, as searched for by a receiver.
const FRAME_SYNC: [u8; 3] = [0xAA, 0x6E, 0x0A];
const END_PATTERN: [u8; 6] = [0x55, 0x55, 0x55, 0x55, 0xC8, 0x7A];
/// Superframes in a row without their data sync after which the signal is taken as lost.
const MAX_MISSED_SYNCS: u8 = 2;

fn bits_of(bytes: &[u8]) -> impl Iterator<Item = bool> + '_ {
    bytes
        .iter()
        .flat_map(|&b| (0..8).map(move |i| b >> i & 1 != 0))
}

// [@ANCHOR: ham_digital_modes:dstar_bytes_of]
fn bytes_of<const N: usize>(bits: &[bool]) -> [u8; N] {
    let mut out = [0u8; N];
    for (i, &bit) in bits.iter().take(N * 8).enumerate() {
        out[i / 8] |= u8::from(bit) << (i % 8);
    }
    out
}

/// Where coded bit `i` goes on air.
// [@ANCHOR: ham_digital_modes:dstar_interleaved]
fn interleaved(i: usize) -> usize {
    let row = i % 24;
    let start = if row < 12 {
        28 * row
    } else {
        336 + 27 * (row - 12)
    };
    start + i / 24
}

/// XORs the scrambler sequence onto `bits`. It is its own inverse.
// [@ANCHOR: ham_digital_modes:dstar_scramble]
fn scramble(bits: &mut [bool]) {
    let mut reg = 0x7Fu8;
    for bit in bits {
        let out = (reg >> 3 ^ reg >> 6) & 1;
        reg = (reg << 1 | out) & 0x7F;
        *bit ^= out != 0;
    }
}

/// The two code bits for input `d` in state `s` (bit 0 the previous input, bit 1 the one before).
fn code_bits(d: u8, s: u8) -> [bool; 2] {
    let (d1, d2) = (s & 1, s >> 1);
    [(d ^ d1 ^ d2) != 0, (d ^ d2) != 0]
}

/// Codes a 41 byte header (FCS included) into the 660 bits sent after the frame sync.
// [@ANCHOR: ham_digital_modes:dstar_header_encode]
pub fn dstar_header_encode(header: &[u8; DSTAR_HEADER_LEN]) -> Vec<bool> {
    let mut state = 0u8;
    let mut out = vec![false; DSTAR_CODED_HEADER_BITS];
    for (i, bit) in bits_of(header).chain([false, false]).enumerate() {
        let d = u8::from(bit);
        for (j, c) in code_bits(d, state).into_iter().enumerate() {
            out[interleaved(2 * i + j)] = c;
        }
        state = (state << 1 | d) & 3;
    }
    scramble(&mut out);
    out
}

/// Recovers the 41 header bytes from the 660 received bits (hard decision Viterbi). `None` if the length is wrong or the
/// FCS does not match.
// [@ANCHOR: ham_digital_modes:dstar_header_decode]
pub fn dstar_header_decode(bits: &[bool]) -> Option<[u8; DSTAR_HEADER_LEN]> {
    if bits.len() != DSTAR_CODED_HEADER_BITS {
        return None;
    }
    let mut air = bits.to_vec();
    scramble(&mut air);
    const STEPS: usize = DSTAR_CODED_HEADER_BITS / 2;
    let mut metric = [0, u32::MAX / 2, u32::MAX / 2, u32::MAX / 2];
    let mut back = [[0u8; 4]; STEPS];
    for (i, from) in back.iter_mut().enumerate() {
        let got = [air[interleaved(2 * i)], air[interleaved(2 * i + 1)]];
        let mut next = [u32::MAX; 4];
        for s in 0..4u8 {
            for d in 0..2u8 {
                let c = code_bits(d, s);
                let m = metric[s as usize] + u32::from(c[0] != got[0]) + u32::from(c[1] != got[1]);
                let to = ((s << 1 | d) & 3) as usize;
                if m < next[to] {
                    next[to] = m;
                    from[to] = s;
                }
            }
        }
        metric = next;
    }
    // The two tail bits bring the coder back to state 0.
    let mut state = 0u8;
    let mut data = [false; STEPS];
    for i in (0..STEPS).rev() {
        data[i] = state & 1 != 0;
        state = back[i][state as usize];
    }
    let header: [u8; DSTAR_HEADER_LEN] = bytes_of(&data);
    dstar_checksum_verify(&header).then_some(header)
}

/// One 20 ms frame as sent over the air.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DStarFrame]
pub struct DStarFrame {
    pub ambe: [u8; 9],
    pub slow_data: [u8; 3],
}

/// The whole bit stream of one transmission. The slow data of frames 0, 21, 42, ... is replaced by [`DSTAR_DATA_SYNC`].
// [@ANCHOR: ham_digital_modes:dstar_transmission_bits]
pub fn dstar_transmission_bits(
    header: &DStarHeader,
    frames: &[DStarFrame],
) -> Result<Vec<bool>, DStarHeaderError> {
    let coded = dstar_header_encode(&header.pack_with_fcs()?);
    let mut out: Vec<bool> = (0..BIT_SYNC_BITS).map(|i| i % 2 == 0).collect();
    // The last 15 bits of the pattern: the first 9 are bit sync.
    out.extend(bits_of(&FRAME_SYNC).skip(9));
    out.extend(coded);
    for (i, f) in frames.iter().enumerate() {
        out.extend(bits_of(&f.ambe));
        let first = i % DSTAR_SUPERFRAME as usize == 0;
        out.extend(bits_of(if first {
            &DSTAR_DATA_SYNC
        } else {
            &f.slow_data
        }));
    }
    out.extend(bits_of(&END_PATTERN));
    Ok(out)
}

/// What a receiver found, in the order it was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DStarRxEvent]
pub enum DStarRxEvent {
    /// A frame sync and a header with a good FCS.
    Header(DStarHeader),
    /// A frame sync whose header failed the FCS; voice frames still follow.
    BadHeader,
    /// `seq` is the position in the superframe; at 0 `slow_data` is the data sync, not data.
    Frame { seq: u8, frame: DStarFrame },
    /// The end pattern.
    End,
    /// The data syncs stopped arriving.
    Lost,
}

/// Bits of `pattern` that differ from the stream starting at `at`; `usize::MAX` if it does not fit.
// [@ANCHOR: ham_digital_modes:dstar_errors]
fn errors(bits: &[bool], at: usize, pattern: &[u8], invert: bool) -> usize {
    match bits.get(at..at + pattern.len() * 8) {
        Some(w) => w
            .iter()
            .zip(bits_of(pattern))
            .filter(|&(&b, p)| (b ^ invert) != p)
            .count(),
        None => usize::MAX,
    }
}

/// Finds the transmissions in a received bit stream. Either polarity is accepted. A transmission whose start was missed is
/// picked up at its next data sync, and a slip of one bit is corrected at a data sync. A last frame cut short is dropped.
// [@ANCHOR: ham_digital_modes:dstar_receive]
pub fn dstar_receive(bits: &[bool]) -> Vec<DStarRxEvent> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + FRAME_SYNC.len() * 8 <= bits.len() {
        let found = [false, true].into_iter().find_map(|inv| {
            if errors(bits, at, &FRAME_SYNC, inv) <= 2 {
                Some((inv, true))
            } else if at >= 72 && errors(bits, at, &DSTAR_DATA_SYNC, inv) == 0 {
                Some((inv, false))
            } else {
                None
            }
        });
        let Some((invert, from_header)) = found else {
            at += 1;
            continue;
        };
        let start = if from_header {
            let start = at + FRAME_SYNC.len() * 8;
            let Some(coded) = bits.get(start..start + DSTAR_CODED_HEADER_BITS) else {
                break;
            };
            let coded: Vec<bool> = coded.iter().map(|&b| b ^ invert).collect();
            out.push(match dstar_header_decode(&coded) {
                Some(h) => {
                    let body = h[..39].try_into().expect("39 of 41 bytes");
                    DStarRxEvent::Header(DStarHeader::unpack(body))
                }
                None => DStarRxEvent::BadHeader,
            });
            start + DSTAR_CODED_HEADER_BITS
        } else {
            at - 72
        };
        at = receive_frames(bits, start, invert, &mut out);
    }
    out
}

/// Reads frames from `at` until the end pattern, loss of sync or the end of the bits. Returns where to search next.
// [@ANCHOR: ham_digital_modes:dstar_receive_frames]
fn receive_frames(
    bits: &[bool],
    mut at: usize,
    invert: bool,
    out: &mut Vec<DStarRxEvent>,
) -> usize {
    let mut seq = 0u8;
    let mut missed = 0u8;
    loop {
        if errors(bits, at, &END_PATTERN, invert) <= 2 {
            out.push(DStarRxEvent::End);
            return at + END_PATTERN.len() * 8;
        }
        if seq == 0 {
            let slip = [at, at.wrapping_sub(1), at + 1]
                .into_iter()
                .find(|&a| errors(bits, a.wrapping_add(72), &DSTAR_DATA_SYNC, invert) <= 2);
            match slip {
                Some(a) => (at, missed) = (a, 0),
                None => missed += 1,
            }
            if missed >= MAX_MISSED_SYNCS {
                out.push(DStarRxEvent::Lost);
                return at;
            }
        }
        let Some(w) = bits.get(at..at + FRAME_BITS) else {
            return bits.len();
        };
        let w: Vec<bool> = w.iter().map(|&b| b ^ invert).collect();
        let frame = DStarFrame {
            ambe: bytes_of(&w[..72]),
            slow_data: bytes_of(&w[72..]),
        };
        out.push(DStarRxEvent::Frame { seq, frame });
        seq = (seq + 1) % DSTAR_SUPERFRAME;
        at += FRAME_BITS;
    }
}

/// Where the streaming receiver is in the bit stream (positions are in its buffer).
// [@ANCHOR: ham_digital_modes:DStarStreamState]
enum DStarStreamState {
    Hunting,
    /// A frame sync was seen; its header starts at `at`.
    Header,
    Frames {
        seq: u8,
        missed: u8,
    },
}

/// [`dstar_receive`] for bits that arrive in pieces: events come out as soon as their bits are in.
// [@ANCHOR: ham_digital_modes:DStarReceiver]
pub struct DStarReceiver {
    bits: Vec<bool>,
    at: usize,
    invert: bool,
    state: DStarStreamState,
}

impl Default for DStarReceiver {
    // [@ANCHOR: ham_digital_modes:dstar_receiver_default]
    fn default() -> Self {
        Self {
            bits: Vec::new(),
            at: 0,
            invert: false,
            state: DStarStreamState::Hunting,
        }
    }
}

impl DStarReceiver {
    // [@ANCHOR: ham_digital_modes:dstar_receiver_push]
    pub fn push(&mut self, bits: &[bool]) -> Vec<DStarRxEvent> {
        self.bits.extend_from_slice(bits);
        let mut out = Vec::new();
        while self.step(false, &mut out) {}
        // A data sync found late points 72 bits back; nothing looks further.
        let gone = self.at.saturating_sub(FRAME_BITS).min(self.bits.len());
        self.bits.drain(..gone);
        self.at -= gone;
        out
    }

    /// What is still in the buffer when the bits end.
    // [@ANCHOR: ham_digital_modes:dstar_receiver_finish]
    pub fn finish(mut self) -> Vec<DStarRxEvent> {
        let mut out = Vec::new();
        while self.step(true, &mut out) {}
        out
    }

    /// One hunting position, header or frame; false when more bits are needed. `last`: no more are coming.
    // [@ANCHOR: ham_digital_modes:dstar_receiver_step]
    fn step(&mut self, last: bool, out: &mut Vec<DStarRxEvent>) -> bool {
        let have = self.bits.len();
        match self.state {
            DStarStreamState::Hunting => {
                if self.at + FRAME_SYNC.len() * 8 > have {
                    return false;
                }
                let at = self.at;
                let found = [false, true].into_iter().find_map(|inv| {
                    if errors(&self.bits, at, &FRAME_SYNC, inv) <= 2 {
                        Some((inv, true))
                    } else if at >= 72 && errors(&self.bits, at, &DSTAR_DATA_SYNC, inv) == 0 {
                        Some((inv, false))
                    } else {
                        None
                    }
                });
                match found {
                    Some((invert, true)) => {
                        self.invert = invert;
                        self.at = at + FRAME_SYNC.len() * 8;
                        self.state = DStarStreamState::Header;
                    }
                    Some((invert, false)) => {
                        self.invert = invert;
                        self.at = at - 72;
                        self.state = DStarStreamState::Frames { seq: 0, missed: 0 };
                    }
                    None => self.at += 1,
                }
            }
            DStarStreamState::Header => {
                let Some(coded) = self.bits.get(self.at..self.at + DSTAR_CODED_HEADER_BITS) else {
                    return false;
                };
                let coded: Vec<bool> = coded.iter().map(|&b| b ^ self.invert).collect();
                out.push(match dstar_header_decode(&coded) {
                    Some(h) => {
                        let body = h[..39].try_into().expect("39 of 41 bytes");
                        DStarRxEvent::Header(DStarHeader::unpack(body))
                    }
                    None => DStarRxEvent::BadHeader,
                });
                self.at += DSTAR_CODED_HEADER_BITS;
                self.state = DStarStreamState::Frames { seq: 0, missed: 0 };
            }
            DStarStreamState::Frames { seq, mut missed } => {
                let end = END_PATTERN.len() * 8;
                if !last && have < self.at + end {
                    return false;
                }
                if errors(&self.bits, self.at, &END_PATTERN, self.invert) <= 2 {
                    out.push(DStarRxEvent::End);
                    self.at += end;
                    self.state = DStarStreamState::Hunting;
                    return true;
                }
                // A data sync may sit one bit late, so wait for that bit too.
                if !last && have < self.at + FRAME_BITS + usize::from(seq == 0) {
                    return false;
                }
                if seq == 0 {
                    let at = self.at;
                    let slip = [at, at.wrapping_sub(1), at + 1].into_iter().find(|&a| {
                        errors(
                            &self.bits,
                            a.wrapping_add(72),
                            &DSTAR_DATA_SYNC,
                            self.invert,
                        ) <= 2
                    });
                    match slip {
                        Some(a) => (self.at, missed) = (a, 0),
                        None => missed += 1,
                    }
                    if missed >= MAX_MISSED_SYNCS {
                        out.push(DStarRxEvent::Lost);
                        self.state = DStarStreamState::Hunting;
                        return true;
                    }
                }
                let Some(w) = self.bits.get(self.at..self.at + FRAME_BITS) else {
                    self.at = have;
                    self.state = DStarStreamState::Hunting;
                    return false;
                };
                let w: Vec<bool> = w.iter().map(|&b| b ^ self.invert).collect();
                let frame = DStarFrame {
                    ambe: bytes_of(&w[..72]),
                    slow_data: bytes_of(&w[72..]),
                };
                out.push(DStarRxEvent::Frame { seq, frame });
                self.at += FRAME_BITS;
                self.state = DStarStreamState::Frames {
                    seq: (seq + 1) % DSTAR_SUPERFRAME,
                    missed,
                };
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> DStarHeader {
        DStarHeader {
            flags: [0; 3],
            rpt2: "DIRECT".into(),
            rpt1: "DIRECT".into(),
            ur_call: "CQCQCQ".into(),
            my_call: "K6BP".into(),
            my_call_suffix: "TEST".into(),
        }
    }

    fn frames(n: usize) -> Vec<DStarFrame> {
        (0..n)
            .map(|i| DStarFrame {
                ambe: std::array::from_fn(|k| (i * 7 + k * 13) as u8),
                slow_data: if i % 21 == 0 {
                    DSTAR_DATA_SYNC
                } else {
                    [i as u8, 0x4F, 0x93]
                },
            })
            .collect()
    }

    fn expected(f: &[DStarFrame], from: usize) -> Vec<DStarRxEvent> {
        f.iter()
            .enumerate()
            .skip(from)
            .map(|(i, &frame)| DStarRxEvent::Frame {
                seq: (i % 21) as u8,
                frame,
            })
            .chain([DStarRxEvent::End])
            .collect()
    }

    #[test]
    // Tests [@ANCHOR: ham_digital_modes:dstar_scramble]
    // Tests [@ANCHOR: ham_digital_modes:dstar_interleaved]
    // Tests [@ANCHOR: ham_digital_modes:dstar_bytes_of]
    // Tests [@ANCHOR: ham_digital_modes:dstar_header_encode]
    fn the_interleaver_is_a_permutation_and_the_scrambler_starts_as_published() {
        let mut seen: Vec<usize> = (0..660).map(interleaved).collect();
        assert_eq!(&seen[..3], &[0, 28, 56]);
        assert_eq!(&seen[23..26], &[633, 1, 29]);
        seen.sort_unstable();
        assert!(seen.iter().copied().eq(0..660));
        let mut s = [false; 24];
        scramble(&mut s);
        // The sequence 0000 1110 1111 0010 1100 1001, first bit first.
        assert_eq!(bytes_of::<3>(&s), [0x70, 0x4F, 0x93]);
        // A header of zeros codes to zeros, so only the scrambler shows.
        let mut zeros = dstar_header_encode(&[0; 41]);
        scramble(&mut zeros);
        assert!(zeros.iter().all(|&b| !b));
    }

    #[test]
    // Tests [@ANCHOR: ham_digital_modes:dstar_header_decode]
    fn header_coding_round_trips_and_corrects_scattered_errors() {
        let h = header().pack_with_fcs().unwrap();
        let mut bits = dstar_header_encode(&h);
        assert_eq!(bits.len(), 660);
        assert_eq!(dstar_header_decode(&bits), Some(h));
        for i in (5..660).step_by(31) {
            bits[i] ^= true;
        }
        assert_eq!(dstar_header_decode(&bits), Some(h));
        assert_eq!(dstar_header_decode(&bits[1..]), None);
        for b in &mut bits[..200] {
            *b ^= true;
        }
        assert_eq!(dstar_header_decode(&bits), None);
    }

    #[test]
    // Tests [@ANCHOR: ham_digital_modes:dstar_transmission_bits]
    // Tests [@ANCHOR: ham_digital_modes:dstar_receive]
    // Tests [@ANCHOR: ham_digital_modes:DStarFrame]
    // Tests [@ANCHOR: ham_digital_modes:DStarRxEvent]
    fn a_transmission_is_received_in_either_polarity() {
        let f = frames(45);
        let bits = dstar_transmission_bits(&header(), &f).unwrap();
        assert_eq!(bits.len(), 64 + 15 + 660 + 45 * 96 + 48);
        let sync: String = bits[64..79]
            .iter()
            .map(|&b| if b { '1' } else { '0' })
            .collect();
        assert_eq!(sync, "111011001010000");
        let mut want = vec![DStarRxEvent::Header(header())];
        want.extend(expected(&f, 0));
        assert_eq!(dstar_receive(&bits), want);
        let inverted: Vec<bool> = bits.iter().map(|&b| !b).collect();
        assert_eq!(dstar_receive(&inverted), want);
    }

    #[test]
    // Tests [@ANCHOR: ham_digital_modes:dstar_receive_frames]
    // Tests [@ANCHOR: ham_digital_modes:dstar_errors]
    // Tests [@ANCHOR: ham_digital_modes:dstar_receive]
    fn late_entry_a_bit_slip_and_lost_signal() {
        let f = frames(70);
        let bits = dstar_transmission_bits(&header(), &f).unwrap();
        let body = 64 + 15 + 660;
        // Joined in the middle of the first superframe.
        assert_eq!(dstar_receive(&bits[body + 500..]), expected(&f, 21));
        // One bit dropped in frame 30: frames after the next data sync are whole again.
        let mut slipped = bits.clone();
        slipped.remove(body + 30 * 96 + 3);
        let got = dstar_receive(&slipped);
        assert!(got.ends_with(&expected(&f, 42)));
        // The signal stops after 10 frames and noise-free zeros follow.
        let mut cut = bits[..body + 10 * 96].to_vec();
        cut.extend([false; 96 * 60]);
        let got = dstar_receive(&cut);
        assert_eq!(got.last(), Some(&DStarRxEvent::Lost));
        assert_eq!(got.len(), 1 + 42 + 1);
    }

    #[test]
    // Tests [@ANCHOR: ham_digital_modes:dstar_receive]
    fn a_damaged_header_is_reported_and_voice_still_comes_through() {
        let f = frames(5);
        let mut bits = dstar_transmission_bits(&header(), &f).unwrap();
        for b in &mut bits[100..300] {
            *b ^= true;
        }
        let mut want = vec![DStarRxEvent::BadHeader];
        want.extend(expected(&f, 0));
        assert_eq!(dstar_receive(&bits), want);
        assert!(dstar_receive(&[]).is_empty());
        assert!(dstar_receive(&[false; 2000]).is_empty());
    }

    // Tests [@ANCHOR: ham_digital_modes:DStarReceiver]
    // Tests [@ANCHOR: ham_digital_modes:DStarStreamState]
    // Tests [@ANCHOR: ham_digital_modes:dstar_receiver_default]
    // Tests [@ANCHOR: ham_digital_modes:dstar_receiver_push]
    // Tests [@ANCHOR: ham_digital_modes:dstar_receiver_finish]
    // Tests [@ANCHOR: ham_digital_modes:dstar_receiver_step]
    #[test]
    fn bits_in_pieces_give_the_same_events_as_all_at_once() {
        let f = frames(70);
        let one = dstar_transmission_bits(&header(), &f).unwrap();
        // Two transmissions with idle bits between, a late entry, an inverted copy, a one bit slip, a lost signal, a cut end.
        let mut two = one.clone();
        two.extend([false; 300]);
        two.extend(&one);
        let inverted: Vec<bool> = one.iter().map(|&b| !b).collect();
        let late = one[2000..].to_vec();
        let mut slip = one.clone();
        slip.remove(1500);
        let mut lost = one[..3000].to_vec();
        lost.extend((0..6000u32).map(|i| i.wrapping_mul(2654435761) & 0x800 != 0));
        for bits in [
            two,
            inverted,
            late,
            slip,
            lost,
            one[..one.len() - 60].to_vec(),
        ] {
            let whole = dstar_receive(&bits);
            assert!(!whole.is_empty());
            for size in [1, 17, 96, bits.len()] {
                let mut rx = DStarReceiver::default();
                let mut got: Vec<_> = bits.chunks(size).flat_map(|c| rx.push(c)).collect();
                got.extend(rx.finish());
                assert_eq!(got, whole, "pieces of {size}, {} bits", bits.len());
            }
        }
    }
}
