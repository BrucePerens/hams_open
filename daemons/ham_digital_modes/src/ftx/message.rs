// SPDX-License-Identifier: AGPL-3.0-or-later
//! The 77-bit FT8/FT4 message: standard calls (types 1 and 2) and free text (type 0.0)
//! (docs/references/FTX_CODEC_SPEC.md, "Message"). Nonstandard calls with hashes, DXpedition,
//! Field Day, RTTY Roundup, EU VHF and telemetry messages are not implemented yet.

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

/// Text of a 28-bit call number: a standard call, `DE`, `QRZ`, `CQ`, `CQ_nnn`, `CQ_xxxx`; a hashed
/// call is shown as `<...>`. `None` for numbers that are not valid.
// [@ANCHOR: ftx_unpack_call28]
pub fn unpack_call28(n28: u32) -> Option<String> {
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
                Some(format!("CQ_{}", t.trim_start()))
            }
            _ => None,
        };
    }
    let n = n28 - NTOKENS;
    if n < MAX22 {
        return Some("<...>".into());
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
    let (base, suffix) = match (w.strip_suffix("/R"), w.strip_suffix("/P")) {
        (Some(b), _) => (b, Some(b'R')),
        (_, Some(b)) => (b, Some(b'P')),
        _ => (w, None),
    };
    Some((pack_call28(base)?, suffix, 1))
}

// [@ANCHOR: ftx_grid_index]
fn grid_index(g: &str) -> Option<u32> {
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
fn grid_text(i: u32) -> String {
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
    let n28b = pack_call28(base2)?;
    let kind = match (ipa, suffix2) {
        (Some(x), Some(y)) if x != y => return None,
        (x, y) => x.or(y),
    };
    let tail = &rest[1..];
    let (ir, igrid) = match tail {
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
fn pack_free_text(text: &str) -> Option<[u8; 77]> {
    if text.len() > 13 || !text.chars().all(|c| FREE_TEXT.contains(c)) {
        return None;
    }
    let mut n: u128 = 0;
    for c in format!("{text:>13}").chars() {
        n = n * 42 + FREE_TEXT.chars().position(|a| a == c)? as u128;
    }
    let mut bits = [0u8; 77];
    for i in 0..71 {
        bits[i] = ((n >> (70 - i)) & 1) as u8;
    }
    Some(bits)
}

/// Pack message text (uppercased, runs of spaces collapsed) into the 77 message bits. Standard
/// call messages become type 1 or 2, anything else up to 13 characters becomes free text.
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
    pack_standard(&words).or_else(|| pack_free_text(&norm))
}

/// Text of the 77 message bits, or `None` for message types not supported yet or invalid fields.
// [@ANCHOR: ftx_unpack77]
pub fn unpack77(bits: &[u8; 77]) -> Option<String> {
    let i3 = get(bits, 74, 3);
    let n3 = get(bits, 71, 3);
    if i3 == 0 && n3 == 0 {
        let mut n: u128 = (0..71).fold(0, |a, i| (a << 1) | bits[i] as u128);
        let mut s = vec![' '; 13];
        for i in (0..13).rev() {
            s[i] = FREE_TEXT.chars().nth((n % 42) as usize)?;
            n /= 42;
        }
        return Some(s.into_iter().collect::<String>().trim().to_string());
    }
    if i3 != 1 && i3 != 2 {
        return None;
    }
    let (n28a, ipa) = (get(bits, 0, 28) as u32, get(bits, 28, 1));
    let (n28b, ipb) = (get(bits, 29, 28) as u32, get(bits, 57, 1));
    let (ir, igrid) = (get(bits, 58, 1), get(bits, 59, 15) as u32);
    let suffix = if i3 == 1 { "/R" } else { "/P" };
    let mut c1 = unpack_call28(n28a)?;
    let mut c2 = unpack_call28(n28b)?;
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
            k if k >= 5 => format!("{}{:+03}", if ir == 1 { "R" } else { "" }, k as i32 - 35),
            _ => return None,
        }
    };
    if c1.starts_with("CQ") && ir == 1 {
        return None;
    }
    Some(format!("{c1} {c2} {tail}").trim().to_string())
}
