// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT65 encoder: a message to the 126 channel tones and the tones to audio (docs/references/JT65_SPEC.md). Own implementation written
//! from that spec; WSJT-X's code is read for the spec and used only as a test oracle (`tools/jt65_oracle`), never copied.
//!
//! Supported: standard messages (two callsigns and a grid, report, RO, RRR or 73), `CQ`/`QRZ`/`DE` as the first word, `CQ nnn`, `CQ DX`,
//! `CQ xx`, free text, the ` OOO` flag, and compound callsigns where the protocol has room for them (`compound.rs`). Not supported (an
//! error, never a different message): other uses of `/`, callsigns longer than six characters, and the one-word shorthand messages
//! `RO`, `RRR` and `73`.
//!
//! The decoder is in `decode.rs`.

use std::f64::consts::TAU;

mod compound;
mod decode;
pub use decode::*;

/// Message symbols (six bits each).
pub const MESSAGE_SYMBOLS: usize = 12;
/// Symbols of the Reed-Solomon code word.
pub const CODEWORD_SYMBOLS: usize = 63;
/// Channel symbols in one transmission.
pub const CHANNEL_SYMBOLS: usize = 126;
/// Symbol rate in baud: 11025 / 4096.
pub const BAUD: f64 = 11025.0 / 4096.0;

/// The sync pattern: 1 where the sync tone is sent in the normal phase, 0 where a data symbol is sent.
pub(crate) const SYNC_PATTERN: [u8; 126] = [
    1, 0, 0, 1, 1, 0, 0, 0, 1, 1, 1, 1, 1, 1, 0, 1, 0, 1, 0, 0, 0, 1, 0, 1, 1, 0, 0, 1, 0, 0, 0, 1,
    1, 1, 0, 0, 1, 1, 1, 1, 0, 1, 1, 0, 1, 1, 1, 1, 0, 0, 0, 1, 1, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 1,
    0, 1, 0, 1, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 1, 0, 0, 1, 0,
    1, 1, 0, 1, 0, 1, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1,
];

/// Callsign base: 37*36*10*27*27*27.
pub(crate) const NBASE: u32 = 262_177_560;
/// Grid base: 180*180.
pub(crate) const NGBASE: u32 = 32_400;

/// Powers of the generator of GF(64) (primitive polynomial x^6 + x + 1): `EXP[i]` is alpha^i for i in 0..63.
// [@ANCHOR: ham_digital_modes:jt65_field_powers]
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
/// alpha^i for i in 0..63.
pub(crate) const EXP: [u8; 63] = field_powers();

/// Discrete log in GF(64) of a non-zero element.
pub(crate) fn log_of(x: u8) -> usize {
    EXP.iter()
        .position(|&e| e == x)
        .expect("non-zero element of GF(64)")
}

/// Product in GF(64).
// [@ANCHOR: ham_digital_modes:jt65_gf_mul]
pub(crate) fn gf_mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        EXP[(log_of(a) + log_of(b)) % 63]
    }
}

/// `c` times alpha^`e` in GF(64).
// [@ANCHOR: ham_digital_modes:jt65_mul_alpha_power]
pub fn mul_alpha_power(c: u8, e: usize) -> u8 {
    if c == 0 {
        0
    } else {
        EXP[(log_of(c) + e) % 63]
    }
}

/// The 52 coefficients (lowest power first) of the generator polynomial, the product of (x - alpha^k) for k = 3..=53.
// [@ANCHOR: ham_digital_modes:jt65_generator]
fn generator() -> [u8; 52] {
    let mut g = [0u8; 52];
    g[0] = 1;
    for (deg, k) in (3..=53usize).enumerate() {
        let root = EXP[k % 63];
        // multiply by (x + root)
        for i in (0..=deg + 1).rev() {
            let lower = if i > 0 { g[i - 1] } else { 0 };
            g[i] = lower ^ gf_mul(g[i], root);
        }
    }
    g
}

/// The 63 symbols of the Reed-Solomon (63,12) code word for 12 message symbols, in transmission order: parity first (51 symbols), then the
/// message symbols.
// [@ANCHOR: jt65_rs_encode]
pub fn rs_encode(message: &[u8; 12]) -> [u8; 63] {
    let g = generator();
    // d(x) x^51 as a polynomial, lowest power first; message[11] is the constant term of d.
    let mut rem = [0u8; 63];
    for (i, &m) in message.iter().enumerate() {
        rem[51 + i] = m & 63;
    }
    for pos in (51..63).rev() {
        let c = rem[pos];
        if c != 0 {
            let shift = pos - 51;
            for (j, &gj) in g.iter().enumerate() {
                rem[shift + j] ^= gf_mul(c, gj);
            }
        }
    }
    let mut out = [0u8; 63];
    out[..51].copy_from_slice(&rem[..51]);
    out[51..].copy_from_slice(message);
    out
}

/// Reorder the 63 code word symbols for transmission: a 7 by 9 matrix read by columns written by rows.
// [@ANCHOR: jt65_interleave]
pub fn interleave(sent: &[u8; 63]) -> [u8; 63] {
    let mut out = [0u8; 63];
    for i in 0..7 {
        for j in 0..9 {
            out[j + 9 * i] = sent[i + 7 * j];
        }
    }
    out
}

/// The code word symbols in transmission order again, from the 63 received (Gray decoded) symbols: the inverse of [`interleave`].
// [@ANCHOR: ham_digital_modes:jt65_interleave_inverse_for_decode]
pub(crate) fn interleave_inverse_for_decode(received: &[u8; 63]) -> [u8; 63] {
    let mut out = [0u8; 63];
    for i in 0..7 {
        for j in 0..9 {
            out[i + 7 * j] = received[j + 9 * i];
        }
    }
    out
}

/// Gray code of a six-bit symbol.
pub fn gray(n: u8) -> u8 {
    n ^ (n >> 1)
}

// [@ANCHOR: ham_digital_modes:jt65_char_code]
fn char_code(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(c as u32 - '0' as u32),
        'A'..='Z' => Some(c as u32 - 'A' as u32 + 10),
        ' ' => Some(36),
        _ => None,
    }
}

/// Pack one callsign into 28 bits; `None` if it is not a standard callsign (so the message is free text).
// [@ANCHOR: ham_digital_modes:jt65_pack_call]
fn pack_call(call: &str) -> Result<Option<u32>, String> {
    match call {
        "CQ" => return Ok(Some(NBASE + 1)),
        "QRZ" => return Ok(Some(NBASE + 2)),
        "DE" => return Ok(Some(267_796_945)),
        _ => {}
    }
    if let Some(rest) = call.strip_prefix("CQ ") {
        if rest.len() == 3 && rest.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(Some(NBASE + 3 + rest.parse::<u32>().unwrap()));
        }
    }
    if call.len() > 6 || call.contains('/') {
        return Err(format!(
            "callsign {call:?} is too long, or has a prefix or suffix this message cannot carry: not supported"
        ));
    }
    let mut c: Vec<char> = call.chars().collect();
    if call.starts_with("3DA0") {
        c = "3D0".chars().chain(call.chars().skip(4)).collect();
    } else if call.starts_with("3X") && c.get(2).is_some_and(|x| x.is_ascii_uppercase()) {
        c = "Q".chars().chain(call.chars().skip(2)).collect();
    }
    while c.len() < 6 {
        c.push(' ');
    }
    let tmp: Vec<char> = if c[2].is_ascii_digit() {
        c
    } else if c[1].is_ascii_digit() {
        if c[5] != ' ' {
            return Ok(None);
        }
        let mut t = vec![' '];
        t.extend_from_slice(&c[..5]);
        t
    } else {
        return Ok(None);
    };
    let letter_or_space = |x: char| x.is_ascii_uppercase() || x == ' ';
    let ok = (letter_or_space(tmp[0]) || tmp[0].is_ascii_digit())
        && (tmp[1].is_ascii_uppercase() || tmp[1].is_ascii_digit())
        && tmp[2].is_ascii_digit()
        && letter_or_space(tmp[3])
        && letter_or_space(tmp[4])
        && letter_or_space(tmp[5]);
    if !ok {
        return Ok(None);
    }
    let code = |x: char| char_code(x).expect("checked characters");
    let mut n = code(tmp[0]);
    n = 36 * n + code(tmp[1]);
    n = 10 * n + code(tmp[2]);
    n = 27 * n + code(tmp[3]) - 10;
    n = 27 * n + code(tmp[4]) - 10;
    n = 27 * n + code(tmp[5]) - 10;
    Ok(Some(n))
}

// [@ANCHOR: ham_digital_modes:jt65_parse_int]
fn parse_int(s: &str) -> Option<i32> {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// The grid square of a four-character locator as the packed 15-bit number (the centre of its subsquare, longitude west, truncated).
// [@ANCHOR: ham_digital_modes:jt65_grid_number]
fn grid_number(g: &[u8]) -> Option<u32> {
    if g.len() != 4
        || !(b'A'..=b'R').contains(&g[0])
        || !(b'A'..=b'R').contains(&g[1])
        || !g[2].is_ascii_digit()
        || !g[3].is_ascii_digit()
    {
        return None;
    }
    let dlong = 180.0 - 20.0 * (g[0] - b'A') as f64 - 2.0 * (g[2] - b'0') as f64 - 62.5 / 60.0;
    let dlat = -90.0 + 10.0 * (g[1] - b'A') as f64 + (g[3] - b'0') as f64 + 31.25 / 60.0;
    let long = dlong.trunc() as i32;
    let lat = (dlat + 90.0).trunc() as i32;
    Some((((long + 180) / 2) * 180 + lat) as u32)
}

/// Pack the grid or report field into 15 bits; `None` if it is neither (the message is then free text).
// [@ANCHOR: ham_digital_modes:jt65_pack_grid]
fn pack_grid(field: &str) -> Option<u32> {
    match field {
        "" => return Some(NGBASE + 1),
        "RO" => return Some(NGBASE + 62),
        "RRR" => return Some(NGBASE + 63),
        "73" => return Some(NGBASE + 64),
        _ => {}
    }
    if let Some(n) = field.strip_prefix('-').and_then(parse_int) {
        if (1..=30).contains(&n) {
            return Some(NGBASE + 1 + n as u32);
        }
    }
    if let Some(n) = field.strip_prefix("R-").and_then(parse_int) {
        if (1..=30).contains(&n) {
            return Some(NGBASE + 31 + n as u32);
        }
    }
    let (relay, number) = match field.strip_prefix('R') {
        Some(rest) if parse_int(rest).is_some() => (true, parse_int(rest)),
        _ => (false, parse_int(field)),
    };
    if let Some(n) = number {
        if (-50..=49).contains(&n) {
            let g = format!("{}A{:02}", if relay { 'L' } else { 'K' }, n + 50);
            return grid_number(g.as_bytes());
        }
        return None;
    }
    grid_number(field.as_bytes())
}

const TEXT_CHARS: &[u8; 42] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ +-./?";

/// Pack free text (the first 13 characters) into `nc1`, `nc2` and the 16-bit `ng` with its text flag.
// [@ANCHOR: ham_digital_modes:jt65_pack_text]
fn pack_text(msg: &str) -> (u32, u32, u32) {
    let mut codes = [36u32; 13];
    for (i, b) in msg.bytes().take(13).enumerate() {
        codes[i] = TEXT_CHARS.iter().position(|&c| c == b).unwrap_or(36) as u32;
    }
    let fold = |s: &[u32]| s.iter().fold(0u32, |a, &c| a * 42 + c);
    let (mut nc1, mut nc2, mut nc3) = (
        fold(&codes[0..5]),
        fold(&codes[5..10]),
        fold(&codes[10..13]),
    );
    nc1 = nc1 * 2 + u32::from(nc3 & 32768 != 0);
    nc2 = nc2 * 2 + u32::from(nc3 & 65536 != 0);
    nc3 &= 32767;
    (nc1, nc2, nc3 + 32768)
}

fn normalise(msg: &str) -> String {
    msg.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase()
}

/// The 12 message symbols for a message, and whether it carried the ` OOO` flag (which only selects the sync phase).
// [@ANCHOR: jt65_pack_message]
pub fn pack_message(message: &str) -> Result<([u8; 12], bool), String> {
    let mut msg = normalise(message);
    let mut flag = false;
    if let Some(stripped) = msg.strip_suffix(" OOO") {
        msg = stripped.to_string();
        flag = true;
    }
    if msg == "RO" || msg == "RRR" || msg == "73" {
        return Err("the one-word shorthand messages RO, RRR and 73 are not supported".to_string());
    }
    Ok((pack_normalised(&msg)?, flag))
}

/// The 12 message symbols for a message as JT9 and JT4 pack it: the same packing, but one-word messages are free text and an ` OOO`
/// after at least two words is dropped.
// [@ANCHOR: jt65_pack_symbols]
pub fn pack_symbols(message: &str) -> Result<[u8; 12], String> {
    let mut msg = normalise(message);
    if msg.split(' ').count() >= 3 {
        if let Some(stripped) = msg.strip_suffix(" OOO") {
            msg = stripped.to_string();
        }
    }
    pack_normalised(&msg)
}

/// The three fields of a message where one callsign has a prefix or suffix. A table number takes the grid's place, so no
/// grid or report can go with it.
// [@ANCHOR: ham_digital_modes:jt65_pack_compound]
fn pack_compound(first: &str, second: &str, field: &str) -> Result<(u32, u32, u32), String> {
    let refused = || {
        format!(
            "\"{first} {second} {field}\": this prefix or suffix cannot be sent in this message: not supported"
        )
    };
    let call = |c: &str| pack_call(c)?.ok_or_else(refused);
    let on_second = second.contains('/');
    let (whole, other) = if on_second {
        (second, first)
    } else {
        (first, second)
    };
    if other.contains('/') {
        return Err(refused());
    }
    let (base, ext) = compound::split(whole).ok_or_else(refused)?;
    match ext {
        compound::Ext::Table(k) if field.is_empty() => {
            let (nc1, nc2) = if on_second {
                (call(first)?, call(base)?)
            } else {
                (call(base)?, call(second)?)
            };
            Ok((nc1, nc2, compound::grid_field(k, on_second)))
        }
        ext if on_second => {
            let nc1 = compound::lead_field(first, &ext).ok_or_else(refused)?;
            let ng = pack_grid(field).ok_or_else(refused)?;
            Ok((nc1, call(base)?, ng))
        }
        _ => Err(refused()),
    }
}

// [@ANCHOR: ham_digital_modes:jt65_pack_normalised]
fn pack_normalised(msg: &str) -> Result<[u8; 12], String> {
    // CQ rewrites: "CQ 5 ..." is "CQ 005", "CQ DX" is a callsign CQ9DX, "CQ xx" (two letters) is a callsign E9xx.
    let mut words: Vec<String> = msg.split(' ').map(str::to_string).collect();
    if words.len() >= 2 && words[0] == "CQ" {
        let w = words[1].clone();
        if w.len() == 1 && w.bytes().all(|b| b.is_ascii_digit()) {
            words[1] = format!("00{w}");
        }
        if w == "DX" {
            words.splice(0..2, ["CQ9DX".to_string()]);
        } else if w.len() == 2 && w.bytes().all(|b| b.is_ascii_uppercase()) {
            words.splice(0..2, [format!("E9{w}")]);
        }
    }
    let structured = (|| -> Result<Option<(u32, u32, u32)>, String> {
        // WSJT-X needs a blank after the third word, so a 22-character message is text.
        if msg.len() >= 22 {
            return Ok(None);
        }
        let (first, rest) = if words[0] == "CQ"
            && words.len() >= 2
            && words[1].len() == 3
            && words[1].bytes().all(|b| b.is_ascii_digit())
        {
            (format!("CQ {}", words[1]), &words[2..])
        } else {
            (words[0].clone(), &words[1..])
        };
        if rest.is_empty() || rest.len() > 2 {
            return Ok(None);
        }
        let field = rest.get(1).map_or("", String::as_str);
        if first.contains('/') || rest[0].contains('/') {
            return pack_compound(&first, &rest[0], field).map(Some);
        }
        let Some(nc1) = pack_call(&first)? else {
            return Ok(None);
        };
        let Some(nc2) = pack_call(&rest[0])? else {
            return Ok(None);
        };
        let Some(ng) = pack_grid(field) else {
            return Ok(None);
        };
        Ok(Some((nc1, nc2, ng)))
    })()?;
    let (nc1, nc2, ng) = structured.unwrap_or_else(|| pack_text(msg));
    let s = [
        (nc1 >> 22) & 63,
        (nc1 >> 16) & 63,
        (nc1 >> 10) & 63,
        (nc1 >> 4) & 63,
        4 * (nc1 & 15) + ((nc2 >> 26) & 3),
        (nc2 >> 20) & 63,
        (nc2 >> 14) & 63,
        (nc2 >> 8) & 63,
        (nc2 >> 2) & 63,
        16 * (nc2 & 3) + ((ng >> 12) & 15),
        (ng >> 6) & 63,
        ng & 63,
    ];
    Ok(s.map(|v| v as u8))
}

/// The 126 tones of a transmission for 12 message symbols: RS code word, interleave, Gray code, tone symbol+2 where the data go and tone 0
/// for sync. With `flag` the data and sync places swap.
// [@ANCHOR: jt65_channel_tones]
pub fn channel_tones(message: &[u8; 12], flag: bool) -> [u8; 126] {
    let coded = interleave(&rs_encode(message));
    let mut tones = [0u8; 126];
    let mut k = 0;
    for (j, t) in tones.iter_mut().enumerate() {
        if SYNC_PATTERN[j] == u8::from(flag) {
            *t = gray(coded[k]) + 2;
            k += 1;
        }
    }
    tones
}

/// The 126 tones of a message text.
// [@ANCHOR: jt65_encode_message]
pub fn encode_message(message: &str) -> Result<[u8; 126], String> {
    let (symbols, flag) = pack_message(message)?;
    Ok(channel_tones(&symbols, flag))
}

/// The audio of the tones: constant-amplitude (1.0) phase-continuous tones at `f0 + tone * BAUD * tone_spacing_multiplier` Hz (the multiplier is 1, 2 or 4 for sub-modes A, B, C).
// [@ANCHOR: jt65_waveform]
pub fn waveform(
    tones: &[u8; 126],
    f0: f64,
    tone_spacing_multiplier: f64,
    sample_rate: f64,
) -> Vec<f32> {
    let mult = tone_spacing_multiplier;
    let sps = sample_rate / BAUD;
    let total = (126.0 * sps).round() as usize;
    let mut out = Vec::with_capacity(total);
    let mut phase = 0.0f64;
    for n in 0..total {
        let sym = ((n as f64 / sps) as usize).min(125);
        let f = f0 + tones[sym] as f64 * BAUD * mult;
        out.push(phase.sin() as f32);
        phase = (phase + TAU * f / sample_rate) % TAU;
    }
    out
}
