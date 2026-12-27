// SPDX-License-Identifier: AGPL-3.0-or-later

//! The extended binary Golay code (24, 12, 8): 12 data bits in, 24 bits out, any 3 bit errors corrected and 4 detected.
//!
//! Yaesu System Fusion protects its frame header (the FICH) with this code, and DMR and P25 use it too. The code is
//! the one made from the cyclic (23, 12) Golay code with generator polynomial x^11 + x^10 + x^6 + x^5 + x^4 + x^2 + 1
//! plus an overall parity bit, which is unique up to bit order. The word layout here is systematic: bits 23..12 are
//! the 12 data bits, bits 11..1 the 11 remainder bits, bit 0 the overall parity (even parity over all 24 bits). The
//! layout a given protocol puts on the wire may order the bits differently; that mapping belongs to the protocol's
//! own module, which can test against the protocol's vectors.

use std::sync::OnceLock;

/// The generator polynomial of the cyclic (23, 12) code, x^11 + x^10 + x^6 + x^5 + x^4 + x^2 + 1.
const GENERATOR: u32 = 0xC75;

/// What a word could not be decoded to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:GolayUncorrectable]
pub struct GolayUncorrectable;

/// The remainder of a 23-bit value on division by the generator (an 11-bit syndrome).
// [@ANCHOR: ham_digital_modes:golay_remainder]
fn remainder(mut value: u32) -> u32 {
    for bit in (11..23).rev() {
        if value & (1 << bit) != 0 {
            value ^= GENERATOR << (bit - 11);
        }
    }
    value & 0x7ff
}

/// Error patterns (23 bits, at most 3 set) by syndrome; the code is perfect, so every syndrome has exactly one.
// [@ANCHOR: ham_digital_modes:golay_leaders]
fn leaders() -> &'static [u32; 2048] {
    static TABLE: OnceLock<[u32; 2048]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [u32::MAX; 2048];
        table[0] = 0;
        let mut put = |pattern: u32| table[remainder(pattern) as usize] = pattern;
        for a in 0..23 {
            put(1 << a);
            for b in a + 1..23 {
                put((1 << a) | (1 << b));
                for c in b + 1..23 {
                    put((1 << a) | (1 << b) | (1 << c));
                }
            }
        }
        table
    })
}

/// The 24-bit codeword of 12 data bits (the upper 4 bits of `data` are ignored).
// [@ANCHOR: ham_digital_modes:golay24_encode]
pub fn golay24_encode(data: u16) -> u32 {
    let message = (data as u32 & 0xfff) << 11;
    let word23 = message | remainder(message);
    (word23 << 1) | (word23.count_ones() & 1)
}

/// The 12 data bits and the number of bit errors corrected, or `GolayUncorrectable` when 4 errors are detected.
/// Up to 3 errors are always corrected; more than 4 errors may decode to the wrong data, as with any code.
// [@ANCHOR: ham_digital_modes:golay24_decode]
pub fn golay24_decode(word: u32) -> Result<(u16, u8), GolayUncorrectable> {
    let word = word & 0xff_ffff;
    let received = word >> 1;
    let pattern = leaders()[remainder(received) as usize];
    let corrected = received ^ pattern;
    let parity_wrong = (corrected.count_ones() & 1) != (word & 1);
    let errors = pattern.count_ones() + parity_wrong as u32;
    if errors > 3 {
        return Err(GolayUncorrectable);
    }
    Ok(((corrected >> 11) as u16, errors as u8))
}

/// The 12 data bits and the number of bit errors corrected of a plain 23-bit Golay word (no parity bit). The code is
/// perfect, so every 23-bit word decodes: up to 3 errors are corrected, more decode to some other codeword.
// [@ANCHOR: ham_digital_modes:golay23_decode]
pub fn golay23_decode(word: u32) -> (u16, u8) {
    let received = word & 0x7f_ffff;
    let pattern = leaders()[remainder(received) as usize];
    (
        ((received ^ pattern) >> 11) as u16,
        pattern.count_ones() as u8,
    )
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: ham_digital_modes:GolayUncorrectable]
    use super::*;

    // Tests [@ANCHOR: ham_digital_modes:golay24_encode]
    #[test]
    fn the_4096_codewords_have_the_golay_weight_distribution() {
        let mut weights = [0u32; 25];
        for data in 0..4096u16 {
            weights[golay24_encode(data).count_ones() as usize] += 1;
        }
        let mut expected = [0u32; 25];
        expected[0] = 1;
        expected[8] = 759;
        expected[12] = 2576;
        expected[16] = 759;
        expected[24] = 1;
        assert_eq!(weights, expected);
    }

    #[test]
    fn encoding_is_systematic_and_linear() {
        for data in [0u16, 1, 0x555, 0xabc, 0xfff] {
            assert_eq!(golay24_encode(data) >> 12, data as u32);
        }
        assert_eq!(golay24_encode(0), 0);
        assert_eq!(
            golay24_encode(0x123) ^ golay24_encode(0x456),
            golay24_encode(0x123 ^ 0x456)
        );
        assert_eq!(golay24_encode(0x1abc), golay24_encode(0xabc)); // bits above 12 ignored
    }

    // Tests [@ANCHOR: ham_digital_modes:golay24_decode]
    // Tests [@ANCHOR: ham_digital_modes:golay_remainder]
    // Tests [@ANCHOR: ham_digital_modes:golay_leaders]
    #[test]
    fn every_pattern_of_up_to_three_errors_is_corrected() {
        for data in [0u16, 0xfff, 0x5a5, 0x0f3, 0x800, 0x001] {
            let word = golay24_encode(data);
            assert_eq!(golay24_decode(word), Ok((data, 0)));
            for a in 0..24 {
                assert_eq!(
                    golay24_decode(word ^ (1 << a)),
                    Ok((data, 1)),
                    "{data:#x} {a}"
                );
                for b in a + 1..24 {
                    assert_eq!(
                        golay24_decode(word ^ (1 << a) ^ (1 << b)),
                        Ok((data, 2)),
                        "{data:#x} {a} {b}"
                    );
                    for c in b + 1..24 {
                        assert_eq!(
                            golay24_decode(word ^ (1 << a) ^ (1 << b) ^ (1 << c)),
                            Ok((data, 3)),
                            "{data:#x} {a} {b} {c}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn every_pattern_of_four_errors_is_detected() {
        for data in [0u16, 0xa5c, 0xfff] {
            let word = golay24_encode(data);
            for a in 0..24 {
                for b in a + 1..24 {
                    for c in b + 1..24 {
                        for d in c + 1..24 {
                            let bad = word ^ (1 << a) ^ (1 << b) ^ (1 << c) ^ (1 << d);
                            assert_eq!(
                                golay24_decode(bad),
                                Err(GolayUncorrectable),
                                "{data:#x} {a} {b} {c} {d}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_data_value_survives_one_error_in_each_position() {
        for data in 0..4096u16 {
            let word = golay24_encode(data);
            for bit in 0..24 {
                assert_eq!(golay24_decode(word ^ (1 << bit)).map(|d| d.0), Ok(data));
            }
        }
    }

    #[test]
    fn bits_above_24_are_ignored() {
        assert_eq!(
            golay24_decode(golay24_encode(0x321) | 0xff00_0000),
            Ok((0x321, 0))
        );
    }

    // Tests [@ANCHOR: ham_digital_modes:golay23_decode]
    #[test]
    fn the_23_bit_code_corrects_up_to_three_errors_anywhere() {
        for data in [0u16, 0x5a5, 0xfff] {
            let word = golay24_encode(data) >> 1;
            assert_eq!(golay23_decode(word), (data, 0));
            for a in 0..23 {
                assert_eq!(golay23_decode(word ^ (1 << a)), (data, 1));
                for b in a + 1..23 {
                    assert_eq!(golay23_decode(word ^ (1 << a) ^ (1 << b)), (data, 2));
                    for c in b + 1..23 {
                        let bad = word ^ (1 << a) ^ (1 << b) ^ (1 << c);
                        assert_eq!(golay23_decode(bad), (data, 3));
                    }
                }
            }
        }
    }
}
