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

/// The generator as 91 rows of 174 bits (row `i` is the codeword of info bit `i` alone), 64 bits per word.
// [@ANCHOR: ftx_code_rows]
fn code_rows() -> &'static Vec<[u64; 3]> {
    static ROWS: std::sync::OnceLock<Vec<[u64; 3]>> = std::sync::OnceLock::new();
    ROWS.get_or_init(|| {
        let g = generator();
        (0..K)
            .map(|i| {
                let mut r = [0u64; 3];
                let mut set = |b: usize| r[b / 64] |= 1u64 << (b % 64);
                set(i);
                for (j, row) in g.iter().enumerate() {
                    if row[i] == 1 {
                        set(K + j);
                    }
                }
                r
            })
            .collect()
    })
}

/// Ordered-statistics decode of 174 log-likelihood ratios (positive = bit 1), the fallback when
/// belief propagation fails: rank the bits by |LLR|, solve for the codeword that agrees with the
/// hard decisions on the 91 most reliable independent bits, then also try every codeword that
/// differs from that in up to `order` (1 or 2) of those bits. Of the candidates with a correct CRC
/// the one with the smallest discrepancy wins. Returns its 77 message bits and the discrepancy
/// (sum of |LLR| over bits where it disagrees with the hard decisions) as a fraction of the sum of
/// all |LLR|, small for a real signal and around one half for a chance CRC match.
// [@ANCHOR: ftx_osd_decode]
pub fn osd_decode(llr: &[f32; N], order: usize) -> Option<([u8; 77], f32)> {
    let mut perm: Vec<usize> = (0..N).collect();
    perm.sort_by(|&a, &b| llr[b].abs().total_cmp(&llr[a].abs()));
    let mut rows: Vec<[u64; 3]> = code_rows()
        .iter()
        .map(|r| {
            let mut o = [0u64; 3];
            for (p, &orig) in perm.iter().enumerate() {
                if r[orig / 64] >> (orig % 64) & 1 == 1 {
                    o[p / 64] |= 1u64 << (p % 64);
                }
            }
            o
        })
        .collect();
    // Row-reduce so the first 91 independent bits (most reliable first) each belong to one row.
    let mut pivots = Vec::with_capacity(K);
    for p in 0..N {
        let r = pivots.len();
        if r == K {
            break;
        }
        let bit = |row: &[u64; 3]| row[p / 64] >> (p % 64) & 1 == 1;
        let Some(i) = (r..K).find(|&i| bit(&rows[i])) else {
            continue;
        };
        rows.swap(r, i);
        let pr = rows[r];
        for (j, row) in rows.iter_mut().enumerate() {
            if j != r && bit(row) {
                for w in 0..3 {
                    row[w] ^= pr[w];
                }
            }
        }
        pivots.push(p);
    }
    if pivots.len() < K {
        return None;
    }
    let mag: Vec<f32> = perm.iter().map(|&o| llr[o].abs()).collect();
    let total: f32 = mag.iter().sum();
    if total <= 0.0 {
        return None;
    }
    let mut hard = [0u64; 3];
    for (p, &o) in perm.iter().enumerate() {
        if llr[o] > 0.0 {
            hard[p / 64] |= 1u64 << (p % 64);
        }
    }
    let mut c0 = [0u64; 3];
    for (r, &p) in pivots.iter().enumerate() {
        if hard[p / 64] >> (p % 64) & 1 == 1 {
            for w in 0..3 {
                c0[w] ^= rows[r][w];
            }
        }
    }
    let disc = |c: &[u64; 3]| -> f32 {
        let mut s = 0.0f32;
        for w in 0..3 {
            let mut d = c[w] ^ hard[w];
            while d != 0 {
                s += mag[w * 64 + d.trailing_zeros() as usize];
                d &= d - 1;
            }
        }
        s
    };
    let mut best: Option<(f32, [u64; 3])> = None;
    let mut try_cand = |c: [u64; 3]| {
        let d = disc(&c);
        if best.as_ref().is_some_and(|b| b.0 <= d) {
            return;
        }
        let mut info = [0u8; K];
        for (p, &o) in perm.iter().enumerate() {
            if o < K {
                info[o] = (c[p / 64] >> (p % 64) & 1) as u8;
            }
        }
        if crc_ok(&info) {
            best = Some((d, c));
        }
    };
    try_cand(c0);
    for i in 0..K {
        let mut c1 = c0;
        for w in 0..3 {
            c1[w] ^= rows[i][w];
        }
        try_cand(c1);
        if order >= 2 {
            for rj in &rows[i + 1..K] {
                let mut c2 = c1;
                for w in 0..3 {
                    c2[w] ^= rj[w];
                }
                try_cand(c2);
            }
        }
    }
    let (d, c) = best?;
    let mut msg = [0u8; 77];
    for (p, &o) in perm.iter().enumerate() {
        if o < 77 {
            msg[o] = (c[p / 64] >> (p % 64) & 1) as u8;
        }
    }
    Some((msg, d / total))
}
