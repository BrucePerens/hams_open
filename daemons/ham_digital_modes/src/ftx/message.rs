// SPDX-License-Identifier: AGPL-3.0-or-later
//! The 77-bit FT8/FT4 message (docs/references/FTX_CODEC_SPEC.md, "Message"): free text (0.0),
//! DXpedition (0.1), Field Day (0.3, 0.4), telemetry (0.5), standard calls (types 1 and 2), RTTY
//! Roundup (3), nonstandard calls with a 12-bit hash (4) and EU VHF (5). WSPR-in-FT8 (0.6) is not
//! implemented.

use super::hash::{call_n58, hash_call, Hashes};
use super::sections::{ARRL_SECTIONS, RTTY_MULTIPLIERS};

const NTOKENS: u32 = 2_063_592;
const MAX22: u32 = 4_194_304;
const MAXGRID4: u32 = 32_400;
const FREE_TEXT: &str = " 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+-./?";

// [@ANCHOR: ftx_put]
fn put(bits: &mut [u8; 77], pos: usize, len: usize, v: u64) {
    for i in 0..len {
        bits[pos + i] = ((v >> (len - 1 - i)) & 1) as u8;
    }
}

// [@ANCHOR: ftx_get]
fn get(bits: &[u8; 77], pos: usize, len: usize) -> u64 {
    (0..len).fold(0, |a, i| (a << 1) | bits[pos + i] as u64)
}

/// Standard call to its 28-bit number (call area digit at position 2 or 3, no leading Q).
// [@ANCHOR: ftx_pack_call28]
pub fn pack_call28(call: &str) -> Option<u32> {
    let b = call.as_bytes();
    let n = b.len();
    if !(3..=6).contains(&n) || b[0] == b'Q' {
        return None;
    }
    if !b
        .iter()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return None;
    }
    let iarea = (1..n).rev().find(|&i| b[i].is_ascii_digit())? + 1;
    if iarea != 2 && iarea != 3 {
        return None;
    }
    if !b[..iarea - 1].iter().any(|c| c.is_ascii_uppercase())
        || !b[iarea..].iter().all(|c| c.is_ascii_uppercase())
        || n - iarea > 3
    {
        return None;
    }
    let mut f = [b' '; 6];
    if iarea == 2 {
        f[1..1 + n].copy_from_slice(b);
    } else {
        f[..n].copy_from_slice(b);
    }
    let a1 = " 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let a4 = " ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let idx = |a: &str, c: u8| a.bytes().position(|x| x == c).map(|p| p as u32);
    let v = 36 * 10 * 27 * 27 * 27 * idx(a1, f[0])?
        + 10 * 27 * 27 * 27 * idx(&a1[1..], f[1])?
        + 27 * 27 * 27 * idx("0123456789", f[2])?
        + 27 * 27 * idx(a4, f[3])?
        + 27 * idx(a4, f[4])?
        + idx(a4, f[5])?;
    Some(v + NTOKENS + MAX22)
}

/// Text of a 28-bit call number with no hash table: see `unpack_call28_with`.
// [@ANCHOR: ftx_unpack_call28]
pub fn unpack_call28(n28: u32) -> Option<String> {
    unpack_call28_with(n28, &Hashes::default())
}

/// Text of a 28-bit call number: a standard call, `DE`, `QRZ`, `CQ`, `CQ_nnn`, `CQ_xxxx`; a hashed
/// call is `<CALL>` if `hashes` knows it, else `<...>`. `None` for numbers that are not valid.
// [@ANCHOR: ftx_unpack_call28_with]
pub fn unpack_call28_with(n28: u32, hashes: &Hashes) -> Option<String> {
    if n28 < NTOKENS {
        return match n28 {
            0 => Some("DE".into()),
            1 => Some("QRZ".into()),
            2 => Some("CQ".into()),
            3..=1002 => Some(format!("CQ_{:03}", n28 - 3)),
            1003..=532_443 => {
                let mut n = n28 - 1003;
                let mut s = [b' '; 4];
                for i in (0..4).rev() {
                    let d = (n % 27) as u8;
                    s[i] = if d == 0 { b' ' } else { b'A' + d - 1 };
                    n /= 27;
                }
                let t = String::from_utf8(s.to_vec()).ok()?;
                let t = t.trim();
                if t.contains(' ') {
                    return None;
                }
                Some(format!("CQ_{t}"))
            }
            // Unassigned numbers below the hash space look up no hash and show as unknown.
            _ => Some("<...>".into()),
        };
    }
    let n = n28 - NTOKENS;
    if n < MAX22 {
        return Some(hashes.get22(n));
    }
    let mut v = n - MAX22;
    let a1 = " 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ".as_bytes();
    let a4 = " ABCDEFGHIJKLMNOPQRSTUVWXYZ".as_bytes();
    let mut d = [0u32; 6];
    for (i, m) in [27u32, 27, 27, 10, 36, 37].iter().enumerate() {
        d[5 - i] = v % m;
        v /= m;
    }
    if v != 0 {
        return None;
    }
    let f = [
        a1[d[0] as usize],
        a1[1 + d[1] as usize],
        b'0' + d[2] as u8,
        a4[d[3] as usize],
        a4[d[4] as usize],
        a4[d[5] as usize],
    ];
    let call = String::from_utf8(f.to_vec()).ok()?.trim().to_string();
    (pack_call28(&call) == Some(n28)).then_some(call)
}

/// First word(s) to a call number: a call, `DE`, `QRZ`, `CQ`, `CQ nnn` or `CQ xxxx`.
// [@ANCHOR: ftx_call_field]
fn call_field(words: &[&str]) -> Option<(u32, Option<u8>, usize)> {
    // Returns (n28, '/R' or '/P' suffix, words_used).
    let w = words[0];
    if w == "CQ" && words.len() >= 3 {
        let m = words[1];
        if m.len() == 3 && m.bytes().all(|c| c.is_ascii_digit()) {
            return Some((3 + m.parse::<u32>().ok()?, None, 2));
        }
        if (1..=4).contains(&m.len()) && m.bytes().all(|c| c.is_ascii_uppercase()) {
            let mut v = 0u32;
            for c in format!("{m:>4}").bytes() {
                v = v * 27 + if c == b' ' { 0 } else { (c - b'A' + 1) as u32 };
            }
            return Some((3 + 1000 + v, None, 2));
        }
    }
    match w {
        "DE" => return Some((0, None, 1)),
        "QRZ" => return Some((1, None, 1)),
        "CQ" => return Some((2, None, 1)),
        _ => {}
    }
    if is_hash_token(w) {
        return Some((hash_c28(w)?, None, 1));
    }
    let (base, suffix) = match (w.strip_suffix("/R"), w.strip_suffix("/P")) {
        (Some(b), _) => (b, Some(b'R')),
        (_, Some(b)) => (b, Some(b'P')),
        _ => (w, None),
    };
    Some((pack_call28(base)?, suffix, 1))
}

// [@ANCHOR: ftx_grid_index]
pub(crate) fn grid_index(g: &str) -> Option<u32> {
    let b = g.as_bytes();
    if b.len() != 4 || !(b'A'..=b'R').contains(&b[0]) || !(b'A'..=b'R').contains(&b[1]) {
        return None;
    }
    if !b[2].is_ascii_digit() || !b[3].is_ascii_digit() {
        return None;
    }
    Some(
        (((b[0] - b'A') as u32 * 18 + (b[1] - b'A') as u32) * 10 + (b[2] - b'0') as u32) * 10
            + (b[3] - b'0') as u32,
    )
}

// [@ANCHOR: ftx_grid_text]
pub(crate) fn grid_text(i: u32) -> String {
    let (d2, r) = (i % 10, i / 10);
    let (d1, r) = (r % 10, r / 10);
    format!(
        "{}{}{}{}",
        (b'A' + (r / 18) as u8) as char,
        (b'A' + (r % 18) as u8) as char,
        d1,
        d2
    )
}

// [@ANCHOR: ftx_report]
fn report(w: &str) -> Option<u32> {
    let b = w.as_bytes();
    if b.len() != 3
        || (b[0] != b'+' && b[0] != b'-')
        || !b[1].is_ascii_digit()
        || !b[2].is_ascii_digit()
    {
        return None;
    }
    let v: i32 = w.parse().ok()?;
    (-30..=32).contains(&v).then(|| (v + 35) as u32)
}

/// Pack a standard (type 1/2) message: `call1 call2 [R] [grid | report | RRR | RR73 | 73]`.
// [@ANCHOR: ftx_pack_standard]
fn pack_standard(words: &[&str]) -> Option<[u8; 77]> {
    let (n28a, ipa, used) = call_field(words)?;
    let rest = &words[used..];
    if rest.is_empty() {
        return None;
    }
    let call2 = rest[0];
    let (base2, suffix2) = match (call2.strip_suffix("/R"), call2.strip_suffix("/P")) {
        (Some(b), _) => (b, Some(b'R')),
        (_, Some(b)) => (b, Some(b'P')),
        _ => (call2, None),
    };
    let n28b = if is_hash_token(call2) {
        hash_c28(call2)?
    } else {
        pack_call28(base2)?
    };
    let kind = match (ipa, suffix2) {
        (Some(x), Some(y)) if x != y => return None,
        (x, y) => x.or(y),
    };
    let tail = &rest[1..];
    // After CQ (any form) a standard message carries only a grid, or nothing; `RR73` there is
    // the grid RR73 and the rest (`CQ K1ABC -05`, `CQ K1ABC RRR`) goes out as free text, as in
    // WSJT-X.
    let cq = (2..NTOKENS).contains(&n28a);
    let (ir, igrid) = match tail {
        [t] if cq => (0, grid_index(t)?),
        _ if cq && !tail.is_empty() => return None,
        [] => (0, MAXGRID4 + 1),
        ["RRR"] => (0, MAXGRID4 + 2),
        ["RR73"] => (0, MAXGRID4 + 3),
        ["73"] => (0, MAXGRID4 + 4),
        [t] => match (
            report(t),
            grid_index(t),
            t.strip_prefix('R').and_then(report),
        ) {
            (Some(r), _, _) => (0, MAXGRID4 + r),
            (_, Some(g), _) => (0, g),
            (_, _, Some(r)) => (1, MAXGRID4 + r),
            _ => return None,
        },
        ["R", t] => match (report(t), grid_index(t)) {
            (Some(r), _) => (1, MAXGRID4 + r),
            (_, Some(g)) => (1, g),
            _ => return None,
        },
        _ => return None,
    };
    if n28a == 2 && ir == 1 {
        return None;
    }
    let i3 = if kind == Some(b'P') { 2 } else { 1 };
    let mut bits = [0u8; 77];
    put(&mut bits, 0, 28, n28a as u64);
    put(&mut bits, 28, 1, ipa.is_some() as u64);
    put(&mut bits, 29, 28, n28b as u64);
    put(&mut bits, 57, 1, suffix2.is_some() as u64);
    put(&mut bits, 58, 1, ir);
    put(&mut bits, 59, 15, igrid as u64);
    put(&mut bits, 74, 3, i3);
    Some(bits)
}

/// Free text: up to 13 characters of ` 0-9A-Z+-./?`, as a base-42 number in 71 bits, right-justified.
// [@ANCHOR: ftx_pack_free_text]
pub(crate) fn pack_free_text(text: &str) -> Option<[u8; 77]> {
    if text.len() > 13 || !text.chars().all(|c| FREE_TEXT.contains(c)) {
        return None;
    }
    let mut n: u128 = 0;
    for c in format!("{text:>13}").chars() {
        n = n * 42 + FREE_TEXT.chars().position(|a| a == c)? as u128;
    }
    let mut bits = [0u8; 77];
    for (i, bit) in bits.iter_mut().enumerate().take(71) {
        *bit = ((n >> (70 - i)) & 1) as u8;
    }
    Some(bits)
}

// [@ANCHOR: ftx_is_hash_token]
fn is_hash_token(w: &str) -> bool {
    let n = w.len();
    (5..=13).contains(&n)
        && w.starts_with('<')
        && w.ends_with('>')
        && !w[1..n - 1].contains(['<', '>'])
}

/// The call inside `<...>`.
// [@ANCHOR: ftx_hash_inner]
fn hash_inner(w: &str) -> &str {
    &w[1..w.len() - 1]
}

/// c28 number of a hashed call: the token space above the specials plus its 22-bit hash.
// [@ANCHOR: ftx_hash_c28]
fn hash_c28(call: &str) -> Option<u32> {
    let c = if is_hash_token(call) {
        hash_inner(call)
    } else {
        call
    };
    Some(NTOKENS + hash_call(c, 22)?)
}

/// A standard-shaped call (type 1/2 can carry it as a 28-bit number).
// [@ANCHOR: ftx_is_standard_call]
fn is_standard_call(w: &str) -> bool {
    pack_call28(w).is_some()
}

/// A call as a c28 slot of the contest and DXpedition types: a standard call, or a nonstandard
/// one with one inner slash. `<hash>` tokens only when `allow_hash`.
// [@ANCHOR: ftx_call_slot]
fn call_slot(w: &str, allow_hash: bool) -> bool {
    let n = w.len();
    if !(3..=13).contains(&n) {
        return false;
    }
    if is_hash_token(w) {
        return allow_hash;
    }
    if !w
        .bytes()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'/')
    {
        return false;
    }
    if is_standard_call(w) {
        return true;
    }
    match w.find('/') {
        Some(p) => p >= 1 && p < n - 1 && !w[p + 1..].contains('/'),
        None => false,
    }
}

/// c28 number of a call slot: standard call, explicit `<hash>`, or (when `auto`) any other call by
/// its 22-bit hash.
// [@ANCHOR: ftx_lower_c28]
fn lower_c28(w: &str, auto: bool) -> Option<u32> {
    if is_hash_token(w) {
        return hash_c28(w);
    }
    if let Some(n) = pack_call28(w) {
        return Some(n);
    }
    auto.then(|| hash_c28(w)).flatten().map(|n| n & 0x0FFF_FFFF)
}

// [@ANCHOR: ftx_parse_uint]
fn parse_uint(t: &str) -> Option<u32> {
    (!t.is_empty() && t.bytes().all(|c| c.is_ascii_digit()))
        .then(|| t.parse().ok())
        .flatten()
}

// [@ANCHOR: ftx_grid6_index]
fn grid6_index(g: &str) -> Option<u32> {
    let b = g.as_bytes();
    if b.len() != 6 || !(b'A'..=b'X').contains(&b[4]) || !(b'A'..=b'X').contains(&b[5]) {
        return None;
    }
    Some(grid_index(&g[..4])? * 576 + (b[4] - b'A') as u32 * 24 + (b[5] - b'A') as u32)
}

// [@ANCHOR: ftx_grid6_text]
fn grid6_text(i: u32) -> Option<String> {
    let (g4, r) = (i / 576, i % 576);
    if g4 >= 32400 {
        return None;
    }
    Some(format!(
        "{}{}{}",
        grid_text(g4),
        (b'A' + (r / 24) as u8) as char,
        (b'A' + (r % 24) as u8) as char
    ))
}

/// DXpedition (0.1): `CALL1 RR73; CALL2 <HASHCALL> -08`.
// [@ANCHOR: ftx_pack_dxpedition]
fn pack_dxpedition(w: &[&str]) -> Option<[u8; 77]> {
    if w.len() != 5 || w[1] != "RR73;" {
        return None;
    }
    if !call_slot(w[0], false) || !call_slot(w[2], false) || !is_hash_token(w[3]) {
        return None;
    }
    let r = w[4].as_bytes();
    if r.len() != 3
        || (r[0] != b'+' && r[0] != b'-')
        || !r[1].is_ascii_digit()
        || !r[2].is_ascii_digit()
    {
        return None;
    }
    let v: i32 = w[4].parse().ok()?;
    if !(-30..=32).contains(&v) {
        return None;
    }
    let n5 = (v + 30) / 2;
    if 2 * n5 - 30 != v {
        return None;
    }
    let mut bits = [0u8; 77];
    put(&mut bits, 0, 28, lower_c28(w[0], true)? as u64);
    put(&mut bits, 28, 28, lower_c28(w[2], true)? as u64);
    put(&mut bits, 56, 10, hash_call(hash_inner(w[3]), 10)? as u64);
    put(&mut bits, 66, 5, n5 as u64);
    put(&mut bits, 71, 3, 1);
    Some(bits)
}

/// Field Day (0.3, 0.4): `CALL1 CALL2 [R] 16A EMA`.
// [@ANCHOR: ftx_pack_field_day]
fn pack_field_day(w: &[&str]) -> Option<[u8; 77]> {
    if !(4..=5).contains(&w.len()) {
        return None;
    }
    let isec = ARRL_SECTIONS.iter().position(|s| *s == w[w.len() - 1])? + 1;
    if !call_slot(w[0], false) || !call_slot(w[1], false) {
        return None;
    }
    let ir = (w.len() == 5) as u64;
    if ir == 1 && w[2] != "R" {
        return None;
    }
    let x = w[w.len() - 2];
    let n = x.len();
    if n < 2 || (n > 2 && x.starts_with('0')) {
        return None;
    }
    let ntx = parse_uint(&x[..n - 1])?;
    let class = (x.as_bytes()[n - 1] as i32 - b'A' as i32) as i64;
    if !(1..=32).contains(&ntx) || !(0..=5).contains(&class) {
        return None;
    }
    let (n3, intx) = if ntx > 16 {
        (4, ntx - 17)
    } else {
        (3, ntx - 1)
    };
    let mut bits = [0u8; 77];
    put(&mut bits, 0, 28, lower_c28(w[0], true)? as u64);
    put(&mut bits, 28, 28, lower_c28(w[1], true)? as u64);
    put(&mut bits, 56, 1, ir);
    put(&mut bits, 57, 4, intx as u64);
    put(&mut bits, 61, 3, class as u64);
    put(&mut bits, 64, 7, isec as u64);
    put(&mut bits, 71, 3, n3);
    Some(bits)
}

/// Telemetry (0.5): a single word of up to 18 hex digits, the first 23 bits then 24 and 24.
// [@ANCHOR: ftx_pack_telemetry]
fn pack_telemetry(w: &[&str]) -> Option<[u8; 77]> {
    if w.len() != 1
        || w[0].len() > 18
        || !w[0].bytes().all(|c| matches!(c, b'0'..=b'9' | b'A'..=b'F'))
    {
        return None;
    }
    let t = format!("{:0>18}", w[0]);
    let g: Vec<u64> = (0..3)
        .map(|i| u64::from_str_radix(&t[6 * i..6 * i + 6], 16).unwrap())
        .collect();
    if g[0] >= 1 << 23 {
        return None;
    }
    let mut bits = [0u8; 77];
    put(&mut bits, 0, 23, g[0]);
    put(&mut bits, 23, 24, g[1]);
    put(&mut bits, 47, 24, g[2]);
    put(&mut bits, 71, 3, 5);
    Some(bits)
}

/// RTTY Roundup (3): `[TU;] CALL1 CALL2 [R] 579 MA|0013`.
// [@ANCHOR: ftx_pack_rtty]
fn pack_rtty(w: &[&str]) -> Option<[u8; 77]> {
    if !(4..=6).contains(&w.len()) {
        return None;
    }
    let itu = (w[0] == "TU;") as usize;
    let ir = (w.get(2 + itu) == Some(&"R")) as usize;
    let ri = 2 + itu + ir;
    if ri + 2 != w.len() {
        return None;
    }
    if !call_slot(w[itu], false) || !call_slot(w[itu + 1], false) {
        return None;
    }
    let r = w[ri].as_bytes();
    if r.len() != 3 || r[0] != b'5' || !(b'2'..=b'9').contains(&r[1]) || r[2] != b'9' {
        return None;
    }
    let x = w[ri + 1];
    let nexch = match parse_uint(x) {
        Some(n) if x.len() == 4 && (1..=7999).contains(&n) => n,
        _ => 8000 + RTTY_MULTIPLIERS.iter().position(|m| *m == x)? as u32 + 1,
    };
    let mut bits = [0u8; 77];
    put(&mut bits, 0, 1, itu as u64);
    put(&mut bits, 1, 28, lower_c28(w[itu], true)? as u64);
    put(&mut bits, 29, 28, lower_c28(w[itu + 1], true)? as u64);
    put(&mut bits, 57, 1, ir as u64);
    put(&mut bits, 58, 3, (r[1] - b'2') as u64);
    put(&mut bits, 61, 13, nexch as u64);
    put(&mut bits, 74, 3, 3);
    Some(bits)
}

/// The 11-character right-justified base-38 number of a nonstandard call.
// [@ANCHOR: ftx_c11_n58]
fn c11_n58(c: &str) -> Option<u64> {
    call_n58(&format!("{c:>11}"))
}

/// Nonstandard call (4): one call too long or odd for 28 bits, the other as a 12-bit hash.
/// `<HASH> CALL [RRR|RR73|73]`, `CALL <HASH> [..]`, or `CQ CALL`.
// [@ANCHOR: ftx_pack_nonstandard]
fn pack_nonstandard(w: &[&str]) -> Option<[u8; 77]> {
    if !(2..=3).contains(&w.len()) {
        return None;
    }
    let ok11 = |c: &str| {
        (1..=11).contains(&c.len())
            && c.bytes()
                .all(|b| b == b'/' || b.is_ascii_uppercase() || b.is_ascii_digit())
    };
    let (hash, c11, iflip, icq, tail_at) = if w[0] == "CQ" {
        if w.len() != 2
            || is_hash_token(w[1])
            || w[1].len() < 5
            || !ok11(w[1])
            || is_standard_call(w[1])
        {
            return None;
        }
        (w[1], w[1], 0, 1, 2)
    } else {
        let (h1, h2) = (is_hash_token(w[0]), is_hash_token(w[1]));
        if h1 == h2 {
            return None;
        }
        let (h, c, f) = if h1 {
            (hash_inner(w[0]), w[1], 0)
        } else {
            (hash_inner(w[1]), w[0], 1)
        };
        if !ok11(c) || is_standard_call(c) {
            return None;
        }
        (h, c, f, 0, 2)
    };
    let nrpt = match w.get(tail_at) {
        None => 0,
        Some(&"RRR") => 1,
        Some(&"RR73") => 2,
        Some(&"73") => 3,
        Some(_) => return None,
    };
    let mut bits = [0u8; 77];
    put(&mut bits, 0, 12, hash_call(hash, 12)? as u64);
    put(&mut bits, 12, 58, c11_n58(c11)?);
    put(&mut bits, 70, 1, iflip);
    put(&mut bits, 71, 2, if icq == 1 { 0 } else { nrpt });
    put(&mut bits, 73, 1, icq);
    put(&mut bits, 74, 3, 4);
    Some(bits)
}

/// EU VHF (5): `<CALL1> <CALL2> [R] 590003 IO91NP`.
// [@ANCHOR: ftx_pack_eu_vhf]
fn pack_eu_vhf(w: &[&str]) -> Option<[u8; 77]> {
    if !(4..=5).contains(&w.len()) || !is_hash_token(w[0]) || !is_hash_token(w[1]) {
        return None;
    }
    let ir = (w.len() == 5) as u64;
    if ir == 1 && w[2] != "R" {
        return None;
    }
    let x = w[w.len() - 2];
    let nx = if x.len() == 6 {
        parse_uint(x)?
    } else {
        return None;
    };
    if !(520_001..=592_047).contains(&nx) {
        return None;
    }
    let serial = nx % 10_000;
    if !(1..=2047).contains(&serial) {
        return None;
    }
    let g = grid6_index(w[w.len() - 1])?;
    let mut bits = [0u8; 77];
    put(&mut bits, 0, 12, hash_call(hash_inner(w[0]), 12)? as u64);
    put(&mut bits, 12, 22, hash_call(hash_inner(w[1]), 22)? as u64);
    put(&mut bits, 34, 1, ir);
    put(&mut bits, 35, 3, (nx / 10_000 - 52) as u64);
    put(&mut bits, 38, 11, serial as u64);
    put(&mut bits, 49, 25, g as u64);
    put(&mut bits, 74, 3, 5);
    Some(bits)
}

/// Pack message text (uppercased, runs of spaces collapsed) into the 77 message bits, trying the
/// message types in WSJT-X's order: DXpedition, Field Day, telemetry, standard calls, RTTY Roundup,
/// nonstandard call, EU VHF, and finally free text up to 13 characters.
// [@ANCHOR: ftx_pack77]
pub fn pack77(text: &str) -> Option<[u8; 77]> {
    let norm = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
    let words: Vec<&str> = norm.split(' ').collect();
    if norm.is_empty() {
        return None;
    }
    if !matches!(words[0], "CQ" | "DE" | "QRZ") {
        if let Some(b) = pack_dxpedition(&words).or_else(|| pack_field_day(&words)) {
            return Some(b);
        }
        if let Some(b) = pack_telemetry(&words) {
            return Some(b);
        }
    }
    pack_standard(&words)
        .or_else(|| pack_rtty(&words))
        .or_else(|| pack_nonstandard(&words))
        .or_else(|| pack_eu_vhf(&words))
        .or_else(|| pack_free_text(&norm))
}

/// `+12` / `-08` style report; values of 100 and above print without a sign.
// [@ANCHOR: ftx_snr_text]
fn snr_text(v: i32) -> String {
    if v >= 100 {
        v.to_string()
    } else {
        format!("{v:+03}")
    }
}

// [@ANCHOR: ftx_unpack_exchange]
fn exchange(c1: &str, c2: &str, ir: u64, x: &str) -> String {
    format!("{c1} {c2} {}{x}", if ir == 1 { "R " } else { "" })
}

/// Text of the 77 message bits with no hash table: see `unpack77_with`.
// [@ANCHOR: ftx_unpack77]
pub fn unpack77(bits: &[u8; 77]) -> Option<String> {
    unpack77_with(bits, &mut Hashes::default())
}

/// Text of the 77 message bits, resolving hashed calls through `hashes` and adding the calls this
/// message reveals to it. `None` for WSPR-in-FT8 (0.6), unassigned types, and invalid fields.
// [@ANCHOR: ftx_unpack77_with]
pub fn unpack77_with(bits: &[u8; 77], hashes: &mut Hashes) -> Option<String> {
    let msg = match (get(bits, 74, 3), get(bits, 71, 3)) {
        (0, 0) => unpack_free_text(bits)?,
        (0, 1) => unpack_dxpedition(bits, hashes)?,
        (0, 3) | (0, 4) => unpack_field_day(bits, hashes)?,
        (0, 5) => format!(
            "{:06X}{:06X}{:06X}",
            get(bits, 0, 23),
            get(bits, 23, 24),
            get(bits, 47, 24)
        ),
        (1, _) | (2, _) => unpack_standard(bits, hashes)?,
        (3, _) => unpack_rtty(bits, hashes)?,
        (4, _) => unpack_nonstandard(bits, hashes)?,
        (5, _) => unpack_eu_vhf(bits, hashes)?,
        _ => return None,
    };
    (!msg.starts_with("CQ <")).then_some(msg)
}

// [@ANCHOR: ftx_unpack_free_text]
pub(crate) fn unpack_free_text(bits: &[u8; 77]) -> Option<String> {
    let mut n: u128 = (0..71).fold(0, |a, i| (a << 1) | bits[i] as u128);
    let mut s = vec![' '; 13];
    for i in (0..13).rev() {
        s[i] = FREE_TEXT.chars().nth((n % 42) as usize)?;
        n /= 42;
    }
    let t = s.into_iter().collect::<String>().trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// A call number that must be a real call (not DE/QRZ/CQ).
// [@ANCHOR: ftx_real_call]
fn real_call(n28: u32, h: &Hashes) -> Option<String> {
    if n28 <= 2 {
        return None;
    }
    unpack_call28_with(n28, h)
}

// [@ANCHOR: ftx_unpack_dxpedition]
fn unpack_dxpedition(bits: &[u8; 77], h: &Hashes) -> Option<String> {
    let c1 = real_call(get(bits, 0, 28) as u32, h)?;
    let c2 = real_call(get(bits, 28, 28) as u32, h)?;
    let c3 = h.get10(get(bits, 56, 10) as u32);
    let rpt = 2 * get(bits, 66, 5) as i32 - 30;
    Some(format!("{c1} RR73; {c2} {c3} {}", snr_text(rpt)))
}

// [@ANCHOR: ftx_unpack_field_day]
fn unpack_field_day(bits: &[u8; 77], h: &Hashes) -> Option<String> {
    let c1 = real_call(get(bits, 0, 28) as u32, h)?;
    let c2 = real_call(get(bits, 28, 28) as u32, h)?;
    let isec = get(bits, 64, 7) as usize;
    let sec = ARRL_SECTIONS.get(isec.checked_sub(1)?)?;
    let ntx = get(bits, 57, 4) + 1 + if get(bits, 71, 3) == 4 { 16 } else { 0 };
    let class = (b'A' + get(bits, 61, 3) as u8) as char;
    Some(exchange(
        &c1,
        &c2,
        get(bits, 56, 1),
        &format!("{ntx}{class} {sec}"),
    ))
}

// [@ANCHOR: ftx_unpack_standard]
fn unpack_standard(bits: &[u8; 77], hashes: &mut Hashes) -> Option<String> {
    let i3 = get(bits, 74, 3);
    let (n28a, ipa) = (get(bits, 0, 28) as u32, get(bits, 28, 1));
    let (n28b, ipb) = (get(bits, 29, 28) as u32, get(bits, 57, 1));
    let (ir, igrid) = (get(bits, 58, 1), get(bits, 59, 15) as u32);
    let suffix = if i3 == 1 { "/R" } else { "/P" };
    let mut c1 = unpack_call28_with(n28a, hashes)?;
    let mut c2 = unpack_call28_with(n28b, hashes)?;
    if c1.len() >= 3 && ipa == 1 && !c1.starts_with("CQ_") && !c1.starts_with('<') {
        c1.push_str(suffix);
    }
    if c2.len() >= 3 && ipb == 1 && !c2.starts_with('<') {
        c2.push_str(suffix);
    }
    let c1 = c1.replacen("CQ_", "CQ ", 1);
    let r = if ir == 1 { "R " } else { "" };
    let tail = if igrid <= 32399 {
        format!("{r}{}", grid_text(igrid))
    } else {
        match igrid - MAXGRID4 {
            1 => String::new(),
            2 => "RRR".into(),
            3 => "RR73".into(),
            4 => "73".into(),
            k if k >= 5 => {
                let mut v = k as i32 - 35;
                if v > 50 {
                    v -= 101;
                }
                format!("{}{}", if ir == 1 { "R" } else { "" }, snr_text(v))
            }
            _ => return None,
        }
    };
    if c1.starts_with("CQ") && ir == 1 {
        return None;
    }
    for c in [&c1, &c2] {
        if !c.starts_with('<')
            && !matches!(c.as_str(), "DE" | "QRZ" | "CQ")
            && !c.starts_with("CQ ")
        {
            hashes.save(c);
        }
    }
    Some(format!("{c1} {c2} {tail}").trim().to_string())
}

// [@ANCHOR: ftx_unpack_rtty]
fn unpack_rtty(bits: &[u8; 77], h: &Hashes) -> Option<String> {
    let c1 = unpack_call28_with(get(bits, 1, 28) as u32, h)?;
    let c2 = unpack_call28_with(get(bits, 29, 28) as u32, h)?;
    let rpt = format!("5{}9", get(bits, 58, 3) + 2);
    let nexch = get(bits, 61, 13) as usize;
    let x = if nexch > 8000 {
        RTTY_MULTIPLIERS.get(nexch - 8001)?.to_string()
    } else if (1..=7999).contains(&nexch) {
        format!("{nexch:04}")
    } else {
        return None;
    };
    let body = exchange(&c1, &c2, get(bits, 57, 1), &format!("{rpt} {x}"));
    Some(if get(bits, 0, 1) == 1 {
        format!("TU; {body}")
    } else {
        body
    })
}

// [@ANCHOR: ftx_unpack_nonstandard]
fn unpack_nonstandard(bits: &[u8; 77], hashes: &mut Hashes) -> Option<String> {
    let hash = hashes.get12(get(bits, 0, 12) as u32);
    let mut n = get(bits, 12, 58);
    let mut c = [b' '; 11];
    for i in (0..11).rev() {
        c[i] = b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ/"[(n % 38) as usize];
        n /= 38;
    }
    let c11 = String::from_utf8(c.to_vec()).ok()?.trim().to_string();
    let (iflip, nrpt, icq) = (get(bits, 70, 1), get(bits, 71, 2), get(bits, 73, 1));
    let (c1, c2) = if iflip == 0 {
        (hash, c11.clone())
    } else {
        (c11.clone(), hash)
    };
    hashes.save(&c11);
    if icq == 1 {
        return Some(format!("CQ {c2}"));
    }
    let tail = ["", " RRR", " RR73", " 73"][nrpt as usize];
    Some(format!("{c1} {c2}{tail}"))
}

// [@ANCHOR: ftx_unpack_eu_vhf]
fn unpack_eu_vhf(bits: &[u8; 77], h: &Hashes) -> Option<String> {
    let c1 = h.get12(get(bits, 0, 12) as u32);
    let c2 = h.get22(get(bits, 12, 22) as u32);
    if get(bits, 38, 11) == 0 {
        return None;
    }
    let x = format!("{}{:04}", 52 + get(bits, 35, 3), get(bits, 38, 11));
    let g = grid6_text(get(bits, 49, 25) as u32)?;
    Some(exchange(&c1, &c2, get(bits, 34, 1), &format!("{x} {g}")))
}
