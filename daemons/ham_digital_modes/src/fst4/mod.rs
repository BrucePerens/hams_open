// SPDX-License-Identifier: AGPL-3.0-or-later
//! FST4 and FST4W: slow four-tone GFSK modes with LDPC(240,101) and LDPC(240,74) codes
//! (docs/references/FST4_SPEC.md). Own implementation written from that spec; WSJT-X's code is read for the spec and
//! used only as a test oracle (`tools/fst4_oracle`), never copied.
//!
//! This file is the transmit side: message to 160 tones, and the tones to audio. `ldpc` has the code.

pub mod ldpc;
pub mod rx;
pub mod tables;

use crate::ftx::message::{grid_index, grid_text, pack_call28, unpack_call28};
use crate::ftx::pack77;

/// Channel symbols per transmission: 40 sync and 120 data.
pub const CHANNEL_SYMBOLS: usize = 160;
/// Data symbols (two code word bits each).
pub const DATA_SYMBOLS: usize = 120;
/// Code word length of both codes.
pub const CODEWORD_BITS: usize = 240;
/// Audio sample rate the symbol lengths are defined for.
pub const SAMPLE_RATE: u32 = 12_000;

/// The two sync words, each sent as 8 symbols: `S1` at symbols 0, 76 and 152, `S2` at 38 and 114.
pub(crate) const SYNC1: [u8; 8] = [0, 1, 3, 2, 1, 0, 2, 3];
pub(crate) const SYNC2: [u8; 8] = [2, 3, 1, 0, 3, 2, 0, 1];
/// First symbol (0-based) of each of the five sync words and which word it is.
pub(crate) const SYNC_AT: [(usize, &[u8; 8]); 5] = [
    (0, &SYNC1),
    (38, &SYNC2),
    (76, &SYNC1),
    (114, &SYNC2),
    (152, &SYNC1),
];
/// Gray map from two code word bits (as a number) to the tone.
pub(crate) const GRAY: [u8; 4] = [0, 1, 3, 2];

/// Samples per symbol at 12 kHz for a T/R period in seconds (15, 30, 60, 120, 300, 900 or 1800), else `None`.
// [@ANCHOR: fst4_symbol_samples]
pub fn symbol_samples(period_s: u32) -> Option<usize> {
    Some(match period_s {
        15 => 720,
        30 => 1680,
        60 => 3888,
        120 => 8200,
        300 => 21504,
        900 => 66560,
        1800 => 134400,
        _ => return None,
    })
}

/// The 160 channel tones for a 240-bit code word: sync words and 120 Gray-coded data symbols in the frame layout.
// [@ANCHOR: fst4_tones_from_codeword]
pub fn tones_from_codeword(cw: &[u8; CODEWORD_BITS]) -> [u8; CHANNEL_SYMBOLS] {
    let mut t = [0u8; CHANNEL_SYMBOLS];
    let mut data = cw
        .chunks(2)
        .map(|b| GRAY[(2 * (b[0] & 1) + (b[1] & 1)) as usize]);
    let mut i = 0;
    while i < CHANNEL_SYMBOLS {
        if let Some((_, w)) = SYNC_AT.iter().find(|(s, _)| *s == i) {
            t[i..i + 8].copy_from_slice(&w[..]);
            i += 8;
        } else {
            t[i] = data.next().expect("120 data symbols");
            i += 1;
        }
    }
    t
}

/// The 160 FST4 channel tones for 77 message bits.
// [@ANCHOR: fst4_tones_from_bits]
pub fn tones_from_bits(msg: &[u8; 77]) -> [u8; CHANNEL_SYMBOLS] {
    tones_from_codeword(&ldpc::encode101(msg))
}

/// The 160 FST4 channel tones for message text (any FT8-style 77-bit message), or `None` if it cannot be packed.
// [@ANCHOR: fst4_tones]
pub fn tones(text: &str) -> Option<[u8; CHANNEL_SYMBOLS]> {
    Some(tones_from_bits(&pack77(text)?))
}

/// The 50 bits of an FST4W message `CALL GRID DBM` (a standard call, a four-character grid, a power WSPR can send:
/// 0, 3, 7, 10, ... 60 dBm), or `None`.
// [@ANCHOR: fst4_pack_wspr]
pub fn pack_wspr(text: &str) -> Option<[u8; 50]> {
    let w: Vec<&str> = text.split_whitespace().collect();
    if w.len() != 3 {
        return None;
    }
    let n28 = pack_call28(w[0])?;
    // A standard call is a call, not one of the tokens (CQ, DE, QRZ) or a hash.
    unpack_call28(n28).filter(|c| c == w[0])?;
    let grid = grid_index(w[1])?;
    if w[2].starts_with('0') && w[2].len() > 1 {
        return None;
    }
    let dbm: u32 = w[2].parse().ok().filter(|&d| d <= 60)?;
    let idbm = (0.3 * dbm as f64).round() as u32;
    if (idbm as f64 * 10.0 / 3.0).round() as u32 != dbm {
        return None;
    }
    let mut bits = [0u8; 50];
    for (i, b) in bits.iter_mut().enumerate().take(28) {
        *b = ((n28 >> (27 - i)) & 1) as u8;
    }
    for i in 0..15 {
        bits[28 + i] = ((grid >> (14 - i)) & 1) as u8;
    }
    for i in 0..5 {
        bits[43 + i] = ((idbm >> (4 - i)) & 1) as u8;
    }
    Some(bits)
}

/// The text of 50 FST4W message bits (`CALL GRID DBM`), or `None` if they are not a type 1 message.
// [@ANCHOR: fst4_unpack_wspr]
pub fn unpack_wspr(bits: &[u8; 50]) -> Option<String> {
    let field = |from: usize, len: usize| {
        bits[from..from + len]
            .iter()
            .fold(0u32, |a, &b| (a << 1) | b as u32)
    };
    let (n28, grid, idbm) = (field(0, 28), field(28, 15), field(43, 5));
    if bits[48] != 0 || bits[49] != 0 || grid >= 32_400 || idbm > 18 {
        return None;
    }
    let call = unpack_call28(n28).filter(|c| pack_call28(c) == Some(n28))?;
    Some(format!(
        "{} {} {}",
        call,
        grid_text(grid),
        (idbm as f64 * 10.0 / 3.0).round() as u32
    ))
}

/// The 160 FST4W channel tones for 50 message bits.
// [@ANCHOR: fst4_tones_wspr_from_bits]
pub fn tones_wspr_from_bits(msg: &[u8; 50]) -> [u8; CHANNEL_SYMBOLS] {
    tones_from_codeword(&ldpc::encode74(msg))
}

/// The 160 FST4W channel tones for `CALL GRID DBM`, or `None` if it cannot be packed.
// [@ANCHOR: fst4_tones_wspr]
pub fn tones_wspr(text: &str) -> Option<[u8; CHANNEL_SYMBOLS]> {
    Some(tones_wspr_from_bits(&pack_wspr(text)?))
}

/// Gaussian frequency pulse of bandwidth-time product 2: the response to one symbol, `t` in symbol periods from its centre.
// [@ANCHOR: fst4_pulse]
fn pulse(t: f64) -> f64 {
    let c = std::f64::consts::PI * (2.0 / std::f64::consts::LN_2).sqrt() * 2.0;
    0.5 * (libm::erf(c * (t + 0.5)) - libm::erf(c * (t - 0.5)))
}

/// Audio of the 160 tones as continuous-phase Gaussian FSK at 12 kHz, unit amplitude: tone `k` at `f0 + k x 12000 / nsps` Hz
/// (`nsps` samples per symbol), `160 nsps` samples long, with a raised-cosine ramp over the first and last quarter symbol.
// [@ANCHOR: fst4_modulate]
pub fn modulate(tones: &[u8; CHANNEL_SYMBOLS], nsps: usize, f0: f64) -> Vec<f32> {
    let n = CHANNEL_SYMBOLS * nsps;
    let pi2 = 2.0 * std::f64::consts::PI;
    let carrier = pi2 * f0 / SAMPLE_RATE as f64;
    let step = pi2 / nsps as f64;
    // The pulse sampled once: `shape[d]` is its value `d` samples after the start of the slot one symbol before the symbol's own
    // (the pulse spans three slots, centred on the middle one).
    let shape: Vec<f64> = (0..3 * nsps)
        .map(|i| pulse((i as f64 + 1.0 - 1.5 * nsps as f64) / nsps as f64))
        .collect();
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0f64;
    for s in 0..n {
        out.push(phase.sin() as f32);
        let (q, r) = (s / nsps, s % nsps);
        let mut dev = 0.0;
        let (first, last) = (q.saturating_sub(1), (q + 2).min(CHANNEL_SYMBOLS));
        for (j, &tone) in tones.iter().enumerate().take(last).skip(first) {
            let d = (q + 1 - j) * nsps + r;
            dev += tone as f64 * shape[d];
        }
        phase += carrier + step * dev;
        if phase >= pi2 {
            phase -= pi2;
        }
    }
    let quarter = nsps / 4;
    for (i, o) in out.iter_mut().enumerate().take(quarter + 1) {
        *o *= ((1.0 - (pi2 * i as f64 / (nsps as f64 / 2.0)).cos()) / 2.0) as f32;
    }
    let tail = (CHANNEL_SYMBOLS - 1) * nsps + 3 * nsps / 4;
    for i in 0..=quarter {
        if tail + i < n {
            let w = ((1.0 + (pi2 * i as f64 / (nsps as f64 / 2.0)).cos()) / 2.0) as f32;
            out[tail + i] *= w;
        }
    }
    out
}

/// A whole T/R period of audio (`period_s` x 12000 samples) with the transmission starting 1.0 s in (0.5 s for 15 s), tone 0 at
/// `f0` Hz; `None` for a period FST4 does not have.
// [@ANCHOR: fst4_transmission]
pub fn transmission(tones: &[u8; CHANNEL_SYMBOLS], period_s: u32, f0: f64) -> Option<Vec<f32>> {
    let nsps = symbol_samples(period_s)?;
    let lead = if period_s == 15 {
        SAMPLE_RATE as usize / 2
    } else {
        SAMPLE_RATE as usize
    };
    let mut out = vec![0.0f32; period_s as usize * SAMPLE_RATE as usize];
    let wave = modulate(tones, nsps, f0);
    out[lead..lead + wave.len()].copy_from_slice(&wave);
    Some(out)
}
