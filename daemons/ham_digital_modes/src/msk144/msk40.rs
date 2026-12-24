// SPDX-License-Identifier: AGPL-3.0-or-later
//! MSK40, the short-message frame of MSK144: `<CALL1 CALL2> report`, 16 message bits (a 12-bit hash of
//! the two calls and a 4-bit report), a (32,16) LDPC code and a 40-bit frame of 20 ms. Encoder, tones,
//! and a receiver that finds the frame for call pairs it is told about. Receive and library code only.
//! Protocol facts: docs/references/MSK144_SPEC.md, "MSK40".

use super::rx::{
    baseband, correlate, fine_freq_gap, mag, soft_bits_n, sync_template_for, FREQ_SPAN,
    PEAK_SEPARATION, SYNC_LEN,
};
use super::{modulate_tones, SAMPLES_PER_TONE, SAMPLE_RATE};

/// Tones (bits) and samples in one short frame; the frame repeats back to back.
pub const FRAME_TONES40: usize = 40;
pub const FRAME_SAMPLES40: usize = FRAME_TONES40 * SAMPLES_PER_TONE;

/// The MSK40 sync word (it is not the MSK144 one).
pub const SYNC_WORD40: [u8; 8] = [1, 0, 1, 1, 0, 0, 0, 1];

/// The 16 report fields, index 0-15, as four characters.
pub const REPORTS: [&str; 16] = [
    "-03", "+00", "+03", "+06", "+10", "+13", "+16", "R-03", "R+00", "R+03", "R+06", "R+10",
    "R+13", "R+16", "RRR", "73",
];

// Generator rows (bit `j` of the message, first message bit = most significant bit of the row), column
// order of the codeword, and the parity-check structure: the 3 checks of each of the 32 bits and the
// 5-7 bits of each of the 16 checks (1-based). Numeric facts of the code, 17 U.S.C. 102(b).
const GEN: [u16; 16] = [
    0x4428, 0x5a6b, 0x1b04, 0x2c12, 0x60c4, 0x1071, 0xbe6a, 0x36dd, 0xc580, 0xad9a, 0xeca2, 0x7843,
    0x332e, 0xa685, 0x5906, 0x1efe,
];
const COLORDER: [usize; 32] = [
    4, 1, 2, 3, 0, 8, 6, 10, 13, 28, 20, 23, 17, 15, 27, 25, 16, 12, 18, 19, 7, 21, 22, 11, 24, 5,
    26, 14, 9, 29, 30, 31,
];
const MN: [[u8; 3]; 32] = [
    [1, 6, 13],
    [2, 3, 14],
    [4, 8, 15],
    [5, 11, 12],
    [7, 10, 16],
    [6, 9, 15],
    [1, 11, 16],
    [2, 4, 5],
    [3, 7, 9],
    [8, 10, 12],
    [8, 13, 14],
    [1, 4, 12],
    [2, 6, 10],
    [3, 11, 15],
    [5, 9, 14],
    [7, 13, 15],
    [12, 14, 16],
    [1, 2, 8],
    [3, 5, 6],
    [4, 9, 11],
    [1, 7, 14],
    [5, 10, 13],
    [3, 4, 16],
    [2, 15, 16],
    [6, 7, 12],
    [7, 8, 11],
    [1, 9, 10],
    [2, 11, 13],
    [3, 12, 13],
    [4, 6, 14],
    [1, 5, 15],
    [8, 9, 16],
];

/// Bits of each of the 16 checks of the code as it sits before the column order is applied (bit 1..=32).
fn checks() -> Vec<Vec<usize>> {
    let mut c = vec![Vec::new(); 16];
    for (b, m) in MN.iter().enumerate() {
        for &k in m {
            c[k as usize - 1].push(b);
        }
    }
    c
}

fn rotl(x: u32, k: u32) -> u32 {
    x.rotate_left(k)
}

/// Bob Jenkins' `hashlittle` (lookup3, public domain) over `key` with `init`: the hash behind the
/// 12-bit call-pair field.
// [@ANCHOR: msk40_hashlittle]
pub fn hashlittle(key: &[u8], init: u32) -> u32 {
    let mut a = 0xdead_beefu32
        .wrapping_add(key.len() as u32)
        .wrapping_add(init);
    let (mut b, mut c) = (a, a);
    let word = |chunk: &[u8]| {
        let mut w = [0u8; 12];
        w[..chunk.len()].copy_from_slice(chunk);
        (
            u32::from_le_bytes([w[0], w[1], w[2], w[3]]),
            u32::from_le_bytes([w[4], w[5], w[6], w[7]]),
            u32::from_le_bytes([w[8], w[9], w[10], w[11]]),
        )
    };
    let mut rest = key;
    while rest.len() > 12 {
        let (x, y, z) = word(&rest[..12]);
        a = a.wrapping_add(x);
        b = b.wrapping_add(y);
        c = c.wrapping_add(z);
        a = a.wrapping_sub(c) ^ rotl(c, 4);
        c = c.wrapping_add(b);
        b = b.wrapping_sub(a) ^ rotl(a, 6);
        a = a.wrapping_add(c);
        c = c.wrapping_sub(b) ^ rotl(b, 8);
        b = b.wrapping_add(a);
        a = a.wrapping_sub(c) ^ rotl(c, 16);
        c = c.wrapping_add(b);
        b = b.wrapping_sub(a) ^ rotl(a, 19);
        a = a.wrapping_add(c);
        c = c.wrapping_sub(b) ^ rotl(b, 4);
        b = b.wrapping_add(a);
        rest = &rest[12..];
    }
    if rest.is_empty() {
        return c;
    }
    let (x, y, z) = word(rest);
    a = a.wrapping_add(x);
    b = b.wrapping_add(y);
    c = c.wrapping_add(z);
    c = (c ^ b).wrapping_sub(rotl(b, 14));
    a = (a ^ c).wrapping_sub(rotl(c, 11));
    b = (b ^ a).wrapping_sub(rotl(a, 25));
    c = (c ^ b).wrapping_sub(rotl(b, 16));
    a = (a ^ c).wrapping_sub(rotl(c, 4));
    b = (b ^ a).wrapping_sub(rotl(a, 14));
    c = (c ^ b).wrapping_sub(rotl(b, 24));
    c
}

/// The 12-bit hash of a call pair: the text `CALL1 CALL2` upper-cased, runs of blanks collapsed,
/// padded with blanks to 37 characters, `hashlittle` with seed 146, low 12 bits.
// [@ANCHOR: msk40_call_hash]
pub fn call_hash(pair: &str) -> u16 {
    let up = pair.to_ascii_uppercase();
    let mut text = up.split_whitespace().collect::<Vec<_>>().join(" ");
    text.truncate(37);
    let mut key = text.into_bytes();
    key.resize(37, b' ');
    (hashlittle(&key, 146) & 0xfff) as u16
}

/// Split `<CALL1 CALL2> report` into the call-pair text and the report index (0-15), or `None` if the
/// text is not a short message: the report must be one of `REPORTS` and the calls at least 7 characters.
// [@ANCHOR: msk40_parse]
pub fn parse(text: &str) -> Option<(String, usize)> {
    let up = text.to_ascii_uppercase();
    let t = up.split_whitespace().collect::<Vec<_>>().join(" ");
    let close = t.find('>')?;
    // `<` first, and the pair (between the brackets) at least 7 characters: the oracle needs `>` at
    // position 9 or later.
    if !t.starts_with('<') || close < 8 {
        return None;
    }
    let rpt = t.get(close + 1..)?.trim();
    let idx = REPORTS.iter().position(|r| *r == rpt)?;
    Some((t[1..close].to_string(), idx))
}

/// The 16 message bits (bit 0 = least significant of `12-bit hash * 16 + report`), as the encoder takes them.
fn message_bits(ig: u16) -> [u8; 16] {
    let mut m = [0u8; 16];
    for (i, b) in m.iter_mut().enumerate() {
        *b = ((ig >> i) & 1) as u8;
    }
    m
}

/// The 32-bit codeword for 16 message bits: 16 parity bits then the message, put into the code's
/// column order.
// [@ANCHOR: msk40_encode32]
pub fn encode32(msg: &[u8; 16]) -> [u8; 32] {
    let mut itmp = [0u8; 32];
    for (i, g) in GEN.iter().enumerate() {
        let mut s = 0u8;
        for (j, &m) in msg.iter().enumerate() {
            s ^= m & ((g >> (15 - j)) & 1) as u8;
        }
        itmp[i] = s;
    }
    itmp[16..].copy_from_slice(msg);
    let mut cw = [0u8; 32];
    for (k, &c) in COLORDER.iter().enumerate() {
        cw[c] = itmp[k];
    }
    cw
}

/// The 40 channel tones (0 = low tone, 1 = high tone) for the 40 frame bits: sync word then codeword,
/// by the same offset-QPSK product rule as MSK144 (wrapping at the end of the frame).
// [@ANCHOR: msk40_tones_from_bits]
pub fn tones_from_bits(msg: &[u8; 16]) -> [u8; FRAME_TONES40] {
    let cw = encode32(msg);
    let mut f = [0u8; FRAME_TONES40];
    f[..8].copy_from_slice(&SYNC_WORD40);
    f[8..].copy_from_slice(&cw);
    let s = |i: usize| if f[i % FRAME_TONES40] == 1 { 1i32 } else { -1 };
    let mut t = [0u8; FRAME_TONES40];
    for i in 0..FRAME_TONES40 / 2 {
        let even = (s(2 * i + 1) * s(2 * i) + 1) / 2;
        let odd = (s(2 * i + 1) * s(2 * i + 2) + 1) / 2;
        t[2 * i] = (1 - even) as u8;
        t[2 * i + 1] = odd as u8;
    }
    t
}

/// The 40 channel tones for `<CALL1 CALL2> report` text, or `None` if it is not a short message.
// [@ANCHOR: msk40_tones]
pub fn tones(text: &str) -> Option<[u8; FRAME_TONES40]> {
    let (pair, rpt) = parse(text)?;
    Some(tones_from_bits(&message_bits(
        call_hash(&pair) * 16 + rpt as u16,
    )))
}

/// Audio of `frames` back-to-back short frames, tones at `centre - 500` and `centre + 500` Hz.
// [@ANCHOR: msk40_modulate]
pub fn modulate(tones: &[u8; FRAME_TONES40], centre_hz: f64, amp: f32, frames: usize) -> Vec<f32> {
    modulate_tones(tones, centre_hz, amp, frames)
}

/// Sum-product decode of 32 log-likelihood ratios (positive = 1): the 16 message bits of the first
/// codeword that satisfies all 16 checks within `max_iter` iterations.
// [@ANCHOR: msk40_bp_decode]
pub fn bp_decode(llr: &[f32; 32], max_iter: usize) -> Option<[u8; 16]> {
    // The checks are written for the codeword as sent; the message bits sit at the positions
    // `COLORDER[16..]`.
    let ll = *llr;
    let chk = checks();
    let mut tov = [[0.0f32; 3]; 32];
    let mut zn = [0.0f32; 32];
    for iter in 0..=max_iter {
        for b in 0..32 {
            zn[b] = ll[b] + tov[b].iter().sum::<f32>();
        }
        let hard: Vec<u8> = zn.iter().map(|&z| (z > 0.0) as u8).collect();
        let bad = chk
            .iter()
            .any(|bits| bits.iter().map(|&b| hard[b] as u32).sum::<u32>() & 1 == 1);
        if !bad {
            let mut m = [0u8; 16];
            for (i, b) in m.iter_mut().enumerate() {
                *b = hard[COLORDER[16 + i]];
            }
            return Some(m);
        }
        if iter == max_iter {
            break;
        }
        let mut toc = [[0.0f32; 32]; 16];
        for (c, bits) in chk.iter().enumerate() {
            for &b in bits {
                let slot = (0..3).find(|&k| MN[b][k] as usize == c + 1).unwrap();
                toc[c][b] = zn[b] - tov[b][slot];
            }
        }
        for b in 0..32 {
            for k in 0..3 {
                let c = MN[b][k] as usize - 1;
                let prod: f32 = chk[c]
                    .iter()
                    .filter(|&&o| o != b)
                    .map(|&o| (-toc[c][o] / 2.0).tanh())
                    .product();
                tov[b][k] = -2.0 * prod.clamp(-0.999_999, 0.999_999).atanh();
            }
        }
    }
    None
}

/// One received short message that matched a call pair the receiver was given.
// [@ANCHOR: msk40_decoded_struct]
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded40 {
    /// `<CALL1 CALL2> report`.
    pub text: String,
    pub report: usize,
    /// Sample index of the start of a frame in the buffer, and the measured centre frequency.
    pub start: usize,
    pub freq_hz: f32,
}

const MAX_BAD_SYNC40: usize = 3;
const MAX_HARD_ERRORS40: usize = 4;
const BP_ITERATIONS40: usize = 10;
const MAX_PEAKS40: usize = 40;

/// The 40 soft bits (positive = 1) of the frame at `start` in baseband `c` whose carrier is `df` Hz
/// off; carrier phase from its sync word.
// [@ANCHOR: msk40_frame_soft]
fn frame_soft(c: &[(f32, f32)], start: usize, df: f64, tmpl: &[(f32, f32); SYNC_LEN]) -> Vec<f32> {
    let w = std::f64::consts::TAU * df / SAMPLE_RATE as f64;
    let mut f: Vec<(f32, f32)> = (0..FRAME_SAMPLES40)
        .map(|n| {
            let (s, co) = (-(w * n as f64)).sin_cos();
            let x = c[start + n];
            (
                x.0 * co as f32 - x.1 * s as f32,
                x.0 * s as f32 + x.1 * co as f32,
            )
        })
        .collect();
    let a = correlate(&f, 0, tmpl);
    let ph = a.1.atan2(a.0);
    let (s, co) = (-ph).sin_cos();
    for x in f.iter_mut() {
        *x = (x.0 * co - x.1 * s, x.0 * s + x.1 * co);
    }
    soft_bits_n(&f)
}

/// Decode 40 soft bits (the sum of one or more frames) and report the message bits if the sync word
/// is nearly right and the codeword is within `MAX_HARD_ERRORS40` of the hard decisions.
// [@ANCHOR: msk40_finish]
fn finish(mut soft: Vec<f32>) -> Option<[u8; 16]> {
    let bad = (0..8)
        .filter(|&i| (soft[i] >= 0.0) != (SYNC_WORD40[i] == 1))
        .count();
    if bad > MAX_BAD_SYNC40 {
        return None;
    }
    let n = soft.len() as f32;
    let av = soft.iter().sum::<f32>() / n;
    let sd = (soft.iter().map(|v| v * v).sum::<f32>() / n - av * av).sqrt();
    if sd <= 0.0 {
        return None;
    }
    let mut llr = [0f32; 32];
    for i in 0..32 {
        llr[i] = 2.0 * (soft[8 + i] / sd) / (0.75 * 0.75);
    }
    soft.clear();
    let m = bp_decode(&llr, BP_ITERATIONS40)?;
    let cw = encode32(&m);
    let hard = (0..32).filter(|&i| (llr[i] > 0.0) != (cw[i] == 1)).count();
    (hard <= MAX_HARD_ERRORS40).then_some(m)
}

/// Find short messages in `samples` (12 kHz audio) near `centre_hz` (the middle of the two tones, search
/// +-`tol_hz`) that carry the hash of one of `pairs` (`("K1ABC", "W9XYZ")` means `<K1ABC W9XYZ>`). The
/// message has no CRC, only a 12-bit hash, so a result needs a pair to match; a report not sent to one
/// of the given pairs is never returned. A buffer needs at least two frames (480 samples).
// [@ANCHOR: msk40_decode]
pub fn decode(
    samples: &[f32],
    centre_hz: f32,
    tol_hz: f32,
    pairs: &[(&str, &str)],
) -> Vec<Decoded40> {
    let want: Vec<(u16, String)> = pairs
        .iter()
        .map(|(a, b)| {
            let t = format!("{} {}", a.to_ascii_uppercase(), b.to_ascii_uppercase());
            (call_hash(&t), t)
        })
        .collect();
    if samples.len() < 2 * FRAME_SAMPLES40 || want.is_empty() {
        return Vec::new();
    }
    let tmpl = sync_template_for(&SYNC_WORD40);
    let step = 25.0f32;
    let nfreq = (tol_hz / step).floor() as i32;
    let last = samples.len() - 2 * FRAME_SAMPLES40;
    let mut best = vec![(-1f32, 0usize); last + 1];
    let mut bands = Vec::new();
    for k in -nfreq..=nfreq {
        let fc = centre_hz as f64 + (k as f32 * step) as f64;
        let c = baseband(samples, fc);
        for (s, b) in best.iter_mut().enumerate() {
            let m = mag(correlate(&c, s, &tmpl)) + mag(correlate(&c, s + FRAME_SAMPLES40, &tmpl));
            if m > b.0 {
                *b = (m, bands.len());
            }
        }
        bands.push((fc, c));
    }
    let mut order: Vec<usize> = (0..=last).collect();
    order.sort_by(|&a, &b| best[b].0.total_cmp(&best[a].0));
    let mut taken: Vec<usize> = Vec::new();
    let mut out: Vec<Decoded40> = Vec::new();
    for s in order {
        if taken.len() >= MAX_PEAKS40 {
            break;
        }
        // The sync word repeats every frame, so peaks come every 240 samples: skip those near a
        // peak already tried (modulo the frame length too).
        if taken.iter().any(|&t| {
            (t.abs_diff(s) % FRAME_SAMPLES40).min(FRAME_SAMPLES40 - t.abs_diff(s) % FRAME_SAMPLES40)
                < PEAK_SEPARATION
        }) {
            continue;
        }
        taken.push(s);
        let pick = (s.saturating_sub(2)..=(s + 2).min(last))
            .flat_map(|s2| bands.iter().map(move |(fc, c)| (s2, fc, c)))
            .map(|(s2, fc, c)| (fine_freq_gap(c, s2, &tmpl, FRAME_SAMPLES40), s2, *fc, c))
            .max_by(|x, y| x.0 .1.total_cmp(&y.0 .1))
            .unwrap();
        let ((df, _), start, fc, c) = pick;
        debug_assert!(df.abs() <= FREQ_SPAN);
        let at = |k: i64| -> Option<usize> {
            let p = start as i64 + k * FRAME_SAMPLES40 as i64;
            (p >= 0 && p as usize + FRAME_SAMPLES40 <= c.len()).then_some(p as usize)
        };
        let frames: Vec<(i64, Vec<f32>)> = (-4..=4)
            .filter_map(|k| {
                at(k).map(|p| {
                    let mut v = frame_soft(c, p, df, &tmpl);
                    let sd = (v.iter().map(|x| x * x).sum::<f32>() / 40.0).sqrt();
                    if sd > 0.0 {
                        v.iter_mut().for_each(|x| *x /= sd);
                    }
                    (k, v)
                })
            })
            .collect();
        'runs: for len in 1..=frames.len() {
            for first in 0..=frames.len() - len {
                let run = &frames[first..first + len];
                if !run.iter().any(|(k, _)| *k == 0) {
                    continue;
                }
                let mut sum = vec![0f32; 40];
                for (_, v) in run {
                    for i in 0..40 {
                        sum[i] += v[i];
                    }
                }
                let Some(m) = finish(sum) else { continue };
                let ig: u16 = (0..16).map(|i| (m[i] as u16) << i).sum();
                let (hash, rpt) = (ig >> 4, (ig & 15) as usize);
                if let Some((_, t)) = want.iter().find(|(h, _)| *h == hash) {
                    let text = format!("<{}> {}", t, REPORTS[rpt]);
                    if !out.iter().any(|d| d.text == text && d.start == start) {
                        out.push(Decoded40 {
                            text,
                            report: rpt,
                            start,
                            freq_hz: (fc + df) as f32,
                        });
                    }
                    break 'runs;
                }
            }
        }
    }
    out
}
