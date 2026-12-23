// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 encoder: the 77-bit message to the 85 channel tones, and the tones to audio
//! (docs/references/Q65_SPEC.md). Own implementation written from that spec; WSJT-X's code is read for the
//! spec and used only as a test oracle (`tools/q65_oracle`), never copied.
//!
//! The receiver is in `rx` (tone powers, synchronisation search) and `decode` (soft symbols to message).

pub mod ap;
pub mod decode;
pub mod fading_tables;
pub mod rx;

/// Message symbols (six bits each) the 77-bit message becomes.
pub const MESSAGE_SYMBOLS: usize = 13;
/// Symbols of the code word that are sent (the code has 65; the two CRC symbols are punctured).
pub const CODEWORD_SYMBOLS: usize = 63;
/// Symbols in one transmission: 63 data and 22 sync.
pub const CHANNEL_SYMBOLS: usize = 85;
/// Symbol positions (1-based) that carry the sync tone, tone 0.
pub const SYNC_POSITIONS: [usize; 22] = [
    1, 9, 12, 13, 15, 22, 23, 26, 27, 33, 35, 38, 46, 50, 55, 60, 62, 66, 69, 74, 76, 85,
];
/// Audio sample rate the symbol lengths are defined for.
pub const SAMPLE_RATE: u32 = 12_000;

/// For symbol `i` of the 15 information symbols (13 message + 2 CRC), which one each check adds in, and its weight as a power of the
/// field's generator. One row per check symbol; the code's definition (docs/references/Q65_SPEC.md section 4). These two tables are the
/// published definition of the QRA(15,65) code: a bare numeric table is a fact of the code, not an expression (17 USC 102(b)).
pub(crate) const CHECK_INPUT: [u8; 50] = [
    13, 1, 3, 4, 8, 12, 9, 14, 10, 5, 0, 7, 1, 11, 8, 9, 12, 6, 3, 10, 7, 5, 2, 13, 12, 4, 8, 0, 1,
    11, 2, 9, 14, 5, 6, 13, 7, 12, 11, 2, 9, 0, 10, 4, 7, 14, 8, 11, 3, 6,
];
pub(crate) const CHECK_WEIGHT_LOG: [u8; 50] = [
    0, 14, 0, 0, 13, 37, 0, 27, 56, 62, 29, 0, 52, 34, 62, 4, 3, 22, 25, 0, 22, 0, 20, 10, 0, 43,
    53, 60, 0, 0, 0, 62, 0, 5, 0, 61, 36, 31, 61, 59, 10, 0, 29, 39, 25, 18, 0, 14, 11, 50,
];

/// Powers of the generator of GF(64) (primitive polynomial x^6 + x + 1): `EXP[i]` is alpha^i for i in 0..63.
// [@ANCHOR: ham_digital_modes:q65_field_powers]
const fn field_powers() -> [u8; 63] {
    let mut exp = [0u8; 63];
    let mut v = 1u16;
    let mut i = 0;
    while i < 63 {
        exp[i] = v as u8;
        v <<= 1;
        if v & 0x40 != 0 {
            v ^= 0x43;
        }
        i += 1;
    }
    exp
}
pub(crate) const EXP: [u8; 63] = field_powers();

/// Discrete log in GF(64) of a non-zero element.
fn log_of(x: u8) -> usize {
    EXP.iter()
        .position(|&e| e == x)
        .expect("non-zero element of GF(64)")
}

/// The 77 message bits as the 13 six-bit symbols the code carries: twelve of six bits, then the last five bits followed by a zero bit.
/// A message whose 15-bit grid field (bits 59 to 73, zero-based) holds 32373 is sent with the field set to 32403, the value of "RR73", as
/// WSJT-X does for Q65, so every station reads the same symbols.
// [@ANCHOR: q65_message_symbols]
pub fn message_symbols(bits77: &[u8; 77]) -> [u8; MESSAGE_SYMBOLS] {
    message_symbols_copied(bits77, false)
}

/// `message_symbols` with the spare 78th bit (the low bit of the last symbol, normally 0) set to `copied`: Q65 Pileup's "copied last
/// transmission" indication, shown as `#`.
// [@ANCHOR: q65_message_symbols_copied]
pub fn message_symbols_copied(bits77: &[u8; 77], copied: bool) -> [u8; MESSAGE_SYMBOLS] {
    let mut bits = *bits77;
    let grid = bits[59..74]
        .iter()
        .fold(0u32, |a, &b| (a << 1) | u32::from(b & 1));
    if grid == 32373 {
        for (k, b) in bits[59..74].iter_mut().enumerate() {
            *b = ((32403u32 >> (14 - k)) & 1) as u8;
        }
    }
    let mut out = [0u8; MESSAGE_SYMBOLS];
    for (s, sym) in out.iter_mut().enumerate().take(12) {
        *sym = bits[s * 6..s * 6 + 6]
            .iter()
            .fold(0u8, |a, &b| (a << 1) | (b & 1));
    }
    out[12] = (bits[72..77].iter().fold(0u8, |a, &b| (a << 1) | (b & 1)) << 1) | u8::from(copied);
    out
}

/// The 12-bit CRC of the 13 message symbols as two six-bit symbols (low half first). Polynomial 0xF01 in the reflected form, the symbols
/// fed least significant bit first.
// [@ANCHOR: q65_crc12]
pub fn crc12(symbols: &[u8; MESSAGE_SYMBOLS]) -> [u8; 2] {
    let mut sr = 0u32;
    for &s in symbols {
        let mut t = u32::from(s);
        for _ in 0..6 {
            sr = if (t ^ sr) & 1 != 0 {
                (sr >> 1) ^ 0xF01
            } else {
                sr >> 1
            };
            t >>= 1;
        }
    }
    [(sr & 0x3F) as u8, (sr >> 6) as u8]
}

/// The 63 channel symbols for 13 message symbols: the message symbols, then 50 check symbols from an accumulator over the 15 information
/// symbols (message and CRC); the two CRC symbols are not sent.
// [@ANCHOR: q65_encode]
pub fn encode(message: &[u8; MESSAGE_SYMBOLS]) -> [u8; CODEWORD_SYMBOLS] {
    let crc = crc12(message);
    let mut info = [0u8; 15];
    info[..MESSAGE_SYMBOLS].copy_from_slice(message);
    info[13] = crc[0];
    info[14] = crc[1];
    let mut out = [0u8; CODEWORD_SYMBOLS];
    out[..MESSAGE_SYMBOLS].copy_from_slice(message);
    let mut chk = 0u8;
    for k in 0..50 {
        let t = info[usize::from(CHECK_INPUT[k])];
        if t != 0 {
            chk ^= EXP[(log_of(t) + usize::from(CHECK_WEIGHT_LOG[k])) % 63];
        }
        out[MESSAGE_SYMBOLS + k] = chk;
    }
    out
}

/// The 85 tones of a transmission: tone 0 at the sync positions, and tone `symbol + 1` for each of the 63 code symbols in order.
// [@ANCHOR: q65_channel_tones]
pub fn channel_tones(bits77: &[u8; 77]) -> [u8; CHANNEL_SYMBOLS] {
    channel_tones_copied(bits77, false)
}

/// `channel_tones` for a message sent with the Pileup copied bit set as `copied` says.
// [@ANCHOR: q65_channel_tones_copied]
pub fn channel_tones_copied(bits77: &[u8; 77], copied: bool) -> [u8; CHANNEL_SYMBOLS] {
    let code = encode(&message_symbols_copied(bits77, copied));
    let mut tones = [0u8; CHANNEL_SYMBOLS];
    let mut next = 0;
    for (i, tone) in tones.iter_mut().enumerate() {
        if !SYNC_POSITIONS.contains(&(i + 1)) {
            *tone = code[next] + 1;
            next += 1;
        }
    }
    tones
}

/// The sub-mode letter A to E as a tone-spacing multiplier (1, 2, 4, 8, 16), or `None`.
// [@ANCHOR: q65_submode_multiplier]
pub fn submode_multiplier(letter: char) -> Option<u32> {
    match letter.to_ascii_uppercase() {
        c @ 'A'..='E' => Some(1 << (c as u32 - 'A' as u32)),
        _ => None,
    }
}

/// Samples per symbol at 12 000 Hz for a sequence length of 15, 30, 60, 120 or 300 seconds.
// [@ANCHOR: q65_samples_per_symbol]
pub fn samples_per_symbol(period_s: u32) -> Option<usize> {
    match period_s {
        15 => Some(1800),
        30 => Some(3600),
        60 => Some(7200),
        120 => Some(16000),
        300 => Some(41472),
        _ => None,
    }
}

/// The audio of the 85 tones at 12 000 samples a second: constant-amplitude tones at `f0_hz + tone * baud * multiplier`, the phase
/// continuing across symbols (WSJT-X's `genwave`: the sine of the running phase, advanced after each sample). `None` for a period or sub-mode that does not exist. The audio starts at the first sample; the caller
/// places it in the sequence (0.5 s after the period start for 15 and 30 s, 1 s for the longer ones).
// [@ANCHOR: q65_waveform]
pub fn waveform(
    tones: &[u8; CHANNEL_SYMBOLS],
    f0_hz: f64,
    submode: char,
    period_s: u32,
) -> Option<Vec<f32>> {
    let nsps = samples_per_symbol(period_s)?;
    let multiplier = f64::from(submode_multiplier(submode)?);
    let baud = f64::from(SAMPLE_RATE) / nsps as f64;
    let mut out = Vec::with_capacity(CHANNEL_SYMBOLS * nsps);
    let mut phase = 0.0f64;
    for &tone in tones {
        let dphi = std::f64::consts::TAU * (f0_hz + f64::from(tone) * baud * multiplier)
            / f64::from(SAMPLE_RATE);
        for _ in 0..nsps {
            out.push(phase.sin() as f32);
            phase += dphi;
            if phase > std::f64::consts::TAU {
                phase -= std::f64::consts::TAU;
            }
        }
    }
    Some(out)
}
