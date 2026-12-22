// SPDX-License-Identifier: AGPL-3.0-or-later
//! Sequential (Fano) decoder for the K=32 rate 1/2 code JT9 and JT4 share (docs/references/JT9_SPEC.md sections 2 and 6): it follows the
//! most likely path through the code tree, backing up and lowering a threshold when the path's metric falls. Own implementation from the
//! published algorithm (Fano 1963; Wozencraft and Jacobs); no third-party code is used.

const POLYS: [u32; 2] = [0xF2D0_5351, 0xE461_3C47];
const INFO_BITS: usize = 72;
const TOTAL_BITS: usize = 103;

/// The two code bits the encoder emits when it shifts in `bit` with register `state`.
fn outputs(state: u32, bit: u8) -> [u8; 2] {
    let s = (state << 1) | u32::from(bit);
    [
        ((s & POLYS[0]).count_ones() & 1) as u8,
        ((s & POLYS[1]).count_ones() & 1) as u8,
    ]
}

/// Metric of a code bit `c` given the log odds `llr` (positive: a 1 is more likely), as log2(P(c | received) / P(c)) minus the rate:
/// 0.5 + log2 of the probability the received value gives to `c`.
// [@ANCHOR: ham_digital_modes:fano_llr_bit_metric]
fn bit_metric(llr: f32, c: u8) -> f32 {
    let x = if c == 1 { llr } else { -llr };
    // log2(1 / (1 + e^-x)), written to stay finite for large |x|
    let log2_p = if x >= 0.0 {
        -((-x).exp()).ln_1p()
    } else {
        x - (x.exp()).ln_1p()
    } / std::f32::consts::LN_2;
    0.5 + log2_p
}

/// Decode the 206 code bits (in encoder order, after de-interleaving) given as log odds (positive: a 1 is more likely) to the 12 message
/// symbols of JT65's packing. `delta` is the threshold step in bits of metric, `max_cycles` bounds the search; returns the message and
/// the number of cycles used, or `None` when the search is given up.
// [@ANCHOR: fano_decode]
pub fn fano_decode(llr: &[f32; 206], delta: f32, max_cycles: usize) -> Option<([u8; 12], usize)> {
    let mut state = [0u32; TOTAL_BITS + 1];
    let mut gamma = [0f32; TOTAL_BITS + 1];
    let mut bm = [[0f32; 2]; TOTAL_BITS + 1];
    let mut first = [0u8; TOTAL_BITS + 1];
    let mut tried = [0u8; TOTAL_BITS + 1];
    let mut chosen = [0u8; TOTAL_BITS];

    let setup = |d: usize,
                 st: u32,
                 bm: &mut [[f32; 2]; TOTAL_BITS + 1],
                 first: &mut [u8; TOTAL_BITS + 1]| {
        for b in 0..2u8 {
            let o = outputs(st, b);
            bm[d][b as usize] = bit_metric(llr[2 * d], o[0]) + bit_metric(llr[2 * d + 1], o[1]);
        }
        first[d] = u8::from(bm[d][1] > bm[d][0]);
    };
    let branches = |d: usize| if d < INFO_BITS { 2u8 } else { 1u8 };

    let mut threshold = 0.0f32;
    let mut d = 0usize;
    setup(0, 0, &mut bm, &mut first);
    for cycles in 1..=max_cycles {
        let nb = branches(d);
        // look forward
        if tried[d] < nb {
            let b = if tried[d] == 0 {
                first[d]
            } else {
                1 - first[d]
            };
            // beyond the message only the zero branch exists
            let b = if d >= INFO_BITS { 0 } else { b };
            let next = gamma[d] + bm[d][b as usize];
            if next >= threshold {
                if gamma[d] < threshold + delta {
                    while next >= threshold + delta {
                        threshold += delta;
                    }
                }
                chosen[d] = b;
                tried[d] += 1;
                state[d + 1] = (state[d] << 1) | u32::from(b);
                gamma[d + 1] = next;
                d += 1;
                if d == TOTAL_BITS {
                    let mut m = [0u8; 12];
                    for i in 0..INFO_BITS {
                        m[i / 6] |= chosen[i] << (5 - i % 6);
                    }
                    return Some((m, cycles));
                }
                tried[d] = 0;
                setup(d, state[d], &mut bm, &mut first);
                continue;
            }
            tried[d] = nb;
        }
        // look backward
        loop {
            if d == 0 || gamma[d - 1] < threshold {
                threshold -= delta;
                tried[d] = 0;
                break;
            }
            d -= 1;
            if tried[d] < branches(d) {
                break;
            }
        }
    }
    None
}
