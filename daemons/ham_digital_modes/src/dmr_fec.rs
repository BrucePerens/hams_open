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
    parity: &[&[0, 1, 3], &[0, 1, 2], &[1, 2, 3]],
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

#[cfg(test)]
mod tests {
    use super::*;

    const CODES: [(&str, DmrHamming, u32, u32); 4] = [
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
}
