// SPDX-License-Identifier: AGPL-3.0-or-later

//! DMR forward error correction pieces of ETSI TS 102 361-1 for the common Hamming codes and the CACH (the 24-bit channel
//! that carries the slot access type, the slot number and a 17-bit fragment of the short link control). Our own code written
//! from the open standard; no third-party code is copied.
//!
//! Words are integers with the first transmitted bit as the most significant: the data bits d0.., then the parity bits c0..
//! (systematic). A code corrects any single bit error; the extended (16, 11, 4) code also notices a double error.

/// What a word could not be decoded to: the syndrome matches no single bit error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrFecUncorrectable]
pub struct DmrFecUncorrectable;

/// A systematic single-error-correcting code: `k` data bits and, per parity bit, the data bit indexes it covers (d0 first).
// [@ANCHOR: ham_digital_modes:DmrHamming]
#[derive(Debug, Clone, Copy)]
pub struct DmrHamming {
    /// Data bits.
    pub k: u32,
    parity: &'static [&'static [u32]],
}

/// Hamming (7, 4, 3).
pub const HAMMING_7_4: DmrHamming = DmrHamming {
    k: 4,
    parity: &[&[0, 1, 2], &[1, 2, 3], &[0, 1, 3]],
};
/// Hamming (13, 9, 3).
pub const HAMMING_13_9: DmrHamming = DmrHamming {
    k: 9,
    parity: &[
        &[0, 1, 3, 5, 6],
        &[0, 1, 2, 4, 6, 7],
        &[0, 1, 2, 3, 5, 7, 8],
        &[0, 2, 4, 5, 8],
    ],
};
/// Hamming (15, 11, 3).
pub const HAMMING_15_11: DmrHamming = DmrHamming {
    k: 11,
    parity: &[
        &[0, 1, 2, 3, 5, 7, 8],
        &[1, 2, 3, 4, 6, 8, 9],
        &[2, 3, 4, 5, 7, 9, 10],
        &[0, 1, 2, 4, 6, 7, 10],
    ],
};
/// Hamming (16, 11, 4): the (15, 11) code plus an overall parity bit, so a double error is noticed.
pub const HAMMING_16_11: DmrHamming = DmrHamming {
    k: 11,
    parity: &[
        &[0, 1, 2, 3, 5, 7, 8],
        &[1, 2, 3, 4, 6, 8, 9],
        &[2, 3, 4, 5, 7, 9, 10],
        &[0, 1, 2, 4, 6, 7, 10],
        &[0, 2, 5, 6, 8, 9, 10],
    ],
};
impl DmrHamming {
    /// Word length in bits.
    // [@ANCHOR: ham_digital_modes:DmrHamming_bits]
    pub fn bits(&self) -> u32 {
        self.k + self.parity.len() as u32
    }

    /// The parity bits (c0 the most significant) for `data` (k bits, d0 the most significant).
    fn parity_of(&self, data: u32) -> u32 {
        self.parity.iter().fold(0, |acc, covers| {
            let bit = covers
                .iter()
                .fold(0, |x, d| x ^ (data >> (self.k - 1 - d)) & 1);
            acc << 1 | bit
        })
    }

    /// The word for `data` (k bits, d0 the most significant).
    // [@ANCHOR: ham_digital_modes:DmrHamming_encode]
    pub fn encode(&self, data: u32) -> u32 {
        let data = data & ((1 << self.k) - 1);
        data << self.parity.len() | self.parity_of(data)
    }

    /// The data bits of `word` and how many bit errors were corrected (0 or 1), or `DmrFecUncorrectable`.
    // [@ANCHOR: ham_digital_modes:DmrHamming_decode]
    pub fn decode(&self, word: u32) -> Result<(u32, u8), DmrFecUncorrectable> {
        let word = word & ((1 << self.bits()) - 1);
        let r = self.parity.len() as u32;
        let syndrome = |w: u32| self.parity_of(w >> r) ^ (w & ((1 << r) - 1));
        let s = syndrome(word);
        if s == 0 {
            return Ok((word >> r, 0));
        }
        (0..self.bits())
            .find(|b| syndrome(word ^ 1 << b) == 0)
            .map(|b| ((word ^ 1 << b) >> r, 1))
            .ok_or(DmrFecUncorrectable)
    }
}

/// Hamming (17, 12, 3).
pub const HAMMING_17_12: DmrHamming = DmrHamming {
    k: 12,
    parity: &[
        &[0, 1, 2, 3, 6, 7, 9],
        &[0, 1, 2, 3, 4, 7, 8, 10],
        &[1, 2, 3, 4, 5, 8, 9, 11],
        &[0, 1, 4, 5, 7, 10],
        &[0, 1, 2, 5, 6, 8, 11],
    ],
};

/// A systematic block code given by the parity of each single data bit (a generator matrix), decoded by nearest codeword.
// [@ANCHOR: ham_digital_modes:DmrBlock]
#[derive(Debug, Clone, Copy)]
pub struct DmrBlock {
    /// Data bits.
    pub k: u32,
    /// Parity bits.
    pub r: u32,
    rows: &'static [u32],
    t: u32,
}

/// The slot type code Golay (20, 8): colour code and data type in, 20 bits out.
pub const GOLAY_20_8: DmrBlock = DmrBlock {
    k: 8,
    r: 12,
    rows: &[0x8eb, 0x93e, 0xa97, 0xdc6, 0x367, 0x6cd, 0xd99, 0x3da],
    t: 3,
};
/// The embedded signalling EMB code QR (16, 7, 6): colour code, PI and LCSS in, 16 bits out.
pub const QR_16_7: DmrBlock = DmrBlock {
    k: 7,
    r: 9,
    rows: &[0x73, 0xe5, 0x1c9, 0x1e2, 0x1b7, 0x11e, 0x4f],
    t: 2,
};

impl DmrBlock {
    /// The word for `data` (k bits, first bit most significant).
    // [@ANCHOR: ham_digital_modes:DmrBlock_encode]
    pub fn encode(&self, data: u32) -> u32 {
        let data = data & ((1 << self.k) - 1);
        let parity = (0..self.k)
            .filter(|i| data >> i & 1 == 1)
            .fold(0, |p, i| p ^ self.rows[i as usize]);
        data << self.r | parity
    }

    /// The data of the codeword nearest `word`, when it is within the correctable errors and unique.
    // [@ANCHOR: ham_digital_modes:DmrBlock_decode]
    pub fn decode(&self, word: u32) -> Result<u32, DmrFecUncorrectable> {
        let word = word & ((1 << (self.k + self.r)) - 1);
        let mut best: Option<(u32, u32)> = None;
        let mut tie = false;
        for x in 0..1u32 << self.k {
            let d = (self.encode(x) ^ word).count_ones();
            match best {
                Some((bd, _)) if d > bd => {}
                Some((bd, _)) if d == bd => tie = true,
                _ => {
                    best = Some((d, x));
                    tie = false;
                }
            }
        }
        match best {
            Some((d, x)) if d <= self.t && !tie => Ok(x),
            _ => Err(DmrFecUncorrectable),
        }
    }
}

/// Colour code and data type from the 20 slot type bits (the 10 bits before and the 10 after the centre of a burst).
// [@ANCHOR: ham_digital_modes:dmr_slot_type_decode]
pub fn dmr_slot_type_decode(word: u32) -> Result<(u8, u8), DmrFecUncorrectable> {
    let d = GOLAY_20_8.decode(word)?;
    Ok(((d >> 4) as u8, (d & 15) as u8))
}

/// One CACH: the TACT fields and the short link control fragment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrCach]
pub struct DmrCach {
    /// Access type: the channel is busy with inbound traffic.
    pub at: bool,
    /// Timeslot of the burst that follows: false slot 1, true slot 2.
    pub tc: bool,
    /// Link control start/stop (2 bits).
    pub lcss: u8,
    /// 17 bits of the short link control, in order, first bit most significant.
    pub short_lc: u32,
}

/// Positions of the seven TACT bits (AT, TC, LCSS1, LCSS0, parity 0..2) counted from the first transmitted bit; the other 17
/// positions carry the short link control in order.
const TACT_POSITIONS: [u32; 7] = [0, 4, 8, 12, 14, 18, 22];

/// Cut a 24-bit CACH (first transmitted bit most significant) into its fields, correcting one bit error in the TACT.
// [@ANCHOR: ham_digital_modes:dmr_cach_decode]
pub fn dmr_cach_decode(cach: u32) -> Result<DmrCach, DmrFecUncorrectable> {
    let (mut tact, mut lc) = (0u32, 0u32);
    for pos in 0..24 {
        let bit = cach >> (23 - pos) & 1;
        if TACT_POSITIONS.contains(&pos) {
            tact = tact << 1 | bit;
        } else {
            lc = lc << 1 | bit;
        }
    }
    let (d, _) = HAMMING_7_4.decode(tact)?;
    Ok(DmrCach {
        at: d & 8 != 0,
        tc: d & 4 != 0,
        lcss: (d & 3) as u8,
        short_lc: lc,
    })
}

/// The 24-bit CACH for these fields.
// [@ANCHOR: ham_digital_modes:dmr_cach_encode]
pub fn dmr_cach_encode(c: &DmrCach) -> u32 {
    let tact = HAMMING_7_4.encode((c.at as u32) << 3 | (c.tc as u32) << 2 | (c.lcss & 3) as u32);
    let (mut ti, mut li, mut out) = (0, 0, 0u32);
    for pos in 0..24 {
        let bit = if TACT_POSITIONS.contains(&pos) {
            ti += 1;
            tact >> (7 - ti) & 1
        } else {
            li += 1;
            c.short_lc >> (17 - li) & 1
        };
        out = out << 1 | bit;
    }
    out
}

/// Bit `i` of a packed array, first bit most significant.
fn bit_of(bytes: &[u8], i: usize) -> u8 {
    bytes[i / 8] >> (7 - i % 8) & 1
}

/// The 196 BPTC bits of a burst's two payload halves in matrix order (the first bit, R(3), is not used).
const BPTC_BITS: usize = 196;
/// Data bit positions in the 13 by 15 matrix, row by row: 8 bits in row 0 (after R(3) and the three reserved bits R(0..2)),
/// then 11 in each of rows 1 to 8.
// [@ANCHOR: ham_digital_modes:bptc_data_position]
fn bptc_data_position(n: usize) -> usize {
    if n < 8 {
        4 + n
    } else {
        let (row, col) = ((n - 8) / 11 + 1, (n - 8) % 11);
        1 + row * 15 + col
    }
}

/// The matrix (de-interleaved) bit at index `a` comes from transmitted bit `a * 181 mod 196`.
fn bptc_matrix(raw: &[u8; 25]) -> [u8; BPTC_BITS] {
    std::array::from_fn(|a| bit_of(raw, a * 181 % BPTC_BITS))
}

/// BPTC (196, 96): the 12 bytes of a link control or data header become a 13 by 15 matrix (rows Hamming (15, 11), columns
/// Hamming (13, 9)), interleaved by `a * 181 mod 196`. Returns the 196 transmitted bits, first bit most significant, 25 bytes
/// with the last 4 bits zero. The bits are the burst's first 98 and last 98 payload bits in that order.
// [@ANCHOR: ham_digital_modes:bptc_196_96_encode]
pub fn bptc_196_96_encode(data: &[u8; 12]) -> [u8; 25] {
    let mut m = [0u8; BPTC_BITS];
    for n in 0..96 {
        m[bptc_data_position(n)] = bit_of(data, n);
    }
    let word = |m: &[u8; BPTC_BITS], idx: &dyn Fn(usize) -> usize, k: u32| {
        (0..k as usize).fold(0u32, |w, i| w << 1 | m[idx(i)] as u32)
    };
    for r in 0..9 {
        let w = HAMMING_15_11.encode(word(&m, &|i| 1 + r * 15 + i, 11));
        for i in 0..15 {
            m[1 + r * 15 + i] = (w >> (14 - i) & 1) as u8;
        }
    }
    for c in 0..15 {
        let w = HAMMING_13_9.encode(word(&m, &|i| 1 + c + i * 15, 9));
        for i in 0..13 {
            m[1 + c + i * 15] = (w >> (12 - i) & 1) as u8;
        }
    }
    let mut out = [0u8; 25];
    for (a, &bit) in m.iter().enumerate() {
        let t = a * 181 % BPTC_BITS;
        out[t / 8] |= bit << (7 - t % 8);
    }
    out
}

/// The 12 data bytes of a BPTC (196, 96) block, correcting what the row and column codes can (up to five passes over the 15
/// columns and 9 data rows); `DmrFecUncorrectable` when the matrix still fails a check afterwards.
// [@ANCHOR: ham_digital_modes:bptc_196_96_decode]
pub fn bptc_196_96_decode(raw: &[u8; 25]) -> Result<[u8; 12], DmrFecUncorrectable> {
    let mut m = bptc_matrix(raw);
    // The 15 columns (13 bits each) and 9 rows (15 bits each) as (code, start, step, length).
    let lines: Vec<(DmrHamming, usize, usize, usize)> = (0..15)
        .map(|c| (HAMMING_13_9, 1 + c, 15, 13))
        .chain((0..9).map(|r| (HAMMING_15_11, 1 + r * 15, 1, 15)))
        .collect();
    let read = |m: &[u8; BPTC_BITS], (_, start, step, len): (DmrHamming, usize, usize, usize)| {
        (0..len).fold(0u32, |w, i| w << 1 | m[start + i * step] as u32)
    };
    let mut changed = true;
    for _ in 0..5 {
        if !changed {
            break;
        }
        changed = false;
        for &line in &lines {
            let (code, start, step, len) = line;
            let w = read(&m, line);
            if let Ok((data, _)) = code.decode(w) {
                let fixed = code.encode(data);
                if fixed != w {
                    changed = true;
                    for i in 0..len {
                        m[start + i * step] = (fixed >> (len - 1 - i) & 1) as u8;
                    }
                }
            }
        }
    }
    for &line in &lines {
        let (code, ..) = line;
        let w = read(&m, line);
        if code.decode(w) != Ok((w >> (code.bits() - code.k), 0)) {
            return Err(DmrFecUncorrectable);
        }
    }
    let mut out = [0u8; 12];
    for n in 0..96 {
        out[n / 8] |= m[bptc_data_position(n)] << (7 - n % 8);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODES: [(&str, DmrHamming, u32, u32); 5] = [
        ("17_12", HAMMING_17_12, 17, 3),
        ("7_4", HAMMING_7_4, 7, 3),
        ("13_9", HAMMING_13_9, 13, 3),
        ("15_11", HAMMING_15_11, 15, 3),
        ("16_11", HAMMING_16_11, 16, 4),
    ];

    // Tests [@ANCHOR: ham_digital_modes:DmrHamming_bits]
    // Tests [@ANCHOR: ham_digital_modes:DmrHamming_encode]
    // Tests [@ANCHOR: ham_digital_modes:DmrHamming]
    #[test]
    fn each_code_has_the_stated_length_and_minimum_distance() {
        for (name, c, n, d) in CODES {
            assert_eq!(c.bits(), n, "{name}");
            let words: Vec<u32> = (0..1u32 << c.k).map(|x| c.encode(x)).collect();
            assert_eq!(words[0], 0, "{name}: linear");
            let min = words[1..].iter().map(|w| w.count_ones()).min().unwrap();
            assert_eq!(
                min, d,
                "{name}: minimum weight of a linear code is its distance"
            );
            for x in 0..1u32 << c.k {
                assert_eq!(
                    c.encode(x) >> (n - c.k),
                    x,
                    "{name}: data is the leading bits"
                );
            }
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrHamming_decode]
    #[test]
    fn a_single_bit_error_anywhere_is_corrected() {
        for (name, c, n, _) in CODES {
            for x in 0..1u32 << c.k {
                let w = c.encode(x);
                assert_eq!(c.decode(w), Ok((x, 0)), "{name}");
                for b in 0..n {
                    assert_eq!(
                        c.decode(w ^ (1 << b)),
                        Ok((x, 1)),
                        "{name} data {x} bit {b}"
                    );
                }
            }
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrFecUncorrectable]
    #[test]
    fn the_extended_code_refuses_a_double_error() {
        let c = HAMMING_16_11;
        let w = c.encode(0x2a5);
        for a in 0..16 {
            for b in a + 1..16 {
                assert_eq!(c.decode(w ^ (1 << a) ^ (1 << b)), Err(DmrFecUncorrectable));
            }
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrCach]
    // Tests [@ANCHOR: ham_digital_modes:dmr_cach_encode]
    // Tests [@ANCHOR: ham_digital_modes:dmr_cach_decode]
    #[test]
    fn a_cach_round_trips_and_survives_one_bad_tact_bit() {
        let c = DmrCach {
            at: true,
            tc: false,
            lcss: 2,
            short_lc: 0x1_5a5a,
        };
        let w = dmr_cach_encode(&c);
        assert!(w < 1 << 24);
        assert_eq!(dmr_cach_decode(w), Ok(c));
        // the TACT sits at positions 0, 4, 8, 12, 14, 18, 22 counted from the first transmitted bit
        for pos in [0u32, 4, 8, 12, 14, 18, 22] {
            assert_eq!(
                dmr_cach_decode(w ^ (1 << (23 - pos))),
                Ok(c),
                "TACT position {pos}"
            );
        }
        // a flipped payload bit is not correctable here: it passes through (the short LC has its own checksum)
        assert_eq!(
            dmr_cach_decode(w ^ (1 << 22)).unwrap().short_lc,
            c.short_lc ^ (1 << 16)
        );
        // TACT layout: with no other bits set, AT alone is the first transmitted bit
        let only_at = dmr_cach_encode(&DmrCach {
            at: true,
            tc: false,
            lcss: 0,
            short_lc: 0,
        });
        assert_eq!(only_at >> 23, 1);
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_cach_encode]
    #[test]
    fn the_tact_matches_the_published_transmit_rule() {
        // Known answers from the open MMDVM modem firmware's CACH rule (read for the facts only): the TACT is AT, TC, LCSS1,
        // LCSS0 then h0 = AT^TC^LCSS1, h1 = TC^LCSS1^LCSS0, h2 = AT^TC^LCSS0, at CACH positions 0, 4, 8, 12, 14, 18, 22.
        for (at, tc, lcss) in [
            (false, false, 1u8),
            (true, false, 3),
            (false, true, 2),
            (true, true, 0),
            (true, true, 3),
        ] {
            let (a, t, l1, l0) = (at as u32, tc as u32, (lcss >> 1) as u32, (lcss & 1) as u32);
            let tact = [a, t, l1, l0, a ^ t ^ l1, t ^ l1 ^ l0, a ^ t ^ l0];
            let mut want = 0u32;
            for (bit, pos) in tact.iter().zip([0u32, 4, 8, 12, 14, 18, 22]) {
                want |= bit << (23 - pos);
            }
            let got = dmr_cach_encode(&DmrCach {
                at,
                tc,
                lcss,
                short_lc: 0,
            });
            assert_eq!(got, want, "at {at} tc {tc} lcss {lcss}");
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrBlock]
    // Tests [@ANCHOR: ham_digital_modes:DmrBlock_encode]
    // Tests [@ANCHOR: ham_digital_modes:DmrBlock_decode]
    #[test]
    fn the_slot_type_golay_and_the_emb_qr_codes_have_their_distance_and_correct_errors() {
        for (name, c, d) in [("golay_20_8", GOLAY_20_8, 8u32), ("qr_16_7", QR_16_7, 6)] {
            let words: Vec<u32> = (0..1u32 << c.k).map(|x| c.encode(x)).collect();
            let min = words[1..].iter().map(|w| w.count_ones()).min().unwrap();
            assert_eq!(min, d, "{name}");
            for x in [0u32, 1, 0x12, (1 << c.k) - 1] {
                let w = c.encode(x);
                assert_eq!(c.decode(w), Ok(x), "{name}");
                for a in 0..c.k + c.r {
                    assert_eq!(c.decode(w ^ 1 << a), Ok(x), "{name} one error");
                    for b in a + 1..c.k + c.r {
                        assert_eq!(c.decode(w ^ 1 << a ^ 1 << b), Ok(x), "{name} two errors");
                    }
                }
            }
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_slot_type_decode]
    #[test]
    fn the_slot_type_of_a_published_terminator_burst_is_colour_code_1_terminator_with_lc() {
        // The "DT Terminator with LC, empty" burst in the open MMDVM firmware (33 bytes, colour code 1). The slot type is 10 bits
        // either side of the 48-bit centre: bits 98..108 and 156..166.
        let b: [u8; 33] = [
            0x00, 0xCC, 0x01, 0x80, 0x01, 0x94, 0x01, 0x48, 0x08, 0xB0, 0x08, 0x80, 0x04, 0xAD,
            0xFF, 0x57, 0xD7, 0x5D, 0xF5, 0xD9, 0x65, 0x90, 0x01, 0x78, 0x00, 0xD0, 0x08, 0x40,
            0x14, 0x00, 0x0D, 0x80, 0x15,
        ];
        let bit = |i: usize| (b[i / 8] >> (7 - i % 8) & 1) as u32;
        let word = (98..108).chain(156..166).fold(0u32, |w, i| w << 1 | bit(i));
        assert_eq!(word, 0x12a59);
        assert_eq!(dmr_slot_type_decode(word), Ok((1, 2)));
        assert_eq!(
            dmr_slot_type_decode(word ^ 0b100_0000_0100_0000_0000),
            Ok((1, 2))
        );
    }

    /// 12 data bytes and the 196 BPTC bits (25 bytes, last 4 bits zero) that the open MMDVM encoder gives for them.
    const BPTC_VECTORS: [(&str, &str); 5] = [
        (
            "000000000000000000000000",
            "00000000000000000000000000000000000000000000000000",
        ),
        (
            "0102030405060708090a0b0c",
            "06d105f900e810530122d2408782b38cbc209230f9c1427040",
        ),
        (
            "ff00ff00ff00ff00ff00ff00",
            "6a9256b7a9724abda46a1b5422a95e5eb1a5661a9825c95e70",
        ),
        (
            "800000000000000000000001",
            "40058000002c0008013000c0018006001880300000000a0100",
        ),
        (
            "0010200054315a3c0000007b",
            "2222102c1ce4617802e08601c11388050326260074904141e0",
        ),
    ];

    fn unhex<const N: usize>(s: &str) -> [u8; N] {
        let mut out = [0u8; N];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
        }
        out
    }

    // Tests [@ANCHOR: ham_digital_modes:bptc_196_96_encode]
    #[test]
    fn bptc_encoding_matches_the_open_mmdvm_encoder() {
        for (data, raw) in BPTC_VECTORS {
            assert_eq!(bptc_196_96_encode(&unhex(data)), unhex::<25>(raw), "{data}");
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:bptc_196_96_decode]
    #[test]
    fn bptc_decoding_corrects_any_single_bit_error_and_scattered_errors() {
        for (data, raw) in BPTC_VECTORS {
            let (data, raw) = (unhex::<12>(data), unhex::<25>(raw));
            assert_eq!(bptc_196_96_decode(&raw), Ok(data));
            for bit in 0..196 {
                let mut bad = raw;
                bad[bit / 8] ^= 0x80 >> (bit % 8);
                assert_eq!(bptc_196_96_decode(&bad), Ok(data), "bit {bit}");
            }
            // One error in each of three different rows and columns.
            let mut bad = raw;
            for bit in [5usize, 40 + 16, 100 + 33] {
                bad[bit / 8] ^= 0x80 >> (bit % 8);
            }
            assert_eq!(bptc_196_96_decode(&bad), Ok(data));
        }
    }

    #[test]
    fn bptc_decoding_refuses_a_block_it_cannot_repair() {
        let mut bad = unhex::<25>(BPTC_VECTORS[1].1);
        for b in &mut bad[..12] {
            *b ^= 0x5a;
        }
        assert_eq!(bptc_196_96_decode(&bad), Err(DmrFecUncorrectable));
    }

    #[test]
    fn bptc_decodes_the_link_control_of_a_published_terminator_burst() {
        // The same MMDVM firmware burst as above: its two 98-bit halves (bits 0..98 and 166..264) are one BPTC block, and
        // the link control is all zero with the RS parity bytes masked by 0x99 (terminator with LC).
        let b: [u8; 33] = [
            0x00, 0xCC, 0x01, 0x80, 0x01, 0x94, 0x01, 0x48, 0x08, 0xB0, 0x08, 0x80, 0x04, 0xAD,
            0xFF, 0x57, 0xD7, 0x5D, 0xF5, 0xD9, 0x65, 0x90, 0x01, 0x78, 0x00, 0xD0, 0x08, 0x40,
            0x14, 0x00, 0x0D, 0x80, 0x15,
        ];
        let bit = |i: usize| b[i / 8] >> (7 - i % 8) & 1;
        let mut raw = [0u8; 25];
        for (n, i) in (0..98).chain(166..264).enumerate() {
            raw[n / 8] |= bit(i) << (7 - n % 8);
        }
        assert_eq!(
            bptc_196_96_decode(&raw),
            Ok([0, 0, 0, 0, 0, 0, 0, 0, 0, 0x99, 0x99, 0x99])
        );
    }

    // Tests [@ANCHOR: ham_digital_modes:bptc_data_position]
    #[test]
    fn the_96_data_bits_sit_in_the_first_nine_rows_clear_of_the_reserved_bits() {
        let pos: Vec<usize> = (0..96).map(bptc_data_position).collect();
        assert_eq!(pos[0], 4, "row 0 starts after R(3) and R(0..2)");
        assert_eq!(pos[8], 16, "row 1 starts at its first data bit");
        assert_eq!(pos[95], 131);
        assert!(pos.windows(2).all(|w| w[0] < w[1]));
        assert!(
            pos.iter().all(|p| (p - 1) % 15 < 11),
            "never a row parity bit"
        );
    }
}
