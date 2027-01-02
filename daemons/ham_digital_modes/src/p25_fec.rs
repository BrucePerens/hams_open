// SPDX-License-Identifier: AGPL-3.0-or-later

//! The error control codes of Project 25 Phase 1 (the TIA-102.BAAA common air interface): the BCH code of the
//! network identifier, Reed-Solomon over GF(64) for link control, encryption sync and the header, shortened
//! Hamming (10, 6, 3) and Golay (18, 6, 8) inner codes and the (16, 8, 5) cyclic code of low speed data. All are
//! computed from their generators; bit layouts are checked against MMDVMHost by a test-only oracle.

use std::sync::OnceLock;

use crate::golay::{golay24_decode, golay24_encode};

/// GF(64) with the primitive polynomial x^6 + x + 1: (powers of alpha, logarithms).
// [@ANCHOR: ham_digital_modes:p25_gf64]
fn gf() -> &'static ([u8; 126], [u8; 64]) {
    static TABLE: OnceLock<([u8; 126], [u8; 64])> = OnceLock::new();
    TABLE.get_or_init(|| {
        let (mut exp, mut log) = ([0u8; 126], [0u8; 64]);
        let mut x = 1u8;
        for i in 0..63 {
            exp[i] = x;
            exp[i + 63] = x;
            log[x as usize] = i as u8;
            x <<= 1;
            if x & 0x40 != 0 {
                x ^= 0x43;
            }
        }
        (exp, log)
    })
}

// [@ANCHOR: ham_digital_modes:p25_gf64_mul]
fn mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        return 0;
    }
    let (exp, log) = gf();
    exp[log[a as usize] as usize + log[b as usize] as usize]
}

// [@ANCHOR: ham_digital_modes:p25_gf64_inv]
fn inv(a: u8) -> u8 {
    let (exp, log) = gf();
    exp[63 - log[a as usize] as usize]
}

/// The generator of the NID's (63, 16, 23) BCH code: the product of the distinct minimal polynomials of
/// alpha^1 to alpha^22, degree 47.
// [@ANCHOR: ham_digital_modes:p25_bch_generator]
fn bch_generator() -> u64 {
    let (exp, _) = gf();
    let mut covered = [false; 63];
    let mut roots = Vec::new();
    for i in 1..=22 {
        let mut j = i;
        while !covered[j] {
            covered[j] = true;
            roots.push(exp[j]);
            j = (j * 2) % 63;
        }
    }
    // Multiply out (x + root) over GF(64); every coefficient comes out 0 or 1.
    let mut poly = vec![1u8];
    for r in roots {
        let mut next = vec![0u8; poly.len() + 1];
        for (d, &c) in poly.iter().enumerate() {
            next[d + 1] ^= c;
            next[d] ^= mul(c, r);
        }
        poly = next;
    }
    poly.iter()
        .enumerate()
        .fold(0, |g, (d, &c)| g | (u64::from(c & 1) << d))
}

/// Every NID codeword for the 16 bit values: 16 data bits, 47 BCH parity bits and one more bit that TIA-102 sets
/// for the two voice units (DUID 5 and 10) and clears for the others.
// [@ANCHOR: ham_digital_modes:p25_nid_table]
fn nid_table() -> &'static [u64] {
    static TABLE: OnceLock<Vec<u64>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let g = bch_generator();
        (0..=u16::MAX)
            .map(|data| {
                let message = u64::from(data) << 47;
                let mut rem = message;
                for bit in (47..63).rev() {
                    if rem & (1 << bit) != 0 {
                        rem ^= g << (bit - 47);
                    }
                }
                let voice = matches!(data & 0xf, 0x5 | 0xa);
                ((message | rem) << 1) | u64::from(voice)
            })
            .collect()
    })
}

/// The 64 bits of the network identifier for a 12 bit network access code and a 4 bit data unit identifier.
// [@ANCHOR: ham_digital_modes:p25_nid_encode]
pub fn p25_nid_encode(nac: u16, duid: u8) -> u64 {
    nid_table()[usize::from(((nac & 0xfff) << 4) | u16::from(duid & 0xf))]
}

/// (NAC, DUID, corrected bits) of the codeword nearest to `word`, or none beyond the 11 errors the code corrects.
// [@ANCHOR: ham_digital_modes:p25_nid_decode]
pub fn p25_nid_decode(word: u64) -> Option<(u16, u8, u32)> {
    // The last bit is not part of the BCH codeword.
    let (data, errors) = nid_table()
        .iter()
        .enumerate()
        .map(|(d, &c)| (d, ((c ^ word) >> 1).count_ones()))
        .min_by_key(|&(_, e)| e)?;
    (errors <= 11).then_some(((data >> 4) as u16, (data & 0xf) as u8, errors))
}

/// Append `parity` Reed-Solomon symbols (roots alpha^1 to alpha^parity) to the 6 bit symbols in `data`.
// [@ANCHOR: ham_digital_modes:p25_rs_encode]
pub fn p25_rs_encode(data: &[u8], parity: usize) -> Vec<u8> {
    let (exp, _) = gf();
    let mut generator = vec![1u8];
    for &root in &exp[1..=parity] {
        let mut next = vec![0u8; generator.len() + 1];
        for (d, &c) in generator.iter().enumerate() {
            next[d] ^= c;
            next[d + 1] ^= mul(c, root);
        }
        generator = next;
    }
    let mut rem = vec![0u8; parity];
    for &s in data {
        let feedback = (s & 0x3f) ^ rem[0];
        rem.rotate_left(1);
        rem[parity - 1] = 0;
        for (r, &g) in rem.iter_mut().zip(&generator[1..]) {
            *r ^= mul(feedback, g);
        }
    }
    data.iter().map(|s| s & 0x3f).chain(rem).collect()
}

/// Correct a shortened codeword in place (at most `parity / 2` symbol errors); the number corrected, or none
/// (the word is then left as it was).
// [@ANCHOR: ham_digital_modes:p25_rs_decode]
pub fn p25_rs_decode(word: &mut [u8], parity: usize) -> Option<usize> {
    let (exp, _) = gf();
    let n = word.len();
    let syndrome = |word: &[u8], i: usize| word.iter().fold(0, |acc, &s| mul(acc, exp[i]) ^ s);
    let s: Vec<u8> = (1..=parity).map(|i| syndrome(word, i)).collect();
    if s.iter().all(|&v| v == 0) {
        return Some(0);
    }
    // Berlekamp-Massey: the error locator, lowest degree first.
    let (mut locator, mut previous) = (vec![1u8], vec![1u8]);
    let (mut errors, mut shift, mut last) = (0usize, 1usize, 1u8);
    for k in 0..parity {
        let delta =
            (1..=errors.min(locator.len() - 1)).fold(s[k], |d, i| d ^ mul(locator[i], s[k - i]));
        if delta == 0 {
            shift += 1;
            continue;
        }
        let scale = mul(delta, inv(last));
        let old = locator.clone();
        locator.resize(locator.len().max(previous.len() + shift), 0);
        for (i, &p) in previous.iter().enumerate() {
            locator[i + shift] ^= mul(scale, p);
        }
        if 2 * errors <= k {
            errors = k + 1 - errors;
            previous = old;
            last = delta;
            shift = 1;
        } else {
            shift += 1;
        }
    }
    if errors > parity / 2 {
        return None;
    }
    // Value of a polynomial (lowest degree first) at x.
    let eval = |p: &[u8], x: u8| p.iter().rev().fold(0, |acc, &c| mul(acc, x) ^ c);
    let omega: Vec<u8> = (0..parity)
        .map(|k| (0..=k.min(locator.len() - 1)).fold(0, |a, i| a ^ mul(locator[i], s[k - i])))
        .collect();
    let derivative: Vec<u8> = locator
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, &c)| if i % 2 == 1 { c } else { 0 })
        .collect();
    let mut fixed = word.to_vec();
    let mut found = 0;
    for position in 0..n {
        // The symbol at `position` is the coefficient of x^(n-1-position).
        let root = exp[(63 - (n - 1 - position)) % 63];
        if eval(&locator, root) != 0 {
            continue;
        }
        let slope = eval(&derivative, root);
        if slope == 0 {
            return None;
        }
        fixed[position] ^= mul(eval(&omega, root), inv(slope));
        found += 1;
    }
    if found != errors || (1..=parity).any(|i| syndrome(&fixed, i) != 0) {
        return None;
    }
    word.copy_from_slice(&fixed);
    Some(found)
}

/// The four check bits of the Hamming (10, 6, 3) code, as the low bits, for 6 data bits.
// [@ANCHOR: ham_digital_modes:p25_hamming_checks]
fn hamming_checks(data: u8) -> u16 {
    // Each row: the data bits (first transmitted is 0x20) that the check bit is the parity of.
    [0b111001u8, 0b110101, 0b101110, 0b011110]
        .iter()
        .fold(0, |c, &row| (c << 1) | (data & row).count_ones() as u16 & 1)
}

/// 10 bit Hamming codeword of 6 data bits.
// [@ANCHOR: ham_digital_modes:p25_hamming_encode]
pub fn p25_hamming_encode(data: u8) -> u16 {
    (u16::from(data & 0x3f) << 4) | hamming_checks(data & 0x3f)
}

/// The 6 data bits of a 10 bit word with at most one bit wrong (more may decode to a wrong value, which the
/// outer Reed-Solomon code is there to catch).
// [@ANCHOR: ham_digital_modes:p25_hamming_decode]
pub fn p25_hamming_decode(word: u16) -> u8 {
    let good = |w: u16| p25_hamming_encode((w >> 4) as u8) == w;
    let fixed = if good(word) {
        word
    } else {
        (0..10)
            .map(|b| word ^ (1 << b))
            .find(|&w| good(w))
            .unwrap_or(word)
    };
    ((fixed >> 4) & 0x3f) as u8
}

/// 18 bit shortened Golay codeword of 6 data bits (the header's inner code).
// [@ANCHOR: ham_digital_modes:p25_golay18_encode]
pub fn p25_golay18_encode(data: u8) -> u32 {
    golay24_encode(u16::from(data & 0x3f)) & 0x3ffff
}

/// The 6 data bits of an 18 bit word with up to 3 errors, or none.
// [@ANCHOR: ham_digital_modes:p25_golay18_decode]
pub fn p25_golay18_decode(word: u32) -> Option<u8> {
    let (data, _) = golay24_decode(word & 0x3ffff).ok()?;
    (data < 64).then_some(data as u8)
}

/// Low speed data octet with its parity octet: the (16, 8, 5) code with generator x^8 + x^5 + x^4 + x^3 + 1.
// [@ANCHOR: ham_digital_modes:p25_lsd_encode]
pub fn p25_lsd_encode(data: u8) -> u16 {
    let mut rem = u32::from(data) << 8;
    for bit in (8..16).rev() {
        if rem & (1 << bit) != 0 {
            rem ^= 0x139 << (bit - 8);
        }
    }
    (u16::from(data) << 8) | rem as u16
}

/// The data octet of a received 16 bit word with at most 2 bits wrong, or none.
// [@ANCHOR: ham_digital_modes:p25_lsd_decode]
pub fn p25_lsd_decode(word: u16) -> Option<u8> {
    (0..=255u8).find(|&d| (p25_lsd_encode(d) ^ word).count_ones() <= 2)
}

/// The 4 bits (two dibits) sent for each of the 16 points of the rate 1/2 trellis code.
// [@ANCHOR: ham_digital_modes:p25_trellis_points]
const TRELLIS_POINTS: [u8; 16] = [2, 10, 7, 15, 14, 6, 11, 3, 13, 5, 8, 0, 1, 9, 4, 12];

/// The point sent when the 4 state machine, in the state left by the previous dibit, takes the next dibit.
// [@ANCHOR: ham_digital_modes:p25_trellis_next]
const TRELLIS_NEXT: [[u8; 4]; 4] = [[0, 15, 12, 3], [4, 11, 8, 7], [13, 2, 1, 14], [9, 6, 5, 10]];

/// Where the interleaver puts coded dibit `i`: pairs of dibits, every fourth pair, in four passes.
// [@ANCHOR: ham_digital_modes:p25_trellis_positions]
fn trellis_positions() -> impl Iterator<Item = usize> {
    (0..4).flat_map(|pass| {
        (2 * pass..98)
            .step_by(8)
            .flat_map(|first| [first, first + 1])
    })
}

/// Rate 1/2 trellis code of trunking blocks (and packet headers): 12 bytes to 196 air bits, one bit per element.
// [@ANCHOR: ham_digital_modes:p25_trellis_encode]
pub fn p25_trellis_encode(data: &[u8; 12]) -> [u8; 196] {
    // 48 data dibits and a closing zero.
    let mut sent = [0u8; 98];
    let mut state = 0;
    for i in 0..49 {
        let dibit = data.get(i / 4).map_or(0, |&b| (b >> (6 - 2 * (i % 4))) & 3);
        let point = TRELLIS_POINTS[usize::from(TRELLIS_NEXT[state][usize::from(dibit)])];
        sent[2 * i] = point >> 2;
        sent[2 * i + 1] = point & 3;
        state = usize::from(dibit);
    }
    let mut air = [0u8; 196];
    for (i, at) in trellis_positions().enumerate() {
        air[2 * i] = sent[at] >> 1;
        air[2 * i + 1] = sent[at] & 1;
    }
    air
}

/// The most likely 12 bytes behind 196 received bits, and how many of those bits disagree with them. Any input gives
/// an answer: the caller's CRC says whether it is right.
// [@ANCHOR: ham_digital_modes:p25_trellis_decode]
pub fn p25_trellis_decode(air: &[u8; 196]) -> ([u8; 12], u32) {
    let mut sent = [0u8; 98];
    for (i, at) in trellis_positions().enumerate() {
        sent[at] = (air[2 * i] << 1) | air[2 * i + 1];
    }
    // Viterbi over the 4 states (a state is the last dibit taken). The machine starts in state 0.
    let mut cost = [0, u32::MAX / 2, u32::MAX / 2, u32::MAX / 2];
    let mut from = [[0u8; 4]; 49];
    for (step, from) in from.iter_mut().enumerate() {
        let received = (sent[2 * step] << 2) | sent[2 * step + 1];
        cost = std::array::from_fn(|next| {
            let (best, state) = (0..4)
                .map(|state| {
                    let point = TRELLIS_POINTS[usize::from(TRELLIS_NEXT[state][next])];
                    (cost[state] + (point ^ received).count_ones(), state)
                })
                .min()
                .unwrap_or((u32::MAX, 0));
            from[next] = state as u8;
            best
        });
    }
    // The last dibit is the closing zero.
    let mut data = [0u8; 12];
    let mut state = 0;
    for step in (0..49).rev() {
        if step < 48 {
            data[step / 4] |= (state as u8) << (6 - 2 * (step % 4));
        }
        state = usize::from(from[step][state]);
    }
    (data, cost[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: ham_digital_modes:p25_nid_encode]
    // Tests [@ANCHOR: ham_digital_modes:p25_nid_decode]
    // Tests [@ANCHOR: ham_digital_modes:p25_nid_table]
    // Tests [@ANCHOR: ham_digital_modes:p25_bch_generator]
    // Tests [@ANCHOR: ham_digital_modes:p25_gf64]
    #[test]
    fn the_nid_code_has_degree_47_and_corrects_11_errors() {
        assert_eq!(63 - bch_generator().leading_zeros(), 47);
        for (nac, duid) in [(0u16, 0u8), (0x293, 0x5), (0xfff, 0xf)] {
            let word = p25_nid_encode(nac, duid);
            assert_eq!(p25_nid_decode(word), Some((nac, duid, 0)));
            let wrong = (0..11).fold(word, |w, k| w ^ (1 << (5 * k + 2)));
            assert_eq!(p25_nid_decode(wrong), Some((nac, duid, 11)));
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:p25_rs_encode]
    // Tests [@ANCHOR: ham_digital_modes:p25_rs_decode]
    // Tests [@ANCHOR: ham_digital_modes:p25_gf64_mul]
    // Tests [@ANCHOR: ham_digital_modes:p25_gf64_inv]
    #[test]
    fn reed_solomon_corrects_half_its_parity_and_refuses_more() {
        assert!((1..64).all(|a| mul(a, inv(a)) == 1));
        let mut seed = 5u32;
        let mut next = |below: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) % below
        };
        for (data_len, parity) in [(12, 12), (16, 8), (20, 16)] {
            for _ in 0..200 {
                let data: Vec<u8> = (0..data_len).map(|_| next(64) as u8).collect();
                let sent = p25_rs_encode(&data, parity);
                let mut got = sent.clone();
                let mut hit = Vec::new();
                let errors = next(parity as u32 / 2 + 1) as usize;
                while hit.len() < errors {
                    let at = next(sent.len() as u32) as usize;
                    if !hit.contains(&at) {
                        hit.push(at);
                        got[at] ^= 1 + next(63) as u8;
                    }
                }
                assert_eq!(p25_rs_decode(&mut got, parity), Some(errors));
                assert_eq!(got, sent);
            }
            // Far beyond repair: never silently returns something that is not a codeword.
            let mut junk: Vec<u8> = (0..data_len + parity).map(|_| next(64) as u8).collect();
            let before = junk.clone();
            match p25_rs_decode(&mut junk, parity) {
                Some(_) => assert_eq!(p25_rs_encode(&junk[..data_len], parity), junk),
                None => assert_eq!(junk, before),
            }
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:p25_hamming_encode]
    // Tests [@ANCHOR: ham_digital_modes:p25_hamming_decode]
    // Tests [@ANCHOR: ham_digital_modes:p25_hamming_checks]
    // Tests [@ANCHOR: ham_digital_modes:p25_golay18_encode]
    // Tests [@ANCHOR: ham_digital_modes:p25_golay18_decode]
    // Tests [@ANCHOR: ham_digital_modes:p25_lsd_encode]
    // Tests [@ANCHOR: ham_digital_modes:p25_lsd_decode]
    #[test]
    fn the_inner_codes_correct_their_errors() {
        for d in 0..64u8 {
            let h = p25_hamming_encode(d);
            let g = p25_golay18_encode(d);
            assert!((0..10).all(|b| p25_hamming_decode(h ^ (1 << b)) == d));
            assert_eq!(p25_hamming_decode(h), d);
            assert_eq!(p25_golay18_decode(g ^ 0b10_0000_0100_0000_0001), Some(d));
        }
        for d in 0..=255u8 {
            assert_eq!(p25_lsd_decode(p25_lsd_encode(d) ^ 0x4001), Some(d));
        }
    }
}
