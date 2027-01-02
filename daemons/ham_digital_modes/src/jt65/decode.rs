// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT65 decoder: Reed-Solomon error and erasure decoding, message unpacking, and a receiver that finds frames in audio
//! (docs/references/JT65_SPEC.md sections 2, 3 and 6). Own implementation; WSJT-X is a test oracle only.
//!
//! The receiver is hard decision: the strongest of the 64 tones for each data symbol, the least certain symbols erased. It reaches
//! about -23 dB (in 2500 Hz; measured 7 of 8 frames at -23, 3 of 8 at -24); WSJT-X's soft-decision decoder goes a few dB lower.

use super::compound;
use super::{
    gf_mul, interleave_inverse_for_decode, log_of, mul_alpha_power, BAUD, EXP, NBASE, NGBASE,
    SYNC_PATTERN,
};
use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;
use std::f64::consts::TAU;

fn gf_inv(a: u8) -> u8 {
    EXP[(63 - log_of(a)) % 63]
}

// [@ANCHOR: ham_digital_modes:jt65_gf_div]
fn gf_div(a: u8, b: u8) -> u8 {
    if a == 0 {
        0
    } else {
        gf_mul(a, gf_inv(b))
    }
}

// [@ANCHOR: ham_digital_modes:jt65_poly_mul]
fn poly_mul(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; a.len() + b.len() - 1];
    for (i, &x) in a.iter().enumerate() {
        for (j, &y) in b.iter().enumerate() {
            out[i + j] ^= gf_mul(x, y);
        }
    }
    out
}

fn poly_eval(p: &[u8], x: u8) -> u8 {
    p.iter().rev().fold(0u8, |acc, &c| gf_mul(acc, x) ^ c)
}

// [@ANCHOR: ham_digital_modes:jt65_syndromes]
fn syndromes(word: &[u8; 63]) -> [u8; 51] {
    let mut s = [0u8; 51];
    for (i, si) in s.iter_mut().enumerate() {
        for (j, &r) in word.iter().enumerate() {
            *si ^= mul_alpha_power(r, ((3 + i) * j) % 63);
        }
    }
    s
}

/// Berlekamp-Massey: the shortest connection polynomial (lowest power first) that generates the sequence.
// [@ANCHOR: ham_digital_modes:jt65_berlekamp_massey]
fn berlekamp_massey(t: &[u8]) -> Vec<u8> {
    let mut c = vec![1u8];
    let mut b = vec![1u8];
    let (mut l, mut m, mut bb) = (0usize, 1usize, 1u8);
    for n in 0..t.len() {
        let mut d = t[n];
        for i in 1..=l.min(c.len() - 1) {
            d ^= gf_mul(c[i], t[n - i]);
        }
        if d == 0 {
            m += 1;
            continue;
        }
        let factor = gf_div(d, bb);
        let mut next = c.clone();
        if next.len() < b.len() + m {
            next.resize(b.len() + m, 0);
        }
        for (i, &bi) in b.iter().enumerate() {
            next[i + m] ^= gf_mul(factor, bi);
        }
        if 2 * l <= n {
            b = c;
            l = n + 1 - l;
            bb = d;
            m = 1;
        } else {
            m += 1;
        }
        c = next;
    }
    c
}

/// Reed-Solomon decode of a received word in transmission order (`word[j]` is the coefficient of x^j), with the positions known to be
/// unreliable given as erasures. Returns the corrected word and the number of symbols that were wrong and not erased, or `None` when
/// the word cannot be corrected (more than 51 erasures plus twice the errors).
// [@ANCHOR: jt65_rs_decode]
pub fn rs_decode(word: &[u8; 63], erasures: &[usize]) -> Option<([u8; 63], usize)> {
    if erasures.len() > 51 || erasures.iter().any(|&e| e >= 63) {
        return None;
    }
    let s = syndromes(word);
    if s.iter().all(|&x| x == 0) {
        return Some((*word, 0));
    }
    let mut gamma = vec![1u8];
    for &e in erasures {
        gamma = poly_mul(&gamma, &[1, EXP[e]]);
    }
    let rho = erasures.len();
    let mut t = poly_mul(&s, &gamma);
    t.truncate(51);
    t.resize(51, 0);
    let sigma = berlekamp_massey(&t[rho..]);
    let mut psi = poly_mul(&sigma, &gamma);
    while psi.len() > 1 && *psi.last().unwrap() == 0 {
        psi.pop();
    }
    let degree = psi.len() - 1;
    let mut omega = poly_mul(&s, &psi);
    omega.truncate(51);
    let mut roots = Vec::new();
    for j in 0..63 {
        if poly_eval(&psi, EXP[(63 - j) % 63]) == 0 {
            roots.push(j);
        }
    }
    if roots.len() != degree || degree > 51 {
        return None;
    }
    // derivative of psi: odd-power terms
    let dpsi: Vec<u8> = (1..psi.len())
        .map(|i| if i % 2 == 1 { psi[i] } else { 0 })
        .collect();
    let mut out = *word;
    for &j in &roots {
        let xinv = EXP[(63 - j) % 63];
        let den = poly_eval(&dpsi, xinv);
        if den == 0 {
            return None;
        }
        let num = poly_eval(&omega, xinv);
        // e = X^(1-b) * omega(X^-1) / psi'(X^-1), b = 3 so X^-2
        let value = mul_alpha_power(gf_div(num, den), (63 * 2 - 2 * j) % 63);
        out[j] ^= value;
    }
    if syndromes(&out).iter().any(|&x| x != 0) {
        return None;
    }
    let errors = roots.iter().filter(|j| !erasures.contains(j)).count();
    Some((out, errors))
}

// [@ANCHOR: ham_digital_modes:jt65_call_char]
fn call_char(v: u32) -> char {
    match v {
        0..=9 => (b'0' + v as u8) as char,
        10..=35 => (b'A' + (v - 10) as u8) as char,
        _ => ' ',
    }
}

/// The callsign (or CQ, QRZ, DE) a 28-bit number stands for; `None` for the values this implementation does not unpack.
// [@ANCHOR: ham_digital_modes:jt65_unpack_call]
fn unpack_call(n: u32) -> Option<String> {
    if n >= NBASE {
        return match n - NBASE {
            1 => Some("CQ".into()),
            2 => Some("QRZ".into()),
            k @ 3..=1002 => Some(format!("CQ {:03}", k - 3)),
            _ if n == 267_796_945 => Some("DE".into()),
            _ => None,
        };
    }
    let mut n = n;
    let mut c = [' '; 6];
    for i in (3..6).rev() {
        let v = n % 27;
        c[i] = if v == 26 {
            ' '
        } else {
            (b'A' + v as u8) as char
        };
        n /= 27;
    }
    c[2] = call_char(n % 10);
    n /= 10;
    c[1] = call_char(n % 36);
    n /= 36;
    c[0] = call_char(n);
    let call: String = c.iter().collect::<String>().trim().to_string();
    // the two callsign prefixes packed under another name
    Some(if let Some(rest) = call.strip_prefix("3D0") {
        format!("3DA0{rest}")
    } else if call.starts_with('Q')
        && call.as_bytes().get(1).is_some_and(u8::is_ascii_uppercase)
        && call.as_bytes().get(2).is_some_and(u8::is_ascii_digit)
    {
        format!("3X{}", &call[1..])
    } else {
        call
    })
}

fn grid_letter(v: u32) -> char {
    (b'A' + v as u8) as char
}

/// The grid or report field a 16-bit number stands for.
// [@ANCHOR: ham_digital_modes:jt65_unpack_grid]
fn unpack_grid(ng: u32) -> Option<String> {
    if ng < NGBASE {
        let m = 179 - ng / 180;
        let (a, c) = (m / 10, m % 10);
        let (b, d) = ((ng % 180) / 10, (ng % 180) % 10);
        if a > 17 || b > 17 {
            return None;
        }
        let g = format!("{}{}{}{}", grid_letter(a), grid_letter(b), c, d);
        let n = (c * 10 + d) as i32 - 50;
        return Some(match (a, b) {
            (10, 0) => format!("{:+03}", n),
            (11, 0) => format!("R{:+03}", n),
            _ => g,
        });
    }
    match ng - NGBASE - 1 {
        0 => Some(String::new()),
        n @ 1..=30 => Some(format!("-{n:02}")),
        n @ 31..=60 => Some(format!("R-{:02}", n - 30)),
        61 => Some("RO".into()),
        62 => Some("RRR".into()),
        63 => Some("73".into()),
        _ => None,
    }
}

const TEXT_CHARS: &[u8; 42] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ +-./?";

/// The message text for 12 message symbols; `None` for a field value that stands for nothing.
// [@ANCHOR: jt65_unpack_message]
pub fn unpack_message(symbols: &[u8; 12]) -> Option<String> {
    let s: Vec<u32> = symbols.iter().map(|&v| u32::from(v & 63)).collect();
    let nc1 = (s[0] << 22) + (s[1] << 16) + (s[2] << 10) + (s[3] << 4) + (s[4] >> 2);
    let nc2 =
        ((s[4] & 3) << 26) + (s[5] << 20) + (s[6] << 14) + (s[7] << 8) + (s[8] << 2) + (s[9] >> 4);
    let ng = ((s[9] & 15) << 12) + (s[10] << 6) + s[11];
    let mut msg = if ng >= 32768 {
        let nc3 = (ng & 32767)
            + if nc1 & 1 == 1 { 32768 } else { 0 }
            + if nc2 & 1 == 1 { 65536 } else { 0 };
        let (mut a, mut b, mut c) = (nc1 >> 1, nc2 >> 1, nc3);
        if a >= 42u32.pow(5) || b >= 42u32.pow(5) || c >= 42u32.pow(3) {
            return None;
        }
        let mut text = [' '; 13];
        for i in (0..5).rev() {
            text[i] = TEXT_CHARS[(a % 42) as usize] as char;
            a /= 42;
        }
        for i in (5..10).rev() {
            text[i] = TEXT_CHARS[(b % 42) as usize] as char;
            b /= 42;
        }
        for i in (10..13).rev() {
            text[i] = TEXT_CHARS[(c % 42) as usize] as char;
            c /= 42;
        }
        return Some(text.iter().collect::<String>().trim_end().to_string());
    } else {
        let mut c2 = unpack_call(nc2)?;
        let (c1, grid) = if let Some((lead, ext)) = compound::read_lead(nc1) {
            c2 = compound::join(&c2, &ext)?;
            (lead.to_string(), unpack_grid(ng)?)
        } else if let Some((k, on_second)) = compound::read_grid_field(ng) {
            let mut c1 = unpack_call(nc1)?;
            let call = if on_second { &mut c2 } else { &mut c1 };
            *call = compound::join(call, &compound::Ext::Table(k))?;
            (c1, String::new())
        } else {
            (unpack_call(nc1)?, unpack_grid(ng)?)
        };
        [c1, c2, grid]
            .iter()
            .filter(|p| !p.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    };
    if msg.starts_with("CQ9DX ") {
        msg = format!("CQ DX{}", &msg[5..]);
    }
    let b = msg.as_bytes();
    if b.len() > 4
        && &b[..2] == b"E9"
        && b[2].is_ascii_uppercase()
        && b[3].is_ascii_uppercase()
        && b[4] == b' '
    {
        msg = format!("CQ {}", &msg[2..]);
    }
    if msg.starts_with("CQ 00") && msg.as_bytes().get(5).is_some_and(u8::is_ascii_digit) {
        msg = format!("CQ {}", &msg[5..]);
    }
    Some(msg)
}

/// One decoded transmission.
// [@ANCHOR: jt65_decoded]
#[derive(Debug, Clone)]
pub struct Decoded {
    /// The message, with ` OOO` appended when the flag was sent.
    pub text: String,
    /// Frequency of the sync tone (tone 0) in Hz.
    pub frequency_hz: f64,
    /// Start of the first symbol, seconds from the start of the audio.
    pub start_s: f64,
    /// Sync strength: mean sync-tone energy over mean energy at the same frequency during data symbols.
    pub sync_ratio: f64,
    /// Symbols the Reed-Solomon decoder corrected that were not erased.
    pub errors: usize,
    /// Symbols that were erased as least reliable.
    pub erasures: usize,
}

/// Energy at frequency `f` of `len` samples from `start`: the squared magnitude of the correlation with a complex exponential.
// [@ANCHOR: ham_digital_modes:jt65_tone_energy]
fn tone_energy(x: &[f32], start: usize, len: usize, f: f64, fs: f64) -> f64 {
    let w = TAU * f / fs;
    let (sn, cs) = w.sin_cos();
    let (mut re, mut im) = (1.0f64, 0.0f64);
    let (mut a, mut b) = (0.0f64, 0.0f64);
    for &v in &x[start..start + len] {
        let v = f64::from(v);
        a += v * re;
        b += v * im;
        let nre = re * cs + im * sn;
        im = im * cs - re * sn;
        re = nre;
    }
    a * a + b * b
}

/// Frame offsets and frequencies of candidate transmissions: (sync strength, first-symbol sample, sync tone Hz, flag).
// [@ANCHOR: ham_digital_modes:jt65_find_candidates]
fn find_candidates(
    x: &[f32],
    fs: f64,
    f_lo: f64,
    f_hi: f64,
    t_max: f64,
) -> Vec<(f64, f64, f64, bool)> {
    let sps = fs / BAUD;
    let step = sps / 4.0;
    let win = sps as usize;
    let nfft = 16384usize;
    let df = fs / nfft as f64;
    let b_lo = (f_lo / df).floor() as usize;
    let b_hi = ((f_hi / df).ceil() as usize).min(nfft / 2 - 1);
    if b_hi <= b_lo {
        return Vec::new();
    }
    let nb = b_hi - b_lo + 1;
    // spectra at every quarter symbol
    let mut starts = Vec::new();
    let mut q = 0usize;
    while ((q as f64 * step) as usize) + win <= x.len() {
        starts.push((q as f64 * step) as usize);
        q += 1;
    }
    let need = 4 * 125 + 1;
    let q_first_max = ((t_max * fs / step) as usize).min(starts.len().saturating_sub(need));
    if starts.len() < need {
        return Vec::new();
    }
    let fft = FftPlanner::<f32>::new().plan_fft_forward(nfft);
    let mut energy = vec![0f32; starts.len() * nb];
    let mut buf = vec![Complex32::new(0.0, 0.0); nfft];
    for (qi, &s) in starts.iter().enumerate() {
        for (i, c) in buf.iter_mut().enumerate() {
            *c = Complex32::new(if i < win { x[s + i] } else { 0.0 }, 0.0);
        }
        fft.process(&mut buf);
        for b in 0..nb {
            energy[qi * nb + b] = buf[b_lo + b].norm_sqr();
        }
    }
    let mut peaks: Vec<(f64, usize, usize, bool)> = Vec::new();
    for q0 in 0..=q_first_max {
        for b in 0..nb {
            let (mut s1, mut s0) = (0f64, 0f64);
            for (j, &p) in SYNC_PATTERN.iter().enumerate() {
                let e = f64::from(energy[(q0 + 4 * j) * nb + b]);
                if p == 1 {
                    s1 += e;
                } else {
                    s0 += e;
                }
            }
            let (ra, rb) = (s1 / s0.max(1e-30), s0 / s1.max(1e-30));
            let (r, flag) = if ra >= rb { (ra, false) } else { (rb, true) };
            if r > 1.8 {
                peaks.push((r, q0, b, flag));
            }
        }
    }
    peaks.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let mut chosen: Vec<(f64, f64, f64, bool)> = Vec::new();
    for (r, q0, b, flag) in peaks {
        let f = (b_lo + b) as f64 * df;
        if chosen.iter().any(|c| (c.2 - f).abs() < 3.0) {
            continue;
        }
        chosen.push((r, q0 as f64 * step, f, flag));
        if chosen.len() >= 12 {
            break;
        }
    }
    chosen
}

/// Decode every JT65 transmission found in `samples` (sample rate `fs`, tone spacing `mult` times the baud rate: 1, 2 or 4 for sub-modes
/// A, B, C) whose sync tone lies between `f_lo` and `f_hi` Hz and whose first symbol starts within `t_max` seconds of the start.
// [@ANCHOR: jt65_decode_audio]
pub fn decode_audio(
    samples: &[f32],
    fs: f64,
    mult: f64,
    f_lo: f64,
    f_hi: f64,
    t_max: f64,
) -> Vec<Decoded> {
    let sps = fs / BAUD;
    let win = sps as usize;
    let mut found: Vec<Decoded> = Vec::new();
    for (ratio, t_coarse, f_coarse, flag) in find_candidates(samples, fs, f_lo, f_hi, t_max) {
        let sync_places: Vec<usize> = (0..126)
            .filter(|&j| (SYNC_PATTERN[j] == 1) != flag)
            .collect();
        let data_places: Vec<usize> = (0..126)
            .filter(|&j| (SYNC_PATTERN[j] == 1) == flag)
            .collect();
        // refine time and frequency on the sync symbols
        let mut best = (-1.0f64, t_coarse, f_coarse);
        for ti in -4..=4 {
            let t0 = t_coarse + ti as f64 * sps / 16.0;
            if t0 < 0.0 {
                continue;
            }
            for fi in -4..=4 {
                let f0 = f_coarse + fi as f64 * 0.3;
                let mut sum = 0.0;
                let mut ok = true;
                for &j in &sync_places {
                    let s = (t0 + j as f64 * sps).round() as usize;
                    if s + win > samples.len() {
                        ok = false;
                        break;
                    }
                    sum += tone_energy(samples, s, win, f0, fs);
                }
                if ok && sum > best.0 {
                    best = (sum, t0, f0);
                }
            }
        }
        let (_, t0, f0) = best;
        if best.0 < 0.0 {
            continue;
        }
        // 64 tone energies for each of the 63 data symbols
        let mut hard = [0u8; 63];
        let mut doubt = Vec::with_capacity(63);
        let mut complete = true;
        for (k, &j) in data_places.iter().enumerate() {
            let s = (t0 + j as f64 * sps).round() as usize;
            if s + win > samples.len() {
                complete = false;
                break;
            }
            let (mut top, mut second, mut arg) = (0.0f64, 0.0f64, 0u8);
            for tone in 2..=65u8 {
                let e = tone_energy(samples, s, win, f0 + f64::from(tone) * BAUD * mult, fs);
                if e > top {
                    second = top;
                    top = e;
                    arg = tone - 2;
                } else if e > second {
                    second = e;
                }
            }
            hard[k] = arg ^ (arg >> 1) ^ (arg >> 2) ^ (arg >> 3) ^ (arg >> 4) ^ (arg >> 5);
            doubt.push((top / second.max(1e-30), k));
        }
        if !complete {
            continue;
        }
        // A strong signal's leakage makes a candidate whose symbols are mostly one value; a real word never repeats a value that often
        // (minimum distance 52 and the all-ones word is in the code, so any value occurs at most 11 times), yet it can land inside a code word's decoding radius.
        let mut counts = [0usize; 64];
        for &h in &hard {
            counts[h as usize] += 1;
        }
        if counts.iter().any(|&c| c > 13) {
            continue;
        }
        let word = interleave_inverse_for_decode(&hard);
        doubt.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        // the interleaver moves positions: erase by the received word's index
        let order: Vec<usize> = {
            let mut pos_map = [0usize; 63];
            for i in 0..7 {
                for jx in 0..9 {
                    pos_map[jx + 9 * i] = i + 7 * jx;
                }
            }
            doubt.iter().map(|&(_, k)| pos_map[k]).collect()
        };
        for erased in [0usize, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40] {
            if let Some((fixed, errors)) = rs_decode(&word, &order[..erased]) {
                let mut m = [0u8; 12];
                m.copy_from_slice(&fixed[51..]);
                if let Some(mut text) = unpack_message(&m) {
                    if flag {
                        text.push_str(" OOO");
                    }
                    if !found.iter().any(|d| d.text == text) {
                        found.push(Decoded {
                            text,
                            frequency_hz: f0,
                            start_s: t0 / fs,
                            sync_ratio: ratio,
                            errors,
                            erasures: erased,
                        });
                    }
                }
                break;
            }
        }
    }
    found
}
