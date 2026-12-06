// SPDX-License-Identifier: AGPL-3.0-or-later
//! LDPC(174,91) encoder and belief-propagation decoder of FT8/FT4
//! (docs/references/FTX_CODEC_SPEC.md, "LDPC").

use super::crc::{crc14, crc_ok};
use super::tables::{GENERATOR, MN, NM, NRW};

/// Codeword length, information bits (77 message + 14 CRC) and parity checks.
pub const N: usize = 174;
pub const K: usize = 91;
pub const M: usize = 83;

/// Generator matrix as bit rows (`rows[i][j]` = message bit `j` takes part in parity bit `i`).
// [@ANCHOR: ftx_generator]
fn generator() -> [[u8; K]; M] {
    let mut g = [[0u8; K]; M];
    for (i, row) in GENERATOR.iter().enumerate() {
        for (j, c) in row.chars().enumerate() {
            let v = c.to_digit(16).unwrap();
            let nb = if j == 22 { 3 } else { 4 };
            for jj in 0..nb {
                g[i][j * 4 + jj] = ((v >> (3 - jj)) & 1) as u8;
            }
        }
    }
    g
}

/// Systematic LDPC encode of 77 message bits: message, CRC-14, then 83 parity bits.
// [@ANCHOR: ftx_encode174]
pub fn encode174(msg77: &[u8; 77]) -> [u8; N] {
    let g = generator();
    let mut cw = [0u8; N];
    cw[..77].copy_from_slice(msg77);
    let crc = crc14(msg77);
    for i in 0..14 {
        cw[77 + i] = ((crc >> (13 - i)) & 1) as u8;
    }
    for i in 0..M {
        let s: u32 = (0..K).map(|j| (cw[j] & g[i][j]) as u32).sum();
        cw[K + i] = (s & 1) as u8;
    }
    cw
}

/// Sum-product decode of 174 log-likelihood ratios (positive = bit 1). Returns the 77 message
/// bits of the first codeword that satisfies every parity check and the CRC, within `max_iter`
/// iterations.
// [@ANCHOR: ftx_bp_decode]
pub fn bp_decode(llr: &[f32; N], max_iter: usize) -> Option<[u8; 77]> {
    // Message from check c (0-based) to its slot s, and from bit b to its three checks.
    let mut tov = [[0.0f32; 3]; N];
    let mut toc = [[0.0f32; 7]; M];
    let mut zn = [0.0f32; N];
    for iter in 0..=max_iter {
        for b in 0..N {
            zn[b] = llr[b] + tov[b].iter().sum::<f32>();
        }
        let mut cw = [0u8; N];
        for b in 0..N {
            cw[b] = (zn[b] > 0.0) as u8;
        }
        let bad = (0..M)
            .filter(|&c| {
                (0..NRW[c] as usize)
                    .map(|s| cw[NM[c][s] as usize - 1] as u32)
                    .sum::<u32>()
                    & 1
                    == 1
            })
            .count();
        if bad == 0 {
            let mut bits = [0u8; K];
            bits.copy_from_slice(&cw[..K]);
            if crc_ok(&bits) {
                let mut m = [0u8; 77];
                m.copy_from_slice(&bits[..77]);
                return Some(m);
            }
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
        // Check-to-bit messages (tanh rule).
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
                // The tanh rule is stated for log(P0/P1); our LLRs are log(P1/P0), hence the signs.
                tov[b][k] = -2.0 * p.atanh();
            }
        }
    }
    None
}
