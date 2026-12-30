// SPDX-License-Identifier: AGPL-3.0-or-later
//! CRC-24 and the LDPC(240,101) / LDPC(240,74) codes of FST4 and FST4W: encoders and belief-propagation decoders
//! (docs/references/FST4_SPEC.md, "Code word").

use super::tables::{GENERATOR_101, GENERATOR_74, MN_101, MN_74, NM_101, NM_74, NRW_101, NRW_74};
use crate::ftx::ft4::scramble;
use std::sync::OnceLock;

/// Code word length of both codes.
pub const N: usize = 240;
/// Message bits of FST4 (a 77-bit FT8 message) and of FST4W (a 50-bit WSPR-style message).
pub const MSG_101: usize = 77;
pub const MSG_74: usize = 50;
const POLY: u32 = 0x65B;

/// CRC-24 of `bits` (one bit per element, 0 or 1): polynomial 0x100065B, zero initial value, plain division of the bits followed
/// by 24 zero bits.
// [@ANCHOR: fst4_crc24]
pub fn crc24(bits: &[u8]) -> u32 {
    let mut rem = 0u32;
    for i in 0..bits.len() + 24 {
        let bit = bits.get(i).map_or(0, |&b| b as u32 & 1);
        let feedback = rem & 0x80_0000 != 0;
        rem = ((rem << 1) | bit) & 0xFF_FFFF;
        if feedback {
            rem ^= POLY;
        }
    }
    rem
}

/// True if `info` (message bits followed by their 24 CRC bits, MSB first) carries a correct CRC.
// [@ANCHOR: fst4_crc_ok]
pub fn crc_ok(info: &[u8]) -> bool {
    let n = info.len() - 24;
    let got = info[n..].iter().fold(0u32, |a, &b| (a << 1) | b as u32 & 1);
    crc24(&info[..n]) == got
}

// [@ANCHOR: ham_digital_modes_fst4_code]
/// One of the two codes, tables expanded for use.
struct Code {
    /// Information bits (message + CRC): 101 or 74.
    k: usize,
    /// Parity bit `i` is the XOR of the information bits in `rows[i]` (bit `j` of the mask is information bit `j`).
    rows: Vec<u128>,
    /// Bits of each check, 0-based.
    checks: Vec<Vec<usize>>,
    /// For each bit, its three checks, 0-based, and the position of the bit in each check's list.
    bit_checks: Vec<[(usize, usize); 3]>,
}

/// Expand a code's generator rows and parity-check tables.
// [@ANCHOR: fst4_code_tables]
fn build(gen: &[&str], mn: &[[u8; 3]], nm: &[&[u8]], nrw: &[u8], k: usize) -> Code {
    let rows = gen
        .iter()
        .map(|row| {
            let mut mask = 0u128;
            for j in 0..k {
                let digit = row.as_bytes()[j / 4] as char;
                let v = digit.to_digit(16).expect("hex digit");
                if (v >> (3 - j % 4)) & 1 == 1 {
                    mask |= 1 << j;
                }
            }
            mask
        })
        .collect();
    let checks: Vec<Vec<usize>> = nm
        .iter()
        .zip(nrw)
        .map(|(r, &n)| r[..n as usize].iter().map(|&b| b as usize - 1).collect())
        .collect();
    let bit_checks = mn
        .iter()
        .enumerate()
        .map(|(b, c3)| {
            let mut out = [(0, 0); 3];
            for (o, &c) in out.iter_mut().zip(c3) {
                let c = c as usize - 1;
                *o = (
                    c,
                    checks[c]
                        .iter()
                        .position(|&x| x == b)
                        .expect("bit in check"),
                );
            }
            out
        })
        .collect();
    Code {
        k,
        rows,
        checks,
        bit_checks,
    }
}

fn code_101() -> &'static Code {
    static C: OnceLock<Code> = OnceLock::new();
    C.get_or_init(|| {
        let nm: Vec<&[u8]> = NM_101.iter().map(|r| &r[..]).collect();
        build(&GENERATOR_101, &MN_101, &nm, &NRW_101, 101)
    })
}

fn code_74() -> &'static Code {
    static C: OnceLock<Code> = OnceLock::new();
    C.get_or_init(|| {
        let nm: Vec<&[u8]> = NM_74.iter().map(|r| &r[..]).collect();
        build(&GENERATOR_74, &MN_74, &nm, &NRW_74, 74)
    })
}

/// Systematic encode: the information bits, then one parity bit per generator row.
// [@ANCHOR: fst4_encode_info]
fn encode_info(code: &Code, info: &[u8]) -> [u8; N] {
    let mut word = 0u128;
    for (j, &b) in info.iter().enumerate() {
        word |= ((b & 1) as u128) << j;
    }
    let mut cw = [0u8; N];
    cw[..code.k].copy_from_slice(info);
    for (i, &row) in code.rows.iter().enumerate() {
        cw[code.k + i] = ((row & word).count_ones() & 1) as u8;
    }
    cw
}

/// The information bits of an FST4 message: the 77 message bits XORed with the scrambling vector, then their CRC-24 (101 bits).
// [@ANCHOR: fst4_info101]
pub fn info101(msg: &[u8; MSG_101]) -> [u8; 101] {
    let mut info = [0u8; 101];
    info[..77].copy_from_slice(&scramble(msg));
    let crc = crc24(&info[..77]);
    for i in 0..24 {
        info[77 + i] = ((crc >> (23 - i)) & 1) as u8;
    }
    info
}

/// The information bits of an FST4W message: the 50 message bits, then their CRC-24 (74 bits).
// [@ANCHOR: fst4_info74]
pub fn info74(msg: &[u8; MSG_74]) -> [u8; 74] {
    let mut info = [0u8; 74];
    info[..50].copy_from_slice(msg);
    let crc = crc24(&info[..50]);
    for i in 0..24 {
        info[50 + i] = ((crc >> (23 - i)) & 1) as u8;
    }
    info
}

/// The 240-bit LDPC(240,101) code word of an FST4 message: scrambled message, CRC-24, 139 parity bits.
// [@ANCHOR: fst4_encode101]
pub fn encode101(msg: &[u8; MSG_101]) -> [u8; N] {
    encode_info(code_101(), &info101(msg))
}

/// The 240-bit LDPC(240,74) code word of an FST4W message: message, CRC-24, 166 parity bits.
// [@ANCHOR: fst4_encode74]
pub fn encode74(msg: &[u8; MSG_74]) -> [u8; N] {
    encode_info(code_74(), &info74(msg))
}

/// Sum-product decode of 240 log-likelihood ratios (positive = bit 1) with the given code, up to `max_iter` iterations; the first
/// word that satisfies every check and the CRC is returned as its information bits with the number of its bits that disagree
/// with the hard decisions of the input. Gives up early when the number of unsatisfied checks stops falling (as WSJT-X does).
// [@ANCHOR: fst4_bp_info]
fn bp_info(code: &Code, llr: &[f32; N], max_iter: usize) -> Option<(Vec<u8>, usize)> {
    // Check-to-bit messages, per bit and slot; bit-to-check messages, per check and position.
    let mut tov = vec![[0.0f32; 3]; N];
    let mut toc: Vec<Vec<f32>> = code.checks.iter().map(|c| vec![0.0; c.len()]).collect();
    let mut zn = [0.0f32; N];
    let (mut last_bad, mut stalled) = (usize::MAX, 0);
    for iter in 0..=max_iter {
        for b in 0..N {
            zn[b] = llr[b] + tov[b].iter().sum::<f32>();
        }
        let mut cw = [0u8; N];
        for b in 0..N {
            cw[b] = (zn[b] > 0.0) as u8;
        }
        let bad = code
            .checks
            .iter()
            .filter(|c| c.iter().map(|&b| cw[b] as u32).sum::<u32>() & 1 == 1)
            .count();
        if bad == 0 && crc_ok(&cw[..code.k]) {
            let hard = (0..N).filter(|&b| (llr[b] > 0.0) != (cw[b] == 1)).count();
            return Some((cw[..code.k].to_vec(), hard));
        }
        if iter == max_iter {
            break;
        }
        if iter > 0 {
            if bad < last_bad {
                stalled = 0;
            } else {
                stalled += 1;
            }
            if stalled >= 5 && iter >= 10 && bad > 15 {
                break;
            }
        }
        last_bad = bad;
        // Bit-to-check: the bit's total belief minus what that check told it.
        for (c, (row, bits)) in toc.iter_mut().zip(&code.checks).enumerate() {
            for (t, &b) in row.iter_mut().zip(bits) {
                let slot = code.bit_checks[b]
                    .iter()
                    .position(|&(cc, _)| cc == c)
                    .unwrap();
                *t = zn[b] - tov[b][slot];
            }
        }
        // Check-to-bit (tanh rule; our LLRs are log(P1/P0), hence the signs).
        for (b, messages) in tov.iter_mut().enumerate() {
            for (msg, &(c, pos)) in messages.iter_mut().zip(&code.bit_checks[b]) {
                let prod: f32 = toc[c]
                    .iter()
                    .enumerate()
                    .filter(|&(s, _)| s != pos)
                    .map(|(_, &t)| (-t / 2.0).tanh())
                    .product();
                *msg = -2.0 * prod.clamp(-0.999_999, 0.999_999).atanh();
            }
        }
    }
    None
}

/// Decode an FST4 word: the 77 message bits and the count of bits that disagree with the hard decisions of the input, or `None`.
// [@ANCHOR: fst4_bp_decode101]
pub fn bp_decode101(llr: &[f32; N], max_iter: usize) -> Option<([u8; MSG_101], usize)> {
    let (info, hard) = bp_info(code_101(), llr, max_iter)?;
    let mut m = [0u8; MSG_101];
    m.copy_from_slice(&info[..77]);
    Some((scramble(&m), hard))
}

/// Decode an FST4W word: the 50 message bits and the count of bits that disagree with the hard decisions of the input, or `None`.
// [@ANCHOR: fst4_bp_decode74]
pub fn bp_decode74(llr: &[f32; N], max_iter: usize) -> Option<([u8; MSG_74], usize)> {
    let (info, hard) = bp_info(code_74(), llr, max_iter)?;
    let mut m = [0u8; MSG_74];
    m.copy_from_slice(&info[..50]);
    Some((m, hard))
}

// [@ANCHOR: ham_digital_modes_fst4_bits]
type Bits = [u64; 4];

fn bit(v: &Bits, i: usize) -> bool {
    (v[i / 64] >> (i % 64)) & 1 == 1
}

// [@ANCHOR: fst4_xor_into]
fn xor_into(a: &mut Bits, b: &Bits) {
    for (x, y) in a.iter_mut().zip(b) {
        *x ^= y;
    }
}

// [@ANCHOR: fst4_message_generator]
/// The code words of the `kmsg` unit messages (scrambled message bits for FST4), as 240-bit vectors: the generator matrix of the code
/// over its true message bits (the CRC bits follow from the message).
fn message_generator(code: &Code, kmsg: usize) -> Vec<[u8; N]> {
    (0..kmsg)
        .map(|j| {
            let mut info = vec![0u8; code.k];
            info[j] = 1;
            let crc = crc24(&info[..kmsg]);
            for i in 0..24 {
                info[kmsg + i] = ((crc >> (23 - i)) & 1) as u8;
            }
            encode_info(code, &info)
        })
        .collect()
}

/// Ordered-statistics decode: the 240 bits are ranked by the size of their LLR, the generator matrix of the code over its `kmsg` message
/// bits is reduced so that the most reliable independent bits are the information set, and every word that differs from the hard decisions
/// of that set in at most `order` (0, 1 or 2) of those bits is compared with the received hard decisions by the summed |LLR| of the bits that
/// differ. The closest word is returned (as its scrambled message bits) with the number of its bits that disagree with the hard decisions of
/// the input, provided that number is at most `max_errors`: a word a hundred or so bits from the received one is what the closest of a few
/// thousand unrelated code words looks like, so it is not a decode.
// [@ANCHOR: fst4_osd_info]
fn osd_info(
    code: &Code,
    kmsg: usize,
    llr: &[f32; N],
    order: usize,
    max_errors: usize,
) -> Option<(Vec<u8>, usize)> {
    let k = kmsg;
    let mut perm: Vec<usize> = (0..N).collect();
    perm.sort_by(|&a, &b| llr[b].abs().total_cmp(&llr[a].abs()));
    let mut m: Vec<Bits> = message_generator(code, k)
        .iter()
        .map(|g| {
            let mut v = [0u64; 4];
            for (c, &o) in perm.iter().enumerate() {
                if g[o] == 1 {
                    v[c / 64] |= 1 << (c % 64);
                }
            }
            v
        })
        .collect();
    // Gauss-Jordan elimination: the first k independent columns become the identity.
    let mut piv = Vec::with_capacity(k);
    for c in 0..N {
        let r = piv.len();
        if r == k {
            break;
        }
        let Some(p) = (r..k).find(|&i| bit(&m[i], c)) else {
            continue;
        };
        m.swap(r, p);
        let pivot = m[r];
        for (i, row) in m.iter_mut().enumerate() {
            if i != r && bit(row, c) {
                xor_into(row, &pivot);
            }
        }
        piv.push(c);
    }
    if piv.len() < k {
        return None;
    }
    let mut hard = [0u64; 4];
    let mut w = [0f32; N];
    for (c, &o) in perm.iter().enumerate() {
        if llr[o] > 0.0 {
            hard[c / 64] |= 1 << (c % 64);
        }
        w[c] = llr[o].abs();
    }
    let mut base = [0u64; 4];
    for (t, &c) in piv.iter().enumerate() {
        if bit(&hard, c) {
            xor_into(&mut base, &m[t]);
        }
    }
    let mut best: Option<(f32, Bits, usize)> = None;
    let mut consider = |word: &Bits| {
        let mut diff = *word;
        xor_into(&mut diff, &hard);
        let (mut weight, mut errors) = (0.0f32, 0usize);
        for (wi, &x) in diff.iter().enumerate() {
            let mut x = x;
            while x != 0 {
                weight += w[wi * 64 + x.trailing_zeros() as usize];
                errors += 1;
                x &= x - 1;
            }
        }
        if best.as_ref().is_none_or(|b| weight < b.0) {
            best = Some((weight, *word, errors));
        }
    };
    consider(&base);
    if order >= 1 {
        for (t1, row1) in m.iter().enumerate() {
            let mut w1 = base;
            xor_into(&mut w1, row1);
            consider(&w1);
            if order >= 2 {
                for row2 in &m[t1 + 1..] {
                    let mut w2 = w1;
                    xor_into(&mut w2, row2);
                    consider(&w2);
                }
            }
        }
    }
    let (_, word, errors) = best?;
    if errors > max_errors {
        return None;
    }
    let mut info = vec![0u8; k];
    for (c, &o) in perm.iter().enumerate() {
        if o < k {
            info[o] = bit(&word, c) as u8;
        }
    }
    Some((info, errors))
}

/// Ordered-statistics decode of an FST4 word (see `osd_info`), order 0, 1 or 2: the 77 message bits and the count of bits that disagree with
/// the hard decisions of the input.
// [@ANCHOR: fst4_osd_decode101]
pub fn osd_decode101(
    llr: &[f32; N],
    order: usize,
    max_errors: usize,
) -> Option<([u8; MSG_101], usize)> {
    let (info, hard) = osd_info(code_101(), MSG_101, llr, order.min(2), max_errors)?;
    let mut m = [0u8; MSG_101];
    m.copy_from_slice(&info);
    Some((scramble(&m), hard))
}

/// Ordered-statistics decode of an FST4W word (see `osd_info`), order 0, 1 or 2: the 50 message bits and the count of bits that disagree with
/// the hard decisions of the input.
// [@ANCHOR: fst4_osd_decode74]
pub fn osd_decode74(
    llr: &[f32; N],
    order: usize,
    max_errors: usize,
) -> Option<([u8; MSG_74], usize)> {
    let (info, hard) = osd_info(code_74(), MSG_74, llr, order.min(2), max_errors)?;
    let mut m = [0u8; MSG_74];
    m.copy_from_slice(&info);
    Some((m, hard))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: fst4_xor_into]
    #[test]
    fn xor_into_adds_over_gf2() {
        let mut a: Bits = [0b1100, 0, 1, u64::MAX];
        xor_into(&mut a, &[0b1010, 5, 1, 0]);
        assert_eq!(a, [0b0110, 5, 0, u64::MAX]);
    }

    // Tests [@ANCHOR: fst4_message_generator]
    #[test]
    fn message_generator_gives_systematic_words_with_their_crc() {
        let code = code_101();
        let kmsg = code.k - 24;
        let words = message_generator(code, kmsg);
        assert_eq!(words.len(), kmsg);
        for (j, word) in words.iter().enumerate() {
            assert!((0..kmsg).all(|i| word[i] == u8::from(i == j)));
            let crc = crc24(&word[..kmsg]);
            assert!((0..24).all(|i| word[kmsg + i] == ((crc >> (23 - i)) & 1) as u8));
            assert_eq!(*word, encode_info(code, &word[..code.k]));
        }
    }
}
