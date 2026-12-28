// SPDX-License-Identifier: AGPL-3.0-or-later
//! MSK144 short-message frame ("MSK40"), our own implementation: `<CALL1 CALL2> report`, sent as a
//! 40-bit frame (8 sync bits and a (32,16) LDPC codeword of a 12-bit call-pair hash and a 4-bit
//! report) in 40 channel tones, 240 samples at 12 kHz. Library code only: nothing here keys a
//! radio. Facts: docs/references/MSK144_SPEC.md. WSJT-X is a test oracle only (tools/msk144_oracle).
//! The parity tables are numeric facts of the code (17 U.S.C. 102(b)), AGPL-3.0-or-later otherwise.

use super::{SAMPLES_PER_TONE, SAMPLE_RATE};

/// Tones (bits) and samples in a short frame.
pub const SHORT_TONES: usize = 40;
pub const SHORT_SAMPLES: usize = SHORT_TONES * SAMPLES_PER_TONE;

/// The short frame's sync word: the 144-bit frame's word reversed.
const SYNC_REV: [u8; 8] = [1, 0, 1, 1, 0, 0, 0, 1];

/// The 16 reports a short frame can carry, as the four characters WSJT-X compares.
pub const REPORTS: [&str; 16] = [
    "-03", "+00", "+03", "+06", "+10", "+13", "+16", "R-03", "R+00", "R+03", "R+06", "R+10",
    "R+13", "R+16", "RRR", "73",
];

/// Rows of the 16x16 generator (bit `15 - j` of row `i` is entry `j`) and the column order that
/// puts the 16 parity bits and 16 message bits into transmitted order.
const GEN: [u16; 16] = [
    0x4428, 0x5a6b, 0x1b04, 0x2c12, 0x60c4, 0x1071, 0xbe6a, 0x36dd, 0xc580, 0xad9a, 0xeca2, 0x7843,
    0x332e, 0xa685, 0x5906, 0x1efe,
];
const COLORDER: [usize; 32] = [
    4, 1, 2, 3, 0, 8, 6, 10, 13, 28, 20, 23, 17, 15, 27, 25, 16, 12, 18, 19, 7, 21, 22, 11, 24, 5,
    26, 14, 9, 29, 30, 31,
];

/// Parity checks of the code: for each of the 16 checks the bits (1-based, transmitted order) it
/// covers, 0 padding the rows of 5 or 6 bits.
const CHECKS: [[u8; 7]; 16] = [
    [1, 7, 12, 18, 21, 27, 31],
    [2, 8, 13, 18, 24, 28, 0],
    [2, 9, 14, 19, 23, 29, 0],
    [3, 8, 12, 20, 23, 30, 0],
    [4, 8, 15, 19, 22, 31, 0],
    [1, 6, 13, 19, 25, 30, 0],
    [5, 9, 16, 21, 25, 26, 0],
    [3, 10, 11, 18, 26, 32, 0],
    [6, 9, 15, 20, 27, 32, 0],
    [5, 10, 13, 22, 27, 0, 0],
    [4, 7, 14, 20, 26, 28, 0],
    [4, 10, 12, 17, 25, 29, 0],
    [1, 11, 16, 22, 28, 29, 0],
    [2, 11, 15, 17, 21, 30, 0],
    [3, 6, 14, 16, 24, 31, 0],
    [5, 7, 17, 23, 24, 32, 0],
];

fn rot(x: u32, k: u32) -> u32 {
    x.rotate_left(k)
}

/// Bob Jenkins' lookup3 `hashlittle` (public domain), the hash WSJT-X uses for call pairs.
// [@ANCHOR: msk40_lookup3]
pub fn lookup3(key: &[u8], initval: u32) -> u32 {
    let mut a = 0xdead_beefu32
        .wrapping_add(key.len() as u32)
        .wrapping_add(initval);
    let (mut b, mut c) = (a, a);
    let mut k = key;
    let word = |s: &[u8], i: usize| u32::from_le_bytes([s[i], s[i + 1], s[i + 2], s[i + 3]]);
    while k.len() > 12 {
        a = a.wrapping_add(word(k, 0));
        b = b.wrapping_add(word(k, 4));
        c = c.wrapping_add(word(k, 8));
        a = a.wrapping_sub(c);
        a ^= rot(c, 4);
        c = c.wrapping_add(b);
        b = b.wrapping_sub(a);
        b ^= rot(a, 6);
        a = a.wrapping_add(c);
        c = c.wrapping_sub(b);
        c ^= rot(b, 8);
        b = b.wrapping_add(a);
        a = a.wrapping_sub(c);
        a ^= rot(c, 16);
        c = c.wrapping_add(b);
        b = b.wrapping_sub(a);
        b ^= rot(a, 19);
        a = a.wrapping_add(c);
        c = c.wrapping_sub(b);
        c ^= rot(b, 4);
        b = b.wrapping_add(a);
        k = &k[12..];
    }
    if k.is_empty() {
        return c;
    }
    let mut tail = [0u8; 12];
    tail[..k.len()].copy_from_slice(k);
    a = a.wrapping_add(word(&tail, 0));
    b = b.wrapping_add(word(&tail, 4));
    c = c.wrapping_add(word(&tail, 8));
    c ^= b;
    c = c.wrapping_sub(rot(b, 14));
    a ^= c;
    a = a.wrapping_sub(rot(c, 11));
    b ^= a;
    b = b.wrapping_sub(rot(a, 25));
    c ^= b;
    c = c.wrapping_sub(rot(b, 16));
    a ^= c;
    a = a.wrapping_sub(rot(c, 4));
    b ^= a;
    b = b.wrapping_sub(rot(a, 14));
    c ^= b;
    c = c.wrapping_sub(rot(b, 24));
    c
}

/// The 12-bit hash of a call pair written `CALL1 CALL2`: upper-cased, runs of blanks collapsed,
/// padded with blanks to 37 characters, lookup3 with initial value 146, low 12 bits.
// [@ANCHOR: msk40_hash12]
pub fn hash12(calls: &str) -> u16 {
    let mut s = String::new();
    for w in calls.split_whitespace() {
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(&w.to_ascii_uppercase());
    }
    let mut buf = [b' '; 37];
    let n = s.len().min(37);
    buf[..n].copy_from_slice(&s.as_bytes()[..n]);
    (lookup3(&buf, 146) & 0xfff) as u16
}

/// The 32-bit codeword of a 16-bit message (bit `i` of `msg` is message bit `i`): 16 parity bits,
/// then the message bits, put into transmitted order by the column order.
// [@ANCHOR: msk40_encode32]
pub fn encode32(msg: u16) -> [u8; 32] {
    let m: Vec<u8> = (0..16).map(|i| ((msg >> i) & 1) as u8).collect();
    let mut itmp = [0u8; 32];
    for (i, row) in GEN.iter().enumerate() {
        let s: u32 = (0..16)
            .map(|j| (m[j] & ((row >> (15 - j)) & 1) as u8) as u32)
            .sum();
        itmp[i] = (s & 1) as u8;
    }
    itmp[16..].copy_from_slice(&m);
    let mut cw = [0u8; 32];
    for (i, &c) in COLORDER.iter().enumerate() {
        cw[c] = itmp[i];
    }
    cw
}

/// The 16-bit message of a call-pair hash and a report index: `16 * hash + report`.
pub fn message16(hash: u16, report: usize) -> u16 {
    (hash << 4) | (report as u16 & 15)
}

/// The 40 channel tones (0 = low tone, 1 = high tone) of a 16-bit message: the reversed sync word
/// and the codeword, mapped to tones by the same offset-QPSK product rule as the 144-tone frame.
// [@ANCHOR: msk40_tones_from_message]
pub fn tones_from_message(msg: u16) -> [u8; SHORT_TONES] {
    let mut bits = [0u8; SHORT_TONES];
    bits[..8].copy_from_slice(&SYNC_REV);
    bits[8..].copy_from_slice(&encode32(msg));
    let s = |i: usize| if bits[i % SHORT_TONES] == 1 { 1i32 } else { -1 };
    let mut t = [0u8; SHORT_TONES];
    for i in 0..SHORT_TONES / 2 {
        let even = (s(2 * i + 1) * s(2 * i) + 1) / 2;
        let odd = (s(2 * i + 1) * s(2 * i + 2) + 1) / 2;
        t[2 * i] = (1 - even) as u8;
        t[2 * i + 1] = odd as u8;
    }
    t
}

/// Split `<CALL1 CALL2> report` into the call pair and the report index, or `None` if it is not a
/// short message (the report must be one of `REPORTS`).
// [@ANCHOR: msk40_parse]
pub fn parse(text: &str) -> Option<(String, usize)> {
    let t = text.trim();
    let close = t.find('>')?;
    let calls = t.get(1..close)?;
    if !t.starts_with('<') || calls.split_whitespace().count() != 2 {
        return None;
    }
    let rpt = t[close + 1..].trim().to_ascii_uppercase();
    let idx = REPORTS.iter().position(|r| *r == rpt)?;
    Some((calls.split_whitespace().collect::<Vec<_>>().join(" "), idx))
}

/// The 40 channel tones for `<CALL1 CALL2> report` text, or `None` if the text is not a short message.
// [@ANCHOR: msk40_tones]
pub fn tones(text: &str) -> Option<[u8; SHORT_TONES]> {
    let (calls, rpt) = parse(text)?;
    Some(tones_from_message(message16(hash12(&calls), rpt)))
}

/// Audio of `frames` consecutive short frames: the same continuous-phase FSK as `modulate`.
// [@ANCHOR: msk40_modulate]
pub fn modulate(tones: &[u8; SHORT_TONES], centre_hz: f64, amp: f32, frames: usize) -> Vec<f32> {
    let w = std::f64::consts::TAU / SAMPLE_RATE as f64;
    let mut phi = 0.0f64;
    let mut out = Vec::with_capacity(frames * SHORT_SAMPLES);
    for _ in 0..frames {
        for &t in tones.iter() {
            let dphi = w * (centre_hz + if t == 1 { 500.0 } else { -500.0 });
            for _ in 0..SAMPLES_PER_TONE {
                out.push(amp * phi.cos() as f32);
                phi = (phi + dphi) % std::f64::consts::TAU;
            }
        }
    }
    out
}

/// Sum-product decode of 32 log-likelihood ratios (positive = bit 1). Returns the 16 message bits
/// (bit `i` of the result is message bit `i`) of the first word that satisfies every check within
/// `max_iter` iterations.
// [@ANCHOR: msk40_bp_decode]
pub fn bp_decode(llr: &[f32; 32], max_iter: usize) -> Option<u16> {
    let nrw: Vec<usize> = CHECKS
        .iter()
        .map(|r| r.iter().filter(|&&b| b != 0).count())
        .collect();
    let mut tov = [[0.0f32; 16]; 32];
    let mut zn = [0.0f32; 32];
    for iter in 0..=max_iter {
        for b in 0..32 {
            zn[b] = llr[b] + tov[b].iter().sum::<f32>();
        }
        let cw: Vec<u8> = zn.iter().map(|&z| (z > 0.0) as u8).collect();
        let ok = (0..16).all(|c| {
            (0..nrw[c])
                .map(|s| cw[CHECKS[c][s] as usize - 1] as u32)
                .sum::<u32>()
                % 2
                == 0
        });
        if ok {
            // Undo the column order, then the last 16 bits are the message.
            let mut itmp = [0u8; 32];
            for (i, &c) in COLORDER.iter().enumerate() {
                itmp[i] = cw[c];
            }
            return Some((0..16).map(|i| (itmp[16 + i] as u16) << i).sum());
        }
        if iter == max_iter {
            break;
        }
        let mut toc = [[0.0f32; 7]; 16];
        for c in 0..16 {
            for (t, &bit) in toc[c].iter_mut().zip(&CHECKS[c][..nrw[c]]) {
                let b = bit as usize - 1;
                *t = zn[b] - tov[b][c];
            }
        }
        for c in 0..16 {
            for (s, &bit) in CHECKS[c][..nrw[c]].iter().enumerate() {
                let b = bit as usize - 1;
                let prod: f32 = toc[c][..nrw[c]]
                    .iter()
                    .enumerate()
                    .filter(|&(s2, _)| s2 != s)
                    .map(|(_, t)| (-t / 2.0).tanh())
                    .product();
                let p = prod.clamp(-0.999_999, 0.999_999);
                tov[b][c] = -2.0 * p.atanh();
            }
        }
    }
    None
}

/// The 12-sample half-sine pulse of one short-frame bit (the matched filter and the sync word template).
// [@ANCHOR: msk40_pulse]
fn pulse() -> [f32; 12] {
    let mut p = [0f32; 12];
    for (i, v) in p.iter_mut().enumerate() {
        *v = (i as f32 * std::f32::consts::PI / 12.0).sin();
    }
    p
}

/// A decoded short frame: the call-pair hash and the report index it carried, and how many of its
/// 32 codeword bits disagreed with the hard decisions of the received signal.
// [@ANCHOR: msk40_short_frame_struct]
#[derive(Clone, Debug, PartialEq)]
pub struct ShortFrame {
    pub hash: u16,
    pub report: usize,
    pub hard_errors: usize,
}

/// The waveform of the sync word at baseband: odd bits (1-based) on the imaginary arm half a pulse early.
// [@ANCHOR: msk40_sync_template]
fn sync_template() -> [(f32, f32); 42] {
    let p = pulse();
    let s: Vec<f32> = SYNC_REV.iter().map(|&b| 2.0 * b as f32 - 1.0).collect();
    let mut cb = [(0f32, 0f32); 42];
    for i in 0..6 {
        cb[i].1 = p[6 + i] * s[0];
        cb[36 + i].0 = p[i] * s[7];
    }
    for k in 0..3 {
        for i in 0..12 {
            cb[6 + 12 * k + i].1 = p[i] * s[2 * k + 2];
            cb[12 * k + i].0 = p[i] * s[2 * k + 1];
        }
    }
    cb
}

/// Correlation of the first 42 samples of `c` with the sync template.
// [@ANCHOR: msk40_sync_correlation]
fn sync_correlation(c: &[(f32, f32)], cb: &[(f32, f32); 42]) -> (f32, f32) {
    let mut a = (0f32, 0f32);
    for (x, y) in c.iter().zip(cb) {
        a.0 += x.0 * y.0 + x.1 * y.1;
        a.1 += x.1 * y.0 - x.0 * y.1;
    }
    a
}

/// Decode one short frame from 240 baseband samples (carrier within a few Hz of zero, the frame
/// starting at sample 0): rotate the sync word to the real axis, matched-filter 40 soft bits,
/// reject frames whose sync word has more than 3 wrong bits, and run belief propagation.
/// `snr_db` sets the noise estimate for the decoder (use 0 if unknown).
// [@ANCHOR: msk40_decode_frame]
pub fn decode_frame(c: &[(f32, f32); SHORT_SAMPLES], snr_db: f32) -> Option<ShortFrame> {
    let p = pulse();
    let cca = sync_correlation(c, &sync_template());
    let ph = cca.1.atan2(cca.0);
    let (sn, cs) = ph.sin_cos();
    // c * conj(cfac), cfac = (cs, sn).
    let r: Vec<(f32, f32)> = c
        .iter()
        .map(|&(x, y)| (x * cs + y * sn, y * cs - x * sn))
        .collect();
    let mut soft = [0f32; SHORT_TONES];
    soft[0] = (0..6).map(|i| r[i].1 * p[6 + i]).sum::<f32>()
        + (0..6)
            .map(|i| r[SHORT_SAMPLES - 6 + i].1 * p[i])
            .sum::<f32>();
    soft[1] = (0..12).map(|i| r[i].0 * p[i]).sum::<f32>();
    for i in 1..20 {
        soft[2 * i] = (0..12).map(|k| r[i * 12 - 6 + k].1 * p[k]).sum();
        soft[2 * i + 1] = (0..12).map(|k| r[i * 12 + k].0 * p[k]).sum();
    }
    let hard: Vec<u8> = soft.iter().map(|&v| (v >= 0.0) as u8).collect();
    let bad_sync = (0..8).filter(|&i| hard[i] != SYNC_REV[i]).count();
    if bad_sync > 3 {
        return None;
    }
    let av = soft.iter().sum::<f32>() / 40.0;
    let var = soft.iter().map(|v| v * v).sum::<f32>() / 40.0 - av * av;
    let sd = var.max(1e-12).sqrt();
    for v in soft.iter_mut() {
        *v /= sd;
    }
    let sigma = if snr_db < 0.0 {
        0.75 - 0.11 * snr_db
    } else {
        0.75
    };
    let mut llr = [0f32; 32];
    for i in 0..32 {
        llr[i] = 2.0 * soft[8 + i] / (sigma * sigma);
    }
    let msg = bp_decode(&llr, 5)?;
    let cw = encode32(msg);
    let mut errs = 0;
    let mut cord = 0f32;
    for i in 0..32 {
        if cw[i] != hard[8 + i] {
            errs += 1;
            cord += soft[8 + i].abs();
        }
    }
    if errs > 4 || cord >= 0.65 {
        return None;
    }
    Some(ShortFrame {
        hash: msg >> 4,
        report: (msg & 15) as usize,
        hard_errors: errs,
    })
}

/// The text of a decoded frame for the call pair `calls` we are working (`MYCALL HISCALL`): the
/// frame must carry that pair's hash and a reply report (index 7 or more, as WSJT-X requires).
// [@ANCHOR: msk40_text_for]
pub fn text_for(frame: &ShortFrame, calls: &str) -> Option<String> {
    if frame.hash != hash12(calls) || frame.report < 7 {
        return None;
    }
    let calls: Vec<&str> = calls.split_whitespace().collect();
    Some(format!(
        "<{} {}> {}",
        calls[0].to_ascii_uppercase(),
        calls[1].to_ascii_uppercase(),
        REPORTS[frame.report]
    ))
}

/// Carrier offsets tried around the expected centre, in Hz.
const OFFSETS_HZ: [f64; 7] = [0.0, -8.0, 8.0, -16.0, 16.0, -24.0, 24.0];
/// Most consecutive frames added together before decoding.
const MAX_AVERAGE: usize = 3;
/// Strongest sync peaks tried for each offset and number of averaged frames, the spacing that makes
/// two peaks different, and how far around a peak the start sample is tried.
const PEAKS: usize = 20;
const PEAK_SEPARATION: usize = 12;
const PEAK_SLACK: usize = 2;

/// The start samples worth decoding in `c`: those around the strongest sync correlations.
// [@ANCHOR: msk40_candidates]
fn candidates(c: &[(f32, f32)], cb: &[(f32, f32); 42]) -> Vec<usize> {
    let last = c.len() - SHORT_SAMPLES;
    let power: Vec<f32> = (0..=last)
        .map(|i| {
            let a = sync_correlation(&c[i..], cb);
            a.0 * a.0 + a.1 * a.1
        })
        .collect();
    let mut order: Vec<usize> = (0..=last).collect();
    order.sort_by(|&a, &b| power[b].total_cmp(&power[a]));
    let mut peaks: Vec<usize> = Vec::new();
    for i in order {
        if peaks.len() >= PEAKS {
            break;
        }
        if peaks.iter().all(|&p| p.abs_diff(i) >= PEAK_SEPARATION) {
            peaks.push(i);
        }
    }
    peaks
        .into_iter()
        .flat_map(|p| p.saturating_sub(PEAK_SLACK)..=(p + PEAK_SLACK).min(last))
        .collect()
}

/// Find the best short frame in `samples` (12 kHz audio, tones at `centre_hz` -/+ 500 Hz): for each
/// carrier offset, and for one to three consecutive frames added together (the frame is repeated, so
/// adding them lifts a weak ping), decode around the strongest sync correlations. The call pair and
/// report found most often win (a false word turns up once), then the one with the fewest hard
/// errors. Returns the start sample with the frame.
// [@ANCHOR: msk40_decode_audio]
pub fn decode_audio(samples: &[f32], centre_hz: f32, snr_db: f32) -> Option<(usize, ShortFrame)> {
    if samples.len() < SHORT_SAMPLES {
        return None;
    }
    let cb = sync_template();
    // (hits, start, frame) for each different call-pair hash and report.
    let mut found: Vec<(usize, usize, ShortFrame)> = Vec::new();
    for offset in OFFSETS_HZ {
        let c = super::rx::baseband(samples, centre_hz as f64 + offset);
        let mut sum = c.clone();
        for frames in 1..=MAX_AVERAGE {
            if frames > 1 {
                let shift = (frames - 1) * SHORT_SAMPLES;
                if c.len() < shift + SHORT_SAMPLES {
                    break;
                }
                sum.truncate(c.len() - shift);
                for (s, x) in sum.iter_mut().zip(&c[shift..]) {
                    s.0 += x.0;
                    s.1 += x.1;
                }
            }
            for start in candidates(&sum, &cb) {
                let w: &[(f32, f32); SHORT_SAMPLES] =
                    sum[start..start + SHORT_SAMPLES].try_into().unwrap();
                let Some(f) = decode_frame(w, snr_db) else {
                    continue;
                };
                match found
                    .iter_mut()
                    .find(|(_, _, g)| (g.hash, g.report) == (f.hash, f.report))
                {
                    Some(e) => {
                        e.0 += 1;
                        if f.hard_errors < e.2.hard_errors {
                            (e.1, e.2) = (start, f);
                        }
                    }
                    None => found.push((1, start, f)),
                }
            }
        }
    }
    found
        .into_iter()
        .max_by(|a, b| (a.0, b.2.hard_errors).cmp(&(b.0, a.2.hard_errors)))
        .map(|(_, start, f)| (start, f))
}
