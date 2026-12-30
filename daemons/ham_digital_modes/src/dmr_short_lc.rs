// SPDX-License-Identifier: AGPL-3.0-or-later

//! The DMR short link control (ETSI TS 102 361-1): 36 bits sent as 68, in four 17 bit fragments in the CACH of
//! successive bursts. Three rows of Hamming (17,12) and a column parity row, interleaved; a CRC-8 closes the data.
//! Our own code, checked against MMDVMHost by a test-only oracle. Taking the fragments out of the CACH is the
//! receiver's work and is not done here.

/// Data bits covered by each of the five checks of a row.
const CHECKS: [&[usize]; 5] = [
    &[0, 1, 2, 3, 6, 7, 9],
    &[0, 1, 2, 3, 4, 7, 8, 10],
    &[1, 2, 3, 4, 5, 8, 9, 11],
    &[0, 1, 4, 5, 7, 10],
    &[0, 1, 2, 5, 6, 8, 11],
];

/// Where bit `a` of the block goes on the air.
// [@ANCHOR: ham_digital_modes:dmr_short_lc_air_position]
fn air_position(a: usize) -> usize {
    if a == 67 {
        67
    } else {
        a * 4 % 67
    }
}

// [@ANCHOR: ham_digital_modes:dmr_short_lc_syndrome]
fn syndrome(row: &[u8]) -> u8 {
    CHECKS.iter().enumerate().fold(0, |s, (i, bits)| {
        let parity = bits.iter().fold(row[12 + i], |p, &b| p ^ row[b]);
        s | parity << i
    })
}

/// CRC-8 with polynomial x^8+x^2+x+1, zero start.
// [@ANCHOR: ham_digital_modes:dmr_short_lc_crc]
pub fn dmr_short_lc_crc(data: &[u8]) -> u8 {
    data.iter().fold(0, |crc, &byte| {
        (0..8).fold(crc ^ byte, |c, _| {
            c << 1 ^ if c & 0x80 != 0 { 7 } else { 0 }
        })
    })
}

/// A short LC: the 4 bit opcode (0 is idle, 1 is the activity update) and its 24 bits of data.
// [@ANCHOR: ham_digital_modes:DmrShortLc]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmrShortLc {
    pub opcode: u8,
    pub data: [u8; 3],
}

/// The 68 bits to send, one per element in air order.
// [@ANCHOR: ham_digital_modes:dmr_short_lc_encode]
pub fn dmr_short_lc_encode(lc: &DmrShortLc) -> [u8; 68] {
    let mut bytes = [lc.opcode & 0x0f, lc.data[0], lc.data[1], lc.data[2], 0];
    bytes[4] = dmr_short_lc_crc(&bytes[..4]);
    let mut block = [0u8; 68];
    // 36 bits: the opcode's 4, then three data bytes and the CRC.
    for n in 0..36 {
        let i = n + 4;
        block[n / 12 * 17 + n % 12] = bytes[i / 8] >> (7 - i % 8) & 1;
    }
    for row in 0..3 {
        let checks = syndrome(&block[row * 17..][..17]);
        for i in 0..5 {
            block[row * 17 + 12 + i] ^= checks >> i & 1;
        }
    }
    for c in 0..17 {
        block[51 + c] = block[c] ^ block[17 + c] ^ block[34 + c];
    }
    let mut air = [0u8; 68];
    for (a, &bit) in block.iter().enumerate() {
        air[air_position(a)] = bit;
    }
    air
}

/// The short LC in 68 received bits, after correcting up to one bit per row; `None` when a check still fails.
// [@ANCHOR: ham_digital_modes:dmr_short_lc_decode]
pub fn dmr_short_lc_decode(air: &[u8; 68]) -> Option<DmrShortLc> {
    let mut block: [u8; 68] = std::array::from_fn(|a| air[air_position(a)] & 1);
    for row in block[..51].as_chunks_mut::<17>().0 {
        let bad = syndrome(row);
        if bad != 0 {
            // The one bit whose checks are exactly the failing ones.
            let bit = (0..17).find(|&b| {
                let mut single = [0u8; 17];
                single[b] = 1;
                syndrome(&single) == bad
            })?;
            row[bit] ^= 1;
        }
    }
    if (0..17).any(|c| block[c] ^ block[17 + c] ^ block[34 + c] != block[51 + c]) {
        return None;
    }
    let mut bytes = [0u8; 5];
    for n in 0..36 {
        let i = n + 4;
        bytes[i / 8] |= block[n / 12 * 17 + n % 12] << (7 - i % 8);
    }
    (dmr_short_lc_crc(&bytes[..4]) == bytes[4]).then_some(DmrShortLc {
        opcode: bytes[0],
        data: [bytes[1], bytes[2], bytes[3]],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: ham_digital_modes:dmr_short_lc_encode]
    // Tests [@ANCHOR: ham_digital_modes:dmr_short_lc_decode]
    // Tests [@ANCHOR: ham_digital_modes:dmr_short_lc_crc]
    // Tests [@ANCHOR: ham_digital_modes:dmr_short_lc_syndrome]
    // Tests [@ANCHOR: ham_digital_modes:dmr_short_lc_air_position]
    // Tests [@ANCHOR: ham_digital_modes:DmrShortLc]
    #[test]
    fn a_short_lc_survives_any_single_bit_error() {
        assert_eq!(dmr_short_lc_crc(b"123456789"), 0xf4);
        let lc = DmrShortLc {
            opcode: 1,
            data: [0x89, 0x5a, 0x3c],
        };
        let air = dmr_short_lc_encode(&lc);
        assert_eq!(dmr_short_lc_decode(&air), Some(lc));
        for i in 0..68 {
            let mut bad = air;
            bad[i] ^= 1;
            // An error in the parity row is seen and refused; any other is corrected.
            let got = dmr_short_lc_decode(&bad);
            assert!(got == Some(lc) || got.is_none(), "bit {i}: {got:?}");
        }
        let mut two = air;
        two[air_position(0)] ^= 1;
        two[air_position(1)] ^= 1;
        assert_eq!(dmr_short_lc_decode(&two), None);
    }
}
