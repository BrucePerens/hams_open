// SPDX-License-Identifier: AGPL-3.0-or-later
//! JTTY receiver: sync search over time and frequency, soft tail-biting decode, CRC and source
//! validation (docs/references/JTTY_SPEC.md sections 3, 4 and 9).

use super::source::{decode_word, render_message, Atom};
use super::wire::{self, FRAME_SYMBOLS, G0, G1, INFO_BITS, NSPS, SAMPLE_RATE, SYNC};
use rustfft::{num_complex::Complex, FftPlanner};

const FRAME_SAMPLES: usize = FRAME_SYMBOLS * NSPS;
/// Minimum number of the 46 data symbols whose strongest tone matches the decoded frame.
const MIN_AGREE: usize = 30;
/// The same for a frame expected one frame time from an already decoded one: its time and
/// frequency are known, so far fewer chance candidates exist and the bar can be lower.
const MIN_AGREE_NEIGHBOUR: usize = 16;
const HOP: usize = NSPS / 4;
const TONE_HZ: f64 = SAMPLE_RATE as f64 / NSPS as f64;

/// One decoded frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameDecode {
    /// Frequency of tone 0, Hz.
    pub freq: f64,
    /// Start of the frame, seconds from the first sample.
    pub start: f64,
    /// Sync-correlation quality (fraction of the sync-symbol energy in the expected tone).
    pub sync: f64,
    pub atom: Atom,
    pub eom: bool,
}

/// One received transmission: consecutive frames on one frequency.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageDecode {
    pub freq: f64,
    pub start: f64,
    pub text: String,
    /// True if the last frame carried the end-of-message flag.
    pub complete: bool,
    pub frames: usize,
}

/// Power of the 384-sample DFT at `freq` over `x[start..start+NSPS]` (zero outside the buffer).
// [@ANCHOR: jtty_tone_power]
fn tone_power(x: &[f32], start: i64, freq: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * freq / SAMPLE_RATE as f64;
    let (sw, cw) = w.sin_cos();
    let (mut c, mut s) = (1.0f64, 0.0f64);
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for n in 0..NSPS as i64 {
        let i = start + n;
        if i >= 0 && (i as usize) < x.len() {
            let v = x[i as usize] as f64;
            re += v * c;
            im -= v * s;
        }
        let nc = c * cw - s * sw;
        s = s * cw + c * sw;
        c = nc;
    }
    re * re + im * im
}

/// The four tone powers of symbol `sym` of a frame starting at `start` with tone 0 at `f0`.
// [@ANCHOR: jtty_symbol_powers]
fn symbol_powers(x: &[f32], start: i64, f0: f64, sym: usize) -> [f64; 4] {
    let mut p = [0.0; 4];
    for (k, pk) in p.iter_mut().enumerate() {
        *pk = tone_power(x, start + (sym * NSPS) as i64, f0 + TONE_HZ * k as f64);
    }
    p
}

/// Sync quality of a frame hypothesis: sync-tone power over total power across the 13 symbols.
// [@ANCHOR: jtty_sync_quality]
fn sync_quality(x: &[f32], start: i64, f0: f64) -> f64 {
    let (mut good, mut all) = (0.0, 0.0);
    for (i, t) in SYNC.iter().enumerate() {
        let p = symbol_powers(x, start, f0, i);
        good += p[*t as usize];
        all += p.iter().sum::<f64>();
    }
    if all > 0.0 {
        good / all
    } else {
        0.0
    }
}

/// Tone emitted when the register is `reg` (10 bits, newest input in bit 0).
// [@ANCHOR: jtty_tone_for]
fn tone_for(reg: u32) -> usize {
    wire::tone_of_bits((reg & G0).count_ones() & 1, (reg & G1).count_ones() & 1) as usize
}

/// Soft tail-biting decode (wrap-around Viterbi, two laps) of the 46 data symbols; returns the
/// information words (46 bits) of the best end states, best first.
// [@ANCHOR: jtty_tbcc_decode]
pub fn tbcc_decode(metric: &[[f64; 4]; INFO_BITS], list: usize) -> Vec<u64> {
    const NS: usize = 512;
    let mut score = vec![0.0f64; NS];
    let mut back = vec![[0u8; NS]; 2 * INFO_BITS];
    for lap in 0..2 {
        for t in 0..INFO_BITS {
            let mut next = vec![f64::NEG_INFINITY; NS];
            for s in 0..NS {
                let u = (s & 1) as u32;
                let base = s >> 1;
                for x in 0..2usize {
                    let p = base | (x << 8);
                    let reg = ((p as u32) << 1) | u;
                    let m = score[p] + metric[t][tone_for(reg)];
                    if m > next[s] {
                        next[s] = m;
                        back[lap * INFO_BITS + t][s] = x as u8;
                    }
                }
            }
            score = next;
        }
    }
    let mut ends: Vec<usize> = (0..NS).collect();
    ends.sort_by(|a, b| score[*b].partial_cmp(&score[*a]).unwrap());
    ends.iter()
        .take(list)
        .map(|&end| {
            let (mut s, mut info) = (end, 0u64);
            for t in (0..INFO_BITS).rev() {
                info |= ((s & 1) as u64) << (INFO_BITS - 1 - t);
                let x = back[INFO_BITS + t][s] as usize;
                s = (s >> 1) | (x << 8);
            }
            info
        })
        .collect()
}

/// Try to decode one frame at a known `start` sample and tone-0 frequency `f0`.
// [@ANCHOR: jtty_decode_frame_at]
pub fn decode_frame_at(
    x: &[f32],
    start: i64,
    f0: f64,
    neighbour: bool,
) -> Option<(u64, Atom, bool)> {
    let (min_agree, list) = if neighbour {
        (MIN_AGREE_NEIGHBOUR, 40)
    } else {
        (MIN_AGREE, 6)
    };
    let mut metric = [[0.0f64; 4]; INFO_BITS];
    let mut raw = [[0.0f64; 4]; INFO_BITS];
    let mut mean = 0.0;
    for (t, r) in raw.iter_mut().enumerate() {
        *r = symbol_powers(x, start, f0, 13 + t);
        mean += r.iter().sum::<f64>();
    }
    mean = mean / (4 * INFO_BITS) as f64 + 1e-30;
    // Energy relative to the frame's mean tone energy: strong symbols count for more, which suits
    // fading channels better than a per-symbol normalisation.
    for (t, m) in metric.iter_mut().enumerate() {
        for k in 0..4 {
            m[k] = raw[t][k] / mean;
        }
    }
    for info in tbcc_decode(&metric, list) {
        let word = info >> 12;
        if wire::crc12(word) as u64 != info & 0xFFF {
            continue;
        }
        if let Some((atom, eom)) = decode_word(word) {
            let enc = wire::tbcc_encode(info);
            let agree = (0..INFO_BITS)
                .filter(|&t| {
                    (0..4).max_by(|a, b| metric[t][*a].partial_cmp(&metric[t][*b]).unwrap())
                        == Some(enc[t] as usize)
                })
                .count();
            // A CRC-12 alone lets about one noise candidate in 4000 through; a genuine frame
            // also agrees with the strongest received tone in most data symbols.
            if agree < min_agree {
                continue;
            }
            return Some((word, atom, eom));
        }
    }
    None
}

/// Coarse search: quarter-symbol steps in time, half-tone steps in frequency.
// [@ANCHOR: jtty_coarse_candidates]
fn coarse_candidates(x: &[f32], f_lo: f64, f_hi: f64) -> Vec<(i64, f64, f64)> {
    if x.len() < FRAME_SAMPLES {
        return Vec::new();
    }
    let nfft = 2 * NSPS;
    let bin_hz = SAMPLE_RATE as f64 / nfft as f64;
    let b_lo = (f_lo / bin_hz).floor() as usize;
    let b_hi = ((f_hi + 3.0 * TONE_HZ) / bin_hz).ceil() as usize + 1;
    let b_hi = b_hi.min(nfft / 2 - 1);
    let steps = (x.len() - NSPS) / HOP + 1;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(nfft);
    let mut pw = vec![vec![0.0f32; b_hi + 1]; steps];
    let mut buf = vec![Complex::new(0.0f32, 0.0); nfft];
    for (h, row) in pw.iter_mut().enumerate() {
        for (i, b) in buf.iter_mut().enumerate() {
            *b = Complex::new(if i < NSPS { x[h * HOP + i] } else { 0.0 }, 0.0);
        }
        fft.process(&mut buf);
        for (k, p) in row.iter_mut().enumerate() {
            *p = buf[k].norm_sqr();
        }
    }
    let last = steps.saturating_sub(4 * (FRAME_SYMBOLS - 1) + 1);
    let mut scores: Vec<(f64, usize, usize)> = Vec::new();
    let nb = b_hi.saturating_sub(6);
    let mut grid = vec![vec![0.0f64; nb.saturating_sub(b_lo) + 1]; last + 1];
    for h in 0..=last {
        for b in b_lo..nb.max(b_lo) {
            let (mut good, mut all) = (0.0f64, 0.0f64);
            for (i, t) in SYNC.iter().enumerate() {
                let row = &pw[h + 4 * i];
                good += row[b + 2 * *t as usize] as f64;
                all += (0..4).map(|k| row[b + 2 * k] as f64).sum::<f64>();
            }
            grid[h][b - b_lo] = if all > 0.0 { good / all } else { 0.0 };
        }
    }
    for h in 0..=last {
        for bi in 0..grid[h].len() {
            let v = grid[h][bi];
            if v < 0.33 {
                continue;
            }
            let mut peak = true;
            'n: for dh in -2i64..=2 {
                for db in -2i64..=2 {
                    let (hh, bb) = (h as i64 + dh, bi as i64 + db);
                    if (dh, db) != (0, 0)
                        && hh >= 0
                        && bb >= 0
                        && (hh as usize) < grid.len()
                        && (bb as usize) < grid[0].len()
                        && grid[hh as usize][bb as usize] > v
                    {
                        peak = false;
                        break 'n;
                    }
                }
            }
            if peak {
                scores.push((v, h, bi));
            }
        }
    }
    scores.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    scores
        .into_iter()
        .take(60)
        .map(|(v, h, bi)| ((h * HOP) as i64, (b_lo + bi) as f64 * bin_hz, v))
        .collect()
}

/// Refine a candidate in time and frequency by sync quality.
// [@ANCHOR: jtty_refine]
fn refine(
    x: &[f32],
    start: i64,
    f0: f64,
    dt: i64,
    tstep: i64,
    df: f64,
    fstep: f64,
) -> (i64, f64, f64) {
    let mut best = (start, f0, -1.0);
    let mut dti = -dt;
    while dti <= dt {
        let mut dfi = -df;
        while dfi <= df + 1e-9 {
            let q = sync_quality(x, start + dti, f0 + dfi);
            if q > best.2 {
                best = (start + dti, f0 + dfi, q);
            }
            dfi += fstep;
        }
        dti += tstep;
    }
    best
}

/// Decode every JTTY frame in `x` (12 kHz mono) whose tone 0 lies in `f_lo..=f_hi` Hz.
// [@ANCHOR: jtty_decode_frames]
pub fn decode_frames(x: &[f32], f_lo: f64, f_hi: f64) -> Vec<FrameDecode> {
    let mut found: Vec<FrameDecode> = Vec::new();
    let mut tried: Vec<(i64, f64)> = Vec::new();
    let mut queue: Vec<(i64, f64, bool)> = coarse_candidates(x, f_lo, f_hi)
        .into_iter()
        .map(|(s, f, _)| (s, f, false))
        .collect();
    queue.reverse();
    while let Some((start, f0, neighbour)) = queue.pop() {
        if found.iter().any(|d| {
            (d.start * SAMPLE_RATE as f64 - start as f64).abs() < 100.0 && (d.freq - f0).abs() < 6.0
        }) {
            continue;
        }
        if tried
            .iter()
            .any(|(s, f)| (s - start).abs() < 24 && (f - f0).abs() < 3.0)
        {
            continue;
        }
        tried.push((start, f0));
        let (s1, f1, _) = refine(x, start, f0, 48, 12, 8.0, 2.0);
        let (s2, f2, q) = refine(x, s1, f1, 12, 3, 2.0, 0.5);
        if let Some((_, atom, eom)) = decode_frame_at(x, s2, f2, neighbour) {
            if found.iter().any(|d| {
                (d.start * SAMPLE_RATE as f64 - s2 as f64).abs() < 100.0
                    && (d.freq - f2).abs() < 6.0
            }) {
                continue;
            }
            found.push(FrameDecode {
                freq: f2,
                start: s2 as f64 / SAMPLE_RATE as f64,
                sync: q,
                atom,
                eom,
            });
            // Neighbouring frames of the same transmission follow at exactly one frame time.
            for dir in [1i64, -1] {
                let next = s2 + dir * FRAME_SAMPLES as i64;
                if next >= 0 && (next as usize) + FRAME_SAMPLES <= x.len() {
                    queue.push((next, f2, true));
                }
            }
        }
    }
    found.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
    found
}

/// Group decoded frames into transmissions: same frequency (within 4 Hz), frames one frame time
/// apart, split after an end-of-message frame.
// [@ANCHOR: jtty_group_messages]
pub fn group_messages(frames: &[FrameDecode]) -> Vec<MessageDecode> {
    let ft = FRAME_SAMPLES as f64 / SAMPLE_RATE as f64;
    let mut chains: Vec<Vec<&FrameDecode>> = Vec::new();
    let mut sorted: Vec<&FrameDecode> = frames.iter().collect();
    sorted.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
    for f in sorted {
        let slot = chains.iter_mut().find(|c| {
            let l = c.last().unwrap();
            !l.eom && (l.freq - f.freq).abs() < 8.0 && (f.start - l.start - ft).abs() < 0.02
        });
        match slot {
            Some(c) => c.push(f),
            None => chains.push(vec![f]),
        }
    }
    let mut out: Vec<MessageDecode> = chains
        .iter()
        .map(|c| {
            let atoms: Vec<Atom> = c.iter().map(|f| f.atom.clone()).collect();
            MessageDecode {
                freq: c[0].freq,
                start: c[0].start,
                text: render_message(&atoms),
                complete: c.last().unwrap().eom,
                frames: c.len(),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap()
            .then(a.freq.partial_cmp(&b.freq).unwrap())
    });
    out
}

/// Decode all transmissions in `x`: frames grouped into messages.
// [@ANCHOR: jtty_decode]
pub fn decode(x: &[f32], f_lo: f64, f_hi: f64) -> Vec<MessageDecode> {
    group_messages(&decode_frames(x, f_lo, f_hi))
}
