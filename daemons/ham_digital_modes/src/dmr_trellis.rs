// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rate 3/4 trellis code of DMR data bursts (ETSI TS 102 361-1, annex B): 48 tribits and a closing zero drive an
//! 8 state machine whose 49 output points are pairs of 4FSK dibits, interleaved over the 196 information bits. Our
//! own code from the standard's tables, checked against MMDVMHost by a test-only oracle.

use crate::dmr_fec::DmrFecUncorrectable;

/// The two dibits (first in the high bits) of each of the 16 constellation points.
const POINTS: [u8; 16] = [
    0x2, 0xa, 0x7, 0xf, 0xe, 0x6, 0xb, 0x3, 0xd, 0x5, 0x8, 0x0, 0x1, 0x9, 0x4, 0xc,
];

/// The point sent for (state, tribit); the next state is the tribit.
const TRANSITIONS: [[u8; 8]; 8] = [
    [0, 8, 4, 12, 2, 10, 6, 14],
    [4, 12, 2, 10, 6, 14, 0, 8],
    [1, 9, 5, 13, 3, 11, 7, 15],
    [5, 13, 3, 11, 7, 15, 1, 9],
    [3, 11, 7, 15, 1, 9, 5, 13],
    [7, 15, 1, 9, 5, 13, 3, 11],
    [2, 10, 6, 14, 0, 8, 4, 12],
    [6, 14, 0, 8, 4, 12, 2, 10],
];

/// Where each dibit on the air comes from: dibit `i` sent is dibit `deinterleaved()[i]` of the point sequence.
/// The points' dibits are taken two at a time, every fourth pair.
// [@ANCHOR: ham_digital_modes:dmr_trellis_interleave_order]
fn order() -> [usize; 98] {
    let mut out = [0; 98];
    let pairs = (0..4).flat_map(|first| (first * 2..98).step_by(8));
    for (to, from) in out.iter_mut().zip(pairs.flat_map(|p| [p, p + 1])) {
        *to = from;
    }
    out
}

/// The 196 information bits (one per element, in air order) for 18 bytes of data.
// [@ANCHOR: ham_digital_modes:dmr_trellis34_encode]
pub fn dmr_trellis34_encode(data: &[u8; 18]) -> [u8; 196] {
    let mut dibits = [0u8; 98];
    let mut state = 0;
    for k in 0..49 {
        // The 49th tribit is zero and closes the trellis.
        let tribit = (0..3).fold(0usize, |t, b| {
            let i = 3 * k + b;
            t << 1 | usize::from(k < 48 && data[i / 8] >> (7 - i % 8) & 1 == 1)
        });
        let point = POINTS[usize::from(TRANSITIONS[state][tribit])];
        dibits[2 * k] = point >> 2;
        dibits[2 * k + 1] = point & 3;
        state = tribit;
    }
    let mut air = [0u8; 196];
    for (i, from) in order().into_iter().enumerate() {
        air[2 * i] = dibits[from] >> 1;
        air[2 * i + 1] = dibits[from] & 1;
    }
    air
}

/// How far apart two dibit pairs are, as 4FSK levels: the squared number of level steps, so that the likely error
/// (one level up or down) costs least.
// [@ANCHOR: ham_digital_modes:dmr_trellis_distance]
fn distance(a: u8, b: u8) -> u32 {
    // Dibits 11, 10, 00, 01 are the levels -3, -1, +1, +3.
    let step = |d: u8| [2u32, 3, 1, 0][usize::from(d & 3)];
    let one = |a: u8, b: u8| step(a).abs_diff(step(b)).pow(2);
    one(a >> 2, b >> 2) + one(a, b)
}

/// The 18 bytes of the path nearest to the received symbols (Viterbi), and how many bits that path differs in.
/// Refused when the path is further than `MAX_DISTANCE`.
// [@ANCHOR: ham_digital_modes:dmr_trellis34_decode]
pub fn dmr_trellis34_decode(air: &[u8; 196]) -> Result<([u8; 18], u32), DmrFecUncorrectable> {
    /// Further than this and the "nearest" path is a guess; data blocks have their own CRC besides.
    const MAX_DISTANCE: u32 = 12;
    let mut dibits = [0u8; 98];
    for (i, from) in order().into_iter().enumerate() {
        dibits[from] = (air[2 * i] & 1) << 1 | (air[2 * i + 1] & 1);
    }
    let mut cost = [u32::MAX / 2; 8];
    cost[0] = 0;
    let mut back = [[0u8; 8]; 49];
    for (k, back) in back.iter_mut().enumerate() {
        let got = dibits[2 * k] << 2 | dibits[2 * k + 1];
        let mut next = [u32::MAX; 8];
        for (state, &so_far) in cost.iter().enumerate() {
            for tribit in 0..8 {
                let point = POINTS[usize::from(TRANSITIONS[state][tribit])];
                let total = so_far + distance(point, got);
                if total < next[tribit] {
                    next[tribit] = total;
                    back[tribit] = state as u8;
                }
            }
        }
        cost = next;
    }
    if cost[0] > MAX_DISTANCE {
        return Err(DmrFecUncorrectable);
    }
    let mut data = [0u8; 18];
    let mut state = 0usize;
    for k in (0..49).rev() {
        if k < 48 {
            for b in 0..3 {
                let i = 3 * k + b;
                data[i / 8] |= ((state >> (2 - b)) as u8 & 1) << (7 - i % 8);
            }
        }
        state = usize::from(back[k][state]);
    }
    let errors = dmr_trellis34_encode(&data)
        .iter()
        .zip(air)
        .filter(|&(&a, &b)| a != b & 1)
        .count() as u32;
    Ok((data, errors))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(seed: u32) -> [u8; 18] {
        let mut x = seed;
        std::array::from_fn(|_| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            (x >> 24) as u8
        })
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_trellis34_encode]
    // Tests [@ANCHOR: ham_digital_modes:dmr_trellis34_decode]
    // Tests [@ANCHOR: ham_digital_modes:dmr_trellis_interleave_order]
    // Tests [@ANCHOR: ham_digital_modes:dmr_trellis_distance]
    #[test]
    fn blocks_come_back_through_scattered_bit_errors_and_noise_is_refused() {
        let mut seen = order().to_vec();
        seen.sort_unstable();
        assert_eq!(seen, (0..98).collect::<Vec<_>>());
        for seed in 0..50 {
            let sent = data(seed);
            let mut air = dmr_trellis34_encode(&sent);
            assert_eq!(dmr_trellis34_decode(&air), Ok((sent, 0)));
            // One symbol one level off (its second bit, when its first is 0): always repaired.
            let symbol = (0..98)
                .find(|&i| i > seed as usize && air[2 * i] == 0)
                .unwrap();
            air[2 * symbol + 1] ^= 1;
            assert_eq!(dmr_trellis34_decode(&air), Ok((sent, 1)), "seed {seed}");
        }
        let noise: [u8; 196] = std::array::from_fn(|i| data(i as u32)[0] >> 3 & 1);
        assert_eq!(dmr_trellis34_decode(&noise), Err(DmrFecUncorrectable));
    }
}
