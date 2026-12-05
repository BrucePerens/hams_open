// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mercury's tone patterns (spec section 7): the NAV classes, the directed HAIL suffix, the session-bound ACK and BREAK lists and the
//! session seed, plus a detector for a 16 symbol pattern. Written from `docs/references/MERCURY_PROTOCOL_SPEC.md` and
//! `docs/references/MERCURY_SPEC_PATTERNS.md`.

#![allow(dead_code)]

use crate::mercury::mfsk::*;

/// Number of NAV duration classes.
pub const NAV_CLASSES: usize = 12;
/// Symbols in an ACK, BREAK or NAV pattern.
pub const PATTERN_SYMS: usize = 16;
const NAV_MS: [u32; NAV_CLASSES] = [
    2000, 2574, 3313, 4264, 5487, 7062, 9089, 11698, 15055, 19376, 24937, 32094,
];

/// The twelve NAV lists (8 tones each), from the data file.
// [@ANCHOR: mercury_patterns_nav_tones]
pub fn nav_tones() -> Vec<[usize; 8]> {
    include_str!("data/mercury_nav_tones.txt")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let v: Vec<usize> = l.split_whitespace().map(|x| x.parse().unwrap()).collect();
            v.try_into().unwrap()
        })
        .collect()
}

/// How long a keydown the NAV class covers, in ms (classes past the last give the last).
// [@ANCHOR: mercury_patterns_nav_class_ms]
pub fn nav_class_ms(k: usize) -> u32 {
    NAV_MS[k.min(NAV_CLASSES - 1)]
}

/// The smallest class that covers `ms` (the longest if none does).
// [@ANCHOR: mercury_patterns_nav_class_for_ms]
pub fn nav_class_for_ms(ms: u32) -> usize {
    NAV_MS
        .iter()
        .position(|&c| ms <= c)
        .unwrap_or(NAV_CLASSES - 1)
}

/// The 20 tones of a directed HAIL: the 16 of the global HAIL, then 4 from the FNV-1a hash of the upper-cased callsign.
// [@ANCHOR: mercury_patterns_hail_directed]
pub fn hail_directed_tones(call: &str) -> [usize; 20] {
    let mut h: u32 = 2_166_136_261;
    for b in call.bytes() {
        h ^= b.to_ascii_uppercase() as u32;
        h = h.wrapping_mul(16_777_619);
    }
    let mut out = [0usize; 20];
    for (s, o) in out.iter_mut().enumerate() {
        let base = if s < 16 {
            HAIL_TONES[s % 8]
        } else {
            ((h >> ((s - 16) * 5)) & 0x1F) as usize % TONES
        };
        *o = (base + s * HOP) % TONES;
    }
    out
}

/// The burst of a directed HAIL for a callsign.
// [@ANCHOR: mercury_patterns_hail_directed_burst]
pub fn hail_directed_burst(call: &str) -> Vec<i16> {
    tone_burst(&hail_directed_tones(call))
}

/// A tone burst from explicit per-symbol tones.
// [@ANCHOR: mercury_patterns_tone_burst]
pub fn tone_burst(tones: &[usize]) -> Vec<i16> {
    pattern_from_tones(&FLOOR, tones)
}

// [@ANCHOR: mercury_patterns_splitmix64]
fn splitmix64(x: &mut u64) -> u64 {
    *x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The 16 symbol tone sequence of an 8 tone list.
// [@ANCHOR: mercury_patterns_expand]
pub fn expand(list: &[usize; 8]) -> Vec<usize> {
    (0..PATTERN_SYMS).map(|p| pattern_tone(list, p)).collect()
}

/// Most symbols on which two sequences agree at any time shift and any tone shift up to `dmax` (`skip0`: not at zero shift of both).
// [@ANCHOR: mercury_patterns_xmatch]
pub fn xmatch(a: &[usize], b: &[usize], dmax: i32, skip0: bool) -> usize {
    let (na, nb) = (a.len() as i32, b.len() as i32);
    let mut best = 0;
    for tau in -(nb - 1)..na {
        for d in -dmax..=dmax {
            if skip0 && tau == 0 && d == 0 {
                continue;
            }
            let mut c = 0;
            for (i, &ai) in a.iter().enumerate() {
                let j = i as i32 - tau;
                if j < 0 || j >= nb {
                    continue;
                }
                let t = b[j as usize] as i32 + d;
                if (0..TONES as i32).contains(&t) && ai as i32 == t {
                    c += 1;
                }
            }
            best = best.max(c);
        }
    }
    best
}

/// The session-bound ACK and BREAK lists for a 32 bit key, or `None` for key 0 or when the search finds no pair (then the global
/// lists apply). A seeded search for two lists of 8 distinct tones whose hop-expanded sequences agree with every fixed pattern, the
/// NAV classes and each other in at most 3 symbols (NAV: 4) at any shift up to 4 tones.
// [@ANCHOR: mercury_patterns_session]
pub fn session_patterns(key: u32) -> Option<([usize; 8], [usize; 8])> {
    if key == 0 {
        return None;
    }
    let fixed: Vec<Vec<usize>> = {
        let mut v = vec![
            expand(&ACK_TONES),
            expand(&BREAK_TONES),
            expand(&HAIL_TONES),
        ];
        v.push((0..PATTERN_SYMS).map(|i| [4, 20, 12, 28][i % 4]).collect());
        v.push((0..PATTERN_SYMS).map(|i| [12, 28, 20, 4][i % 4]).collect());
        v
    };
    let nav: Vec<Vec<usize>> = nav_tones().iter().map(expand).collect();
    let mut st: u64 = 0x6D65_7263_7572_793A ^ key as u64;
    let mut found: Vec<([usize; 8], Vec<usize>)> = Vec::new();
    for _ in 0..20_000 {
        if found.len() == 2 {
            break;
        }
        let mut pool: Vec<usize> = (0..32).collect();
        let mut cand = [0usize; 8];
        for i in 0..8 {
            let j = i + (splitmix64(&mut st) % (32 - i as u64)) as usize;
            pool.swap(i, j);
            cand[i] = pool[i];
        }
        let e = expand(&cand);
        let ok = xmatch(&e, &e, 4, true) <= 3
            && fixed.iter().all(|r| xmatch(&e, r, 4, false) <= 3)
            && nav.iter().all(|r| xmatch(&e, r, 4, false) <= 4)
            && (found.is_empty() || xmatch(&e, &found[0].1, 4, false) <= 3);
        if ok {
            found.push((cand, e));
        }
    }
    (found.len() == 2).then(|| (found[0].0, found[1].0))
}

/// The 16 bit session seed both ends XOR into the frame check: CRC-16 of session id, nonce (little-endian), carousel piece size
/// byte, the upper-cased caller, `/`, the upper-cased callee; 0x5A5A if that is 0.
// [@ANCHOR: mercury_patterns_session_seed]
pub fn session_seed(session: u8, nonce: u16, piece_size: u8, caller: &str, callee: &str) -> u16 {
    let mut b = vec![session, nonce as u8, (nonce >> 8) as u8, piece_size];
    b.extend(caller.bytes().map(|c| c.to_ascii_uppercase()));
    b.push(b'/');
    b.extend(callee.bytes().map(|c| c.to_ascii_uppercase()));
    match crc16(&b) {
        0 => 0x5A5A,
        s => s,
    }
}

/// Counts the symbols of a 16 symbol window at `start` whose strongest tone is the one expected, allowing the whole pattern to sit
/// `shift` tones off (positive: expected tone + shift).
// [@ANCHOR: mercury_patterns_window_score]
fn window_score(g: &'static Geom, x: &[f64], start: usize, tones: &[usize], shift: i32) -> usize {
    let mut n = 0;
    for (s, &t) in tones.iter().enumerate() {
        let q = start + s * g.sym() + g.guard();
        if q + g.nfft > x.len() {
            return 0;
        }
        let mut best = (-1.0f64, 0usize);
        for m in 0..TONES {
            let (re, im) = corr_at(g, x, q, m);
            let e = re * re + im * im;
            if e > best.0 {
                best = (e, m);
            }
        }
        if best.1 as i32 == t as i32 + shift {
            n += 1;
        }
    }
    n
}

/// Best score of a pattern list in `samples` over all start positions (step 16) and +-2 tones of dial offset, with where it was
/// found. Detection is a score of 8 (ACK, BREAK, HAIL) or 9 (NAV) of 16.
// [@ANCHOR: mercury_patterns_detect]
pub fn detect(samples: &[i16], list: &[usize; 8]) -> (usize, usize) {
    detect_in(&FLOOR, samples, list)
}

/// `detect` for patterns in geometry `g` (the session floor's).
// [@ANCHOR: mercury_patterns_detect_in]
pub fn detect_in(g: &'static Geom, samples: &[i16], list: &[usize; 8]) -> (usize, usize) {
    let x = bandpass_f64(g, samples);
    let tones = expand(list);
    let mut best = (0, 0);
    let mut start = 0;
    while start + PATTERN_SYMS * g.sym() <= x.len() {
        for shift in -2..=2 {
            let s = window_score(g, &x, start, &tones, shift);
            if s > best.0 {
                best = (s, start);
            }
        }
        start += 16;
    }
    best
}

#[cfg(test)]
#[path = "patterns_tests.rs"]
mod tests;
