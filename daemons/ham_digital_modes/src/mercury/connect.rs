// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mercury's session-setup frames (spec section 8): the callsign coder, the callsign check, and the 14 byte CALL and ACCEPT
//! frames (padded to the 98 payload bytes of an MFSK modem frame). Written from `docs/references/MERCURY_PROTOCOL_SPEC.md`.

#![allow(dead_code)]

use crate::mercury::mfsk::crc16;

/// Packet type of CALL and ACCEPT (the framer byte's top three bits).
pub const TYPE_CALL2: u8 = 6;
/// Minor revision this implementation sends and the lowest it accepts (3 from Mercury 1.9.27; the field's last value).
pub const MINOR: u8 = 3;
pub const CONTROL_FRAME: usize = 14;
const ALPHABET: &[u8; 37] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-";
const EOF_SYM: usize = 37;
const SYMBOLS: u64 = 38;
const HALF: u64 = 1 << 31;
const QUARTER: u64 = 1 << 30;
const THREE_Q: u64 = HALF + QUARTER;
const MAX_CODE: u64 = (1 << 32) - 1;

/// Bandwidth token in the framer byte's extension (spec section 8).
// [@ANCHOR: mercury_connect_bw_token]
pub fn bw_token(bw_hz: u32) -> Option<u8> {
    match bw_hz {
        500 => Some(1),
        2300 => Some(2),
        2750 => Some(3),
        _ => None,
    }
}

/// Bandwidth in Hz of a token (0 and 3 bits beyond are `None`).
// [@ANCHOR: mercury_connect_bw_from_token]
pub fn bw_from_token(t: u8) -> Option<u32> {
    match t & 3 {
        1 => Some(500),
        2 => Some(2300),
        3 => Some(2750),
        _ => None,
    }
}

/// CRC-16 of a callsign, upper-cased, as the CALL and ACCEPT frames carry it (little-endian on the wire).
// [@ANCHOR: mercury_connect_callsign_crc]
pub fn callsign_crc(call: &str) -> u16 {
    crc16(call.to_ascii_uppercase().as_bytes())
}

// [@ANCHOR: mercury_connect_bitwriter_struct]
struct BitWriter {
    bytes: Vec<u8>,
    nbits: usize,
}

impl BitWriter {
    // [@ANCHOR: mercury_connect_bitwriter_bit]
    fn bit(&mut self, b: bool) {
        if self.nbits.is_multiple_of(8) {
            self.bytes.push(0);
        }
        if b {
            *self.bytes.last_mut().unwrap() |= 0x80 >> (self.nbits % 8);
        }
        self.nbits += 1;
    }
    // [@ANCHOR: mercury_connect_bitwriter_pending]
    fn bit_and_pending(&mut self, b: bool, pending: &mut u32) {
        self.bit(b);
        for _ in 0..*pending {
            self.bit(!b);
        }
        *pending = 0;
    }
}

/// Arithmetic-codes a callsign: uniform model over the 37 characters `A-Z 0-9 -` plus an end symbol, 32 bit range
/// (the textbook scheme with pending-bit renormalisation). `None` for a character outside the alphabet.
// [@ANCHOR: mercury_connect_arith_encode]
pub fn arith_encode(text: &str) -> Option<Vec<u8>> {
    let mut syms: Vec<usize> = Vec::new();
    for c in text.bytes() {
        syms.push(ALPHABET.iter().position(|&a| a == c)?);
    }
    syms.push(EOF_SYM);
    let (mut low, mut high) = (0u64, MAX_CODE);
    let mut pending = 0u32;
    let mut w = BitWriter {
        bytes: Vec::new(),
        nbits: 0,
    };
    for &s in &syms {
        let range = high - low + 1;
        high = low + range * (s as u64 + 1) / SYMBOLS - 1;
        low += range * s as u64 / SYMBOLS;
        loop {
            if high < HALF {
                w.bit_and_pending(false, &mut pending);
            } else if low >= HALF {
                w.bit_and_pending(true, &mut pending);
                low -= HALF;
                high -= HALF;
            } else if low >= QUARTER && high < THREE_Q {
                pending += 1;
                low -= QUARTER;
                high -= QUARTER;
            } else {
                break;
            }
            low <<= 1;
            high = (high << 1) | 1;
        }
    }
    pending += 1;
    w.bit_and_pending(low >= QUARTER, &mut pending);
    Some(w.bytes)
}

/// Decodes a coded callsign; past the end of the data the reader supplies up to 24 zero bits, then fails. `None` when empty or malformed.
// [@ANCHOR: mercury_connect_arith_decode]
pub fn arith_decode(data: &[u8], max_chars: usize) -> Option<String> {
    let mut pos = 0usize;
    let mut ahead = 24;
    let mut next_bit = || -> Option<u64> {
        if pos / 8 >= data.len() {
            ahead -= 1;
            return if ahead == 0 { None } else { Some(0) };
        }
        let b = (data[pos / 8] >> (7 - pos % 8)) & 1;
        pos += 1;
        Some(b as u64)
    };
    let mut value = 0u64;
    for _ in 0..32 {
        value = (value << 1) | next_bit()?;
    }
    let (mut low, mut high) = (0u64, MAX_CODE);
    let mut out = String::new();
    loop {
        let range = high - low + 1;
        let scaled = ((value.saturating_sub(low) + 1) * SYMBOLS - 1) / range;
        let s = scaled as usize;
        if s >= SYMBOLS as usize {
            return None;
        }
        if s == EOF_SYM {
            break;
        }
        if out.len() >= max_chars {
            break;
        }
        out.push(ALPHABET[s] as char);
        high = low + range * (s as u64 + 1) / SYMBOLS - 1;
        low += range * s as u64 / SYMBOLS;
        loop {
            if high < HALF {
            } else if low >= HALF {
                value -= HALF;
                low -= HALF;
                high -= HALF;
            } else if low >= QUARTER && high < THREE_Q {
                value -= QUARTER;
                low -= QUARTER;
                high -= QUARTER;
            } else {
                break;
            }
            low <<= 1;
            high = (high << 1) | 1;
            match next_bit() {
                Some(b) => value = (value << 1) | b,
                None => return if out.is_empty() { None } else { Some(out) },
            }
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

// [@ANCHOR: mercury_connect_header]
fn header(bw: u8, tx_mfsk_only: bool) -> u8 {
    (TYPE_CALL2 << 5) | bw | (MINOR << 2) | if tx_mfsk_only { 0x10 } else { 0 }
}

/// The 14 byte CALL frame. `None` when the bandwidth is unknown or the caller's coded callsign does not fit in 10 bytes.
// [@ANCHOR: mercury_connect_build_call]
pub fn build_call(
    session: u8,
    caller: &str,
    called: &str,
    bw_hz: u32,
    tx_mfsk_only: bool,
) -> Option<[u8; CONTROL_FRAME]> {
    let bw = bw_token(bw_hz)?;
    let coded = arith_encode(&caller.to_ascii_uppercase())?;
    if coded.len() > 10 {
        return None;
    }
    let mut f = [0u8; CONTROL_FRAME];
    f[0] = header(bw, tx_mfsk_only);
    f[1] = session & 0x7F;
    f[2..4].copy_from_slice(&callsign_crc(called).to_le_bytes());
    f[4..4 + coded.len()].copy_from_slice(&coded);
    Some(f)
}

/// The 14 byte ACCEPT frame: the caller's and called station's callsign checks, the callee's nonce, the caller's start rung (0..7), the
/// "callee hears the caller below the control mode" flag and the SNR the CALL was read at (dB, `None` unknown).
// [@ANCHOR: mercury_connect_build_accept]
#[allow(clippy::too_many_arguments)]
pub fn build_accept(
    session: u8,
    called: &str,
    caller: &str,
    bw_hz: u32,
    start_rung: u8,
    control_deaf: bool,
    call_snr_db: Option<f32>,
    nonce: u16,
    tx_mfsk_only: bool,
) -> Option<[u8; CONTROL_FRAME]> {
    if start_rung > 7 {
        return None;
    }
    let bw = bw_token(bw_hz)?;
    let mut f = [0u8; CONTROL_FRAME];
    f[0] = header(bw, tx_mfsk_only);
    f[1] = 0x80 | (session & 0x7F);
    f[2..4].copy_from_slice(&callsign_crc(caller).to_le_bytes());
    f[4..6].copy_from_slice(&callsign_crc(called).to_le_bytes());
    f[6..8].copy_from_slice(&nonce.to_le_bytes());
    f[8] = start_rung | if control_deaf { 8 } else { 0 };
    f[9] = call_snr_db.map_or(0, |d| (d.round() as i32 + 128).clamp(1, 255) as u8);
    Some(f)
}

/// What a received CALL or ACCEPT says.
// [@ANCHOR: mercury_connect_connect_enum]
#[derive(Debug, Clone, PartialEq)]
pub enum Connect {
    Call {
        session: u8,
        bw_hz: u32,
        minor: u8,
        tx_mfsk_only: bool,
        called_crc: u16,
        caller: String,
        /// The caller offers encryption (the session id's low bit); we never take it.
        crypto_offer: bool,
    },
    Accept {
        session: u8,
        bw_hz: u32,
        minor: u8,
        tx_mfsk_only: bool,
        caller_crc: u16,
        called_crc: u16,
        nonce: u16,
        start_rung: u8,
        control_deaf: bool,
        snr_db: Option<i32>,
        /// The callee takes the encryption the CALL offered.
        crypto: bool,
    },
}

/// Parses a CALL or ACCEPT (at least 14 bytes). `None` for another packet type, a minor below `MINOR` (Mercury 1.9.20 to 1.9.26 do not
/// connect to us: `parse_any_minor` reads them), an unknown bandwidth, or an ACCEPT with a reserved bit set.
// [@ANCHOR: mercury_connect_parse]
pub fn parse(f: &[u8]) -> Option<Connect> {
    parse_any_minor(f).filter(|c| match c {
        Connect::Call { minor, .. } | Connect::Accept { minor, .. } => *minor >= MINOR,
    })
}

/// `parse` without the minor test: a CALL or ACCEPT of any minor (the ACCEPT format is the same in every minor; the frame says
/// which it is). What a session does with a minor below `MINOR` is its own business.
// [@ANCHOR: mercury_connect_parse_any_minor]
pub fn parse_any_minor(f: &[u8]) -> Option<Connect> {
    if f.len() < CONTROL_FRAME || f[0] >> 5 != TYPE_CALL2 {
        return None;
    }
    let ext = f[0] & 0x1F;
    let minor = (ext >> 2) & 3;
    let bw_hz = bw_from_token(ext)?;
    let tx_mfsk_only = ext & 0x10 != 0;
    let session = f[1] & 0x7F;
    if f[1] & 0x80 == 0 {
        let caller = arith_decode(&f[4..14], 14)?;
        return Some(Connect::Call {
            session,
            bw_hz,
            minor,
            tx_mfsk_only,
            called_crc: u16::from_le_bytes([f[2], f[3]]),
            caller,
            crypto_offer: f[1] & 1 != 0,
        });
    }
    if f[8] & 0xE0 != 0 || f[10..14] != [0; 4] {
        return None;
    }
    Some(Connect::Accept {
        session,
        bw_hz,
        minor,
        tx_mfsk_only,
        caller_crc: u16::from_le_bytes([f[2], f[3]]),
        called_crc: u16::from_le_bytes([f[4], f[5]]),
        nonce: u16::from_le_bytes([f[6], f[7]]),
        start_rung: f[8] & 7,
        control_deaf: f[8] & 8 != 0,
        snr_db: if f[9] == 0 {
            None
        } else {
            Some(f[9] as i32 - 128)
        },
        crypto: f[8] & 0x10 != 0,
    })
}

#[cfg(test)]
#[path = "connect_tests.rs"]
mod tests;
