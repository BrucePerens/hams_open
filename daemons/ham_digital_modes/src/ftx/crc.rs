// SPDX-License-Identifier: AGPL-3.0-or-later
//! CRC-14 of the FT8/FT4 message (docs/references/FTX_CODEC_SPEC.md, "CRC").

const POLY: u32 = 0x2757;

/// CRC-14 of the 77 message bits (one bit per element, 0 or 1): polynomial 0x2757, zero initial
/// value, computed over the 77 bits followed by 19 zero bits (5 pad + 14 augment).
// [@ANCHOR: ftx_crc14]
pub fn crc14(bits77: &[u8; 77]) -> u16 {
    let mut rem = 0u32;
    for i in 0..96 {
        let bit = if i < 77 { bits77[i] as u32 } else { 0 };
        let feedback = rem & 0x2000 != 0;
        rem = ((rem << 1) | bit) & 0x3FFF;
        if feedback {
            rem ^= POLY;
        }
    }
    rem as u16
}

/// True if the 91 bits (77 message bits, 14 CRC bits) carry a correct CRC.
// [@ANCHOR: ftx_crc_ok]
pub fn crc_ok(bits91: &[u8; 91]) -> bool {
    let mut m = [0u8; 77];
    m.copy_from_slice(&bits91[..77]);
    let want = crc14(&m);
    let got = bits91[77..].iter().fold(0u16, |a, b| (a << 1) | *b as u16);
    want == got
}
