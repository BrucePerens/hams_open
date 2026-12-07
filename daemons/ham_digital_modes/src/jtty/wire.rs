// SPDX-License-Identifier: AGPL-3.0-or-later
//! JTTY channel coding and waveform: CRC-12, tail-biting convolutional code, tones, GFSK audio
//! (docs/references/JTTY_SPEC.md sections 2 and 3).

/// Samples per second of all JTTY audio.
pub const SAMPLE_RATE: u32 = 12_000;
/// Samples per channel symbol (31.25 baud).
pub const NSPS: usize = 384;
/// Sync symbols at the start of each frame.
pub const SYNC: [u8; 13] = [0, 2, 2, 3, 0, 0, 3, 2, 1, 3, 1, 2, 0];
/// Channel symbols per frame: 13 sync + 46 data.
pub const FRAME_SYMBOLS: usize = 59;
/// Information bits per frame: 34 source bits + 12 CRC bits.
pub const INFO_BITS: usize = 46;
/// Convolutional generators (octal 1167 and 1545), constraint length 10.
pub const G0: u32 = 0o1167;
pub const G1: u32 = 0o1545;
const CRC_POLY: u32 = 0x80F;

/// CRC-12 of the 34 payload bits (MSB first), spec section 3 step 1.
// [@ANCHOR: jtty_crc12]
pub fn crc12(payload: u64) -> u32 {
    let mut r = 0u32;
    for i in (0..34).rev() {
        let b = ((payload >> i) & 1) as u32;
        r ^= b << 11;
        r = if r & 0x800 != 0 {
            (r << 1) ^ CRC_POLY
        } else {
            r << 1
        };
        r &= 0xFFF;
    }
    r
}

/// The 46 information bits (payload then CRC) as a 46-bit integer, first bit most significant.
// [@ANCHOR: jtty_info_bits]
pub fn info_bits(payload: u64) -> u64 {
    (payload << 12) | crc12(payload) as u64
}

/// Tone (0..=3) for a coded bit pair `(c0, c1)`: Gray mapping 00, 01, 11, 10.
// [@ANCHOR: jtty_tone_of_bits]
pub fn tone_of_bits(c0: u32, c1: u32) -> u8 {
    match (c0, c1) {
        (0, 0) => 0,
        (0, 1) => 1,
        (1, 1) => 2,
        _ => 3,
    }
}

// [@ANCHOR: jtty_parity]
fn parity(x: u32) -> u32 {
    x.count_ones() & 1
}

/// Tail-biting encode of 46 information bits into 46 data tones (spec section 3 step 2-3).
// [@ANCHOR: jtty_tbcc_encode]
pub fn tbcc_encode(info: u64) -> [u8; INFO_BITS] {
    let bit = |t: usize| ((info >> (INFO_BITS - 1 - t)) & 1) as u32; // t = 0-based position
    let mut state = 0u32;
    for t in INFO_BITS - 9..INFO_BITS {
        state = ((state << 1) | bit(t)) & 0x1FF;
    }
    let mut tones = [0u8; INFO_BITS];
    for (t, tone) in tones.iter_mut().enumerate() {
        let reg = ((state << 1) | bit(t)) & 0x3FF;
        *tone = tone_of_bits(parity(reg & G0), parity(reg & G1));
        state = reg & 0x1FF;
    }
    tones
}

/// The 59 channel tones of one frame: sync pattern then 46 coded tones.
// [@ANCHOR: jtty_frame_tones]
pub fn frame_tones(payload: u64) -> [u8; FRAME_SYMBOLS] {
    let mut t = [0u8; FRAME_SYMBOLS];
    t[..13].copy_from_slice(&SYNC);
    t[13..].copy_from_slice(&tbcc_encode(info_bits(payload)));
    t
}

/// Gaussian frequency pulse of the GFSK filter (BT = 2), `t` in symbol periods.
// [@ANCHOR: jtty_pulse]
fn pulse(t: f64) -> f64 {
    const BT: f64 = 2.0;
    let c = std::f64::consts::PI * (2.0 / std::f64::consts::LN_2).sqrt();
    0.5 * (libm::erf(c * BT * (t + 0.5)) - libm::erf(c * BT * (t - 0.5)))
}

/// Continuous-phase Gaussian FSK audio for a tone sequence: tone `k` is at `f0 + 31.25 k` Hz,
/// unit amplitude, with a raised-cosine ramp of `NSPS / 8` samples at both ends.
// [@ANCHOR: jtty_modulate]
pub fn modulate(tones: &[u8], f0: f64) -> Vec<f32> {
    let nsym = tones.len();
    if nsym == 0 {
        return Vec::new();
    }
    let n = nsym * NSPS;
    let dt = 2.0 * std::f64::consts::PI * f0 / SAMPLE_RATE as f64;
    let step = 2.0 * std::f64::consts::PI / NSPS as f64;
    // The first and last tones are extended by one symbol each side so the edges are not smeared.
    let tone_at = |j: i64| tones[j.clamp(0, nsym as i64 - 1) as usize] as f64;
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0f64;
    for s in 0..n {
        out.push(phase.cos() as f32);
        let q = (s / NSPS) as i64;
        let mut dev = 0.0;
        for j in q - 1..=q + 1 {
            let t = ((s + 1) as f64 - (j as f64 + 0.5) * NSPS as f64) / NSPS as f64;
            dev += tone_at(j) * pulse(t);
        }
        phase += dt + step * dev;
        if phase > 2.0 * std::f64::consts::PI {
            phase -= 2.0 * std::f64::consts::PI;
        }
    }
    let nramp = NSPS / 8;
    for i in 0..nramp {
        let w = (0.5 * (1.0 - (std::f64::consts::PI * i as f64 / nramp as f64).cos())) as f32;
        out[i] *= w;
        out[n - 1 - i] *= w;
    }
    out
}
