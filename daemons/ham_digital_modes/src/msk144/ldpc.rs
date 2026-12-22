// SPDX-License-Identifier: AGPL-3.0-or-later
//! CRC-13 and LDPC(128,90) of MSK144: encoder and belief-propagation decoder
//! (docs/references/MSK144_SPEC.md, "Code").

use super::tables::{GENERATOR, MN, NM, NRW};

/// Codeword length, information bits (77 message + 13 CRC) and parity checks.
pub const N: usize = 128;
pub const K: usize = 90;
pub const M: usize = 38;

const POLY: u32 = 0x15D7;

/// CRC-13 of the 77 message bits (one bit per element, 0 or 1): polynomial 0x15D7, zero initial
/// value, computed over the 77 bits followed by 19 zero bits (6 pad + 13 augment).
// [@ANCHOR: msk144_crc13]
pub fn crc13(bits77: &[u8; 77]) -> u16 {
    let mut rem = 0u32;
    for i in 0..96 {
        let bit = bits77.get(i).map_or(0, |&b| b as u32);
        let feedback = rem & 0x1000 != 0;
        rem = ((rem << 1) | bit) & 0x1FFF;
        if feedback {
            rem ^= POLY;
        }
    }
    rem as u16
}

/// True if the 90 bits (77 message bits, 13 CRC bits) carry a correct CRC.
// [@ANCHOR: msk144_crc_ok]
pub fn crc_ok(bits90: &[u8]) -> bool {
    let mut m = [0u8; 77];
    m.copy_from_slice(&bits90[..77]);
    let got = bits90[77..K].iter().fold(0u16, |a, b| (a << 1) | *b as u16);
    crc13(&m) == got
}

/// Generator matrix as bit rows (`rows[i][j]` = bit `j` of message+CRC takes part in parity bit `i`).
// [@ANCHOR: msk144_generator]
fn generator() -> [[u8; K]; M] {
    let mut g = [[0u8; K]; M];
    for (i, row) in GENERATOR.iter().enumerate() {
        for (j, c) in row.chars().enumerate() {
            let v = c.to_digit(16).unwrap();
            let nb = if j == 22 { 2 } else { 4 };
            for jj in 0..nb {
                g[i][j * 4 + jj] = ((v >> (3 - jj)) & 1) as u8;
            }
        }
    }
    g
}

/// Systematic LDPC encode of 77 message bits: message, CRC-13, then 38 parity bits.
// [@ANCHOR: msk144_encode128]
pub fn encode128(msg77: &[u8; 77]) -> [u8; N] {
    let g = generator();
    let mut cw = [0u8; N];
    cw[..77].copy_from_slice(msg77);
    let crc = crc13(msg77);
    for i in 0..13 {
        cw[77 + i] = ((crc >> (12 - i)) & 1) as u8;
    }
    for i in 0..M {
        let s: u32 = (0..K).map(|j| (cw[j] & g[i][j]) as u32).sum();
        cw[K + i] = (s & 1) as u8;
    }
    cw
}

/// Sum-product decode of 128 log-likelihood ratios (positive = bit 1). Returns the 77 message
/// bits of the first codeword that satisfies every parity check and the CRC within `max_iter`
/// iterations, with the number of its bits that disagree with the hard decisions of the input.
// [@ANCHOR: msk144_bp_decode]
pub fn bp_decode(llr: &[f32; N], max_iter: usize) -> Option<([u8; 77], usize)> {
    let mut tov = [[0.0f32; 3]; N];
    let mut toc = [[0.0f32; 11]; M];
    let mut zn = [0.0f32; N];
    for iter in 0..=max_iter {
        for b in 0..N {
            zn[b] = llr[b] + tov[b].iter().sum::<f32>();
        }
        let mut cw = [0u8; N];
        for b in 0..N {
            cw[b] = (zn[b] > 0.0) as u8;
        }
        let bad = (0..M).any(|c| {
            (0..NRW[c] as usize)
                .map(|s| cw[NM[c][s] as usize - 1] as u32)
                .sum::<u32>()
                & 1
                == 1
        });
        if !bad && crc_ok(&cw[..K]) {
            let mut m = [0u8; 77];
            m.copy_from_slice(&cw[..77]);
            let hard = (0..N).filter(|&b| (llr[b] > 0.0) != (cw[b] == 1)).count();
            return Some((m, hard));
        }
        if iter == max_iter {
            break;
        }
        // Bit-to-check messages: the bit's total belief minus what that check told it.
        for c in 0..M {
            for s in 0..NRW[c] as usize {
                let b = NM[c][s] as usize - 1;
                let slot = (0..3).find(|&k| MN[b][k] as usize == c + 1).unwrap();
                toc[c][s] = zn[b] - tov[b][slot];
            }
        }
        // Check-to-bit messages (tanh rule; our LLRs are log(P1/P0), hence the sign).
        for b in 0..N {
            for k in 0..3 {
                let c = MN[b][k] as usize - 1;
                let mut prod = 1.0f32;
                for s in 0..NRW[c] as usize {
                    if NM[c][s] as usize - 1 != b {
                        prod *= (-toc[c][s] / 2.0).tanh();
                    }
                }
                let p = prod.clamp(-0.999_999, 0.999_999);
                tov[b][k] = -2.0 * p.atanh();
            }
        }
    }
    None
}
