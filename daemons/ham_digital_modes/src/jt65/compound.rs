// SPDX-License-Identifier: AGPL-3.0-or-later

//! Compound callsigns (`PFX/CALL`, `CALL/SFX`) in the 72-bit JT65, JT9 and JT4 message (docs/references/JT65_SPEC.md).
//! Common prefixes and the one-character suffixes have a number in a fixed table, carried where the grid goes ("types 2
//! and 3"); any other prefix (up to four characters) or suffix (up to three) is carried where the first callsign goes, after
//! `CQ`, `QRZ` or `DE` ("types 4 and 5"). The table is the protocol's numbering, a fact needed to interoperate.

/// Prefixes by number, from 1.
// [@ANCHOR: ham_digital_modes:jt_compound_prefixes]
const PREFIXES: &str = "1A 1S 3A 3B6 3B8 3B9 3C 3C0 3D2 3D2C 3D2R 3DA 3V 3W 3X 3Y 3YB 3YP 4J 4L 4S 4U1I 4U1U 4W 4X 5A 5B 5H \
     5N 5R 5T 5U 5V 5W 5X 5Z 6W 6Y 7O 7P 7Q 7X 8P 8Q 8R 9A 9G 9H 9J 9K 9L 9M2 9M6 9N 9Q 9U 9V 9X 9Y A2 A3 \
     A4 A5 A6 A7 A9 AP BS7 BV BV9 BY C2 C3 C5 C6 C9 CE CE0X CE0Y CE0Z CE9 CM CN CP CT CT3 CU CX CY0 CY9 \
     D2 D4 D6 DL DU E3 E4 EA EA6 EA8 EA9 EI EK EL EP ER ES ET EU EX EY EZ F FG FH FJ FK FKC FM FO FOA FOC \
     FOM FP FR FRG FRJ FRT FT5W FT5X FT5Z FW FY M MD MI MJ MM MU MW H4 H40 HA HB HB0 HC HC8 HH HI HK HK0 \
     HK0M HL HM HP HR HS HV HZ I IS IS0 J2 J3 J5 J6 J7 J8 JA JDM JDO JT JW JX JY K KG4 KH0 KH1 KH2 KH3 \
     KH4 KH5 KH5K KH6 KH7 KH8 KH9 KL KP1 KP2 KP4 KP5 LA LU LX LY LZ OA OD OE OH OH0 OJ0 OK OM ON OX OY OZ \
     P2 P4 PA PJ2 PJ7 PY PY0F PT0S PY0T PZ R1F R1M S0 S2 S5 S7 S9 SM SP ST SU SV SVA SV5 SV9 T2 T30 T31 \
     T32 T33 T5 T7 T8 T9 TA TF TG TI TI9 TJ TK TL TN TR TT TU TY TZ UA UA2 UA9 UK UN UR V2 V3 V4 V5 V6 V7 \
     V8 VE VK VK0H VK0M VK9C VK9L VK9M VK9N VK9W VK9X VP2E VP2M VP2V VP5 VP6 VP6D VP8 VP8G VP8H VP8O VP8S \
     VP9 VQ9 VR VU VU4 VU7 XE XF4 XT XU XW XX9 XZ YA YB YI YJ YK YL YN YO YS YU YV YV0 Z2 Z3 ZA ZB ZC4 \
     ZD7 ZD8 ZD9 ZF ZK1N ZK1S ZK2 ZK3 ZL ZL7 ZL8 ZL9 ZP ZS ZS8 KC4 E5";

/// One-character suffixes, numbered from 401.
const SUFFIXES: &str = "P0123456789A";

/// The first value of the `ng` field's latitude part that no message grid uses (85 degrees north and up).
const POLAR: u32 = 175;

/// The `nc1` value where `CQ`, `QRZ` and `DE` with a prefix, then the same with a suffix, start; each block is as long as
/// the gap to the next one's start.
const PREFIX_BASE: [u32; 3] = [262_178_563, 264_002_072, 265_825_581];
const SUFFIX_BASE: [u32; 3] = [267_649_090, 267_698_375, 267_747_660];
const SUFFIX_END: u32 = 267_796_944;
const LEADS: [&str; 3] = ["CQ", "QRZ", "DE"];

// [@ANCHOR: ham_digital_modes:JtCompoundExt]
#[derive(Debug, PartialEq)]
pub(super) enum Ext {
    /// A table entry: 1 to 339 a prefix, 401 to 412 a suffix.
    Table(u32),
    Prefix(String),
    Suffix(String),
}

/// Split a callsign holding one `/` into its base call and extension; `None` if the protocol cannot carry it.
// [@ANCHOR: ham_digital_modes:jt_compound_split]
pub(super) fn split(call: &str) -> Option<(&str, Ext)> {
    let (left, right) = call.split_once('/')?;
    if left.is_empty()
        || right.is_empty()
        || !call.bytes().all(|b| b == b'/' || b.is_ascii_alphanumeric())
    {
        return None;
    }
    if right.contains('/') {
        return None;
    }
    if right.len() >= 4 {
        if let Some(i) = PREFIXES.split(' ').position(|p| p == left) {
            return Some((right, Ext::Table(i as u32 + 1)));
        }
    } else if right.len() == 1 {
        if let Some(i) = SUFFIXES.find(right) {
            return Some((left, Ext::Table(401 + i as u32)));
        }
    }
    let mut prefix = left.len() <= 4;
    let mut suffix = right.len() <= 3;
    if prefix && suffix {
        prefix = right.len() >= 3;
        suffix = left.len() >= 3;
        if prefix && suffix {
            // Both could be the extension: a digit before the slash says the left part is a whole callsign's end.
            if left.ends_with(|c: char| c.is_ascii_digit()) {
                suffix = false;
            } else {
                prefix = false;
            }
        }
    }
    if prefix {
        Some((right, Ext::Prefix(left.to_string())))
    } else if suffix {
        Some((left, Ext::Suffix(right.to_string())))
    } else {
        None
    }
}

/// `text` as `width` base-37 characters (0-9, A-Z, space), padded with spaces on the right.
// [@ANCHOR: ham_digital_modes:jt_compound_base37]
fn base37(text: &str, width: usize) -> u32 {
    text.bytes()
        .map(|b| (b as char).to_digit(36).unwrap_or(36))
        .chain(std::iter::repeat(36))
        .take(width)
        .fold(0, |n, d| n * 37 + d)
}

/// The `nc1` field for `lead` (`CQ`, `QRZ` or `DE`) with a free prefix or suffix.
// [@ANCHOR: ham_digital_modes:jt_compound_lead]
pub(super) fn lead_field(lead: &str, ext: &Ext) -> Option<u32> {
    let i = LEADS.iter().position(|&l| l == lead)?;
    match ext {
        Ext::Prefix(p) => Some(PREFIX_BASE[i] + base37(p, 4)),
        Ext::Suffix(s) => Some(SUFFIX_BASE[i] + base37(s, 3)),
        Ext::Table(_) => None,
    }
}

/// The lead word and extension an `nc1` field carries, if it is one of types 4 and 5.
// [@ANCHOR: ham_digital_modes:jt_compound_read_lead]
pub(super) fn read_lead(nc1: u32) -> Option<(&'static str, Ext)> {
    if !(PREFIX_BASE[0]..=SUFFIX_END).contains(&nc1) || nc1 == 267_796_945 {
        return None;
    }
    let bases = PREFIX_BASE.iter().chain(&SUFFIX_BASE);
    let (block, base) = bases.enumerate().filter(|(_, &b)| b <= nc1).last()?;
    let width = if block < 3 { 4 } else { 3 };
    let mut n = nc1 - base;
    let mut text = vec![' '; width];
    for c in text.iter_mut().rev() {
        *c = char::from_digit(n % 37, 36).map_or(' ', |c| c.to_ascii_uppercase());
        n /= 37;
    }
    let text: String = text.into_iter().collect::<String>().trim().to_string();
    let ext = if block < 3 {
        Ext::Prefix(text)
    } else {
        Ext::Suffix(text)
    };
    Some((LEADS[block % 3], ext))
}

/// The `ng` field for table number `k` on the first callsign, or on the second.
// [@ANCHOR: ham_digital_modes:jt_compound_grid_field]
pub(super) fn grid_field(k: u32, second: bool) -> u32 {
    let k = k + if second { 450 } else { 0 } - 1;
    (k / 5) * 180 + POLAR + k % 5
}

/// The table number an `ng` field carries, and whether it belongs to the second callsign.
// [@ANCHOR: ham_digital_modes:jt_compound_read_grid]
pub(super) fn read_grid_field(ng: u32) -> Option<(u32, bool)> {
    if ng >= 180 * 180 || ng % 180 < POLAR {
        return None;
    }
    let k = (ng / 180) * 5 + ng % 180 - POLAR + 1;
    Some(if k > 450 { (k - 450, true) } else { (k, false) })
}

/// `base` with its extension written on it; `None` for a table number that names nothing.
// [@ANCHOR: ham_digital_modes:jt_compound_join]
pub(super) fn join(base: &str, ext: &Ext) -> Option<String> {
    Some(match ext {
        Ext::Prefix(p) => format!("{p}/{base}"),
        Ext::Suffix(s) => format!("{base}/{s}"),
        Ext::Table(k @ 401..) => {
            let c = SUFFIXES.chars().nth(*k as usize - 401)?;
            format!("{base}/{c}")
        }
        Ext::Table(k) => {
            let p = PREFIXES.split(' ').nth((*k as usize).checked_sub(1)?)?;
            format!("{p}/{base}")
        }
    })
}
