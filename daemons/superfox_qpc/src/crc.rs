// SPDX-License-Identifier: CC0-1.0
//! The 21-bit check of the SuperFox message and the order of the 50 information symbols.
//!
//! The CRC is the low 21 bits of Bob Jenkins' public domain `lookup3` `hashlittle` over the 47 payload symbols as
//! bytes, initial value 571.  The information symbols are: CRC bits 0..7, 7..14, 14..21, then the payload symbols
//! from the LAST to the first.  (Facts from the message layer description; this is an independent implementation.
//! It is confirmed by WSJT-X's receiver accepting the frames [`crate::sim`] makes.)

use crate::K;

/// Payload symbols in a message (329 bits).
pub const PAYLOAD: usize = 47;

// [@ANCHOR: superfox_qpc_lookup3_mix]
fn mix(a: &mut u32, b: &mut u32, c: &mut u32) {
    for (r1, r2, r3) in [(4, 6, 8), (16, 19, 4)] {
        *a = a.wrapping_sub(*c) ^ c.rotate_left(r1);
        *c = c.wrapping_add(*b);
        *b = b.wrapping_sub(*a) ^ a.rotate_left(r2);
        *a = a.wrapping_add(*c);
        *c = c.wrapping_sub(*b) ^ b.rotate_left(r3);
        *b = b.wrapping_add(*a);
    }
}

// [@ANCHOR: superfox_qpc_lookup3_finish]
fn finish(mut a: u32, mut b: u32, mut c: u32) -> u32 {
    for (x, r) in [14, 11, 25, 16, 4, 14, 24].into_iter().enumerate() {
        match x % 3 {
            0 => c = (c ^ b).wrapping_sub(b.rotate_left(r)),
            1 => a = (a ^ c).wrapping_sub(c.rotate_left(r)),
            _ => b = (b ^ a).wrapping_sub(a.rotate_left(r)),
        }
    }
    c
}

// [@ANCHOR: superfox_qpc_hashlittle]
/// `hashlittle` of lookup3, byte-at-a-time form.
pub fn hashlittle(data: &[u8], initval: u32) -> u32 {
    let start = 0xdead_beefu32
        .wrapping_add(data.len() as u32)
        .wrapping_add(initval);
    let (mut a, mut b, mut c) = (start, start, start);
    if data.is_empty() {
        return c;
    }
    let word = |t: &[u8], i: usize| {
        (0..4).fold(0u32, |w, k| {
            w | (u32::from(*t.get(i + k).unwrap_or(&0)) << (8 * k))
        })
    };
    let mut rest = data;
    while rest.len() > 12 {
        a = a.wrapping_add(word(rest, 0));
        b = b.wrapping_add(word(rest, 4));
        c = c.wrapping_add(word(rest, 8));
        mix(&mut a, &mut b, &mut c);
        rest = &rest[12..];
    }
    finish(
        a.wrapping_add(word(rest, 0)),
        b.wrapping_add(word(rest, 4)),
        c.wrapping_add(word(rest, 8)),
    )
}

// [@ANCHOR: superfox_qpc_crc21]
/// The 21-bit CRC of a payload.
pub fn crc21(payload: &[u8; PAYLOAD]) -> u32 {
    hashlittle(payload, 571) & 0x1f_ffff
}

// [@ANCHOR: superfox_qpc_info_from_payload]
/// The 50 information symbols for a payload.
pub fn info_from_payload(payload: &[u8; PAYLOAD]) -> [u8; K] {
    let crc = crc21(payload);
    let mut info = [0u8; K];
    for (i, s) in info.iter_mut().take(3).enumerate() {
        *s = ((crc >> (7 * i)) & 0x7f) as u8;
    }
    for (i, &s) in payload.iter().enumerate() {
        info[K - 1 - i] = s;
    }
    info
}

// [@ANCHOR: superfox_qpc_crc_check]
/// The payload of 50 information symbols if their CRC is right.
pub fn check(info: &[u8; K]) -> Option<[u8; PAYLOAD]> {
    let mut payload = [0u8; PAYLOAD];
    for (i, s) in payload.iter_mut().enumerate() {
        *s = info[K - 1 - i];
    }
    (info_from_payload(&payload)[..3] == info[..3]).then_some(payload)
}
