// SPDX-License-Identifier: AGPL-3.0-or-later
//! JTTY source atoms: the 34-bit frame payload (docs/references/JTTY_SPEC.md sections 4 and 6).
//!
//! A payload is held in a `u64` whose low 34 bits are bits 1..34 of the spec, bit 1 being the most
//! significant. Bits 1-32 are the grammar word, bit 33 is reserved (zero), bit 34 is the EOM flag.

/// Spec section 4.2: the TEXT5 alphabet; the index in this string is the 6-bit character code.
pub const TEXT5_ALPHABET: &str =
    "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ +-./?!\"#$%,&*()_'=[]{}<>|:;";

/// Spec section 6: CONTROL phrases by id.
pub const CONTROL_PHRASES: [&str; 18] = [
    "AGN?", "CALL?", "AGN CALL", "NR?", "AGN NR", "EXCH?", "STATE?", "SECTION?", "ZONE?", "GRID?",
    "RPRT?", "QSL TU", "TU", "QRZ?", "QSO B4", "WAIT", "NIL?", "OK?",
];

/// Spec section 6: ARRL section registry, index 1..=86 is element `index - 1`.
pub const ARRL_SECTIONS: [&str; 86] = [
    "AB", "AK", "AL", "AR", "AZ", "BC", "CO", "CT", "DE", "EB", "EMA", "ENY", "EPA", "EWA", "GA",
    "GH", "IA", "ID", "IL", "IN", "KS", "KY", "LA", "LAX", "NS", "MB", "MDC", "ME", "MI", "MN",
    "MO", "MS", "MT", "NC", "ND", "NE", "NFL", "NH", "NL", "NLI", "NM", "NNJ", "NNY", "TER", "NTX",
    "NV", "OH", "OK", "ONE", "ONN", "ONS", "OR", "ORG", "PAC", "PR", "QC", "RI", "SB", "SC", "SCV",
    "SD", "SDG", "SF", "SFL", "SJV", "SK", "SNJ", "STX", "SV", "TN", "UT", "VA", "VI", "VT", "WCF",
    "WI", "WMA", "WNY", "WPA", "WTX", "WV", "WWA", "WY", "DX", "PE", "NB",
];

const NTOKENS: u32 = 2_063_592;
const MAX22: u32 = 4_194_304;

// [@ANCHOR: ham_digital_modes_jtty_call_action]
/// Spec section 4.1: what a call atom says (value = `i2 * 4 + n2` order below).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallAction {
    /// `CQ <call> CQ`
    CqCall = 0,
    /// `<call>`
    Call = 1,
    /// `TU <call> CQ`
    TuCq = 2,
    /// `<call> TU`
    CallTu = 3,
    /// `<call> AGN?`
    CallAgn = 4,
    /// `TU NOW <call>`
    TuNowCall = 5,
}

// [@ANCHOR: ham_digital_modes_jtty_atom]
/// One frame's worth of source: spec section 4.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Atom {
    Call {
        action: CallAction,
        call: String,
    },
    /// EXCH_NUM: `kind` 0 SERIAL, 1 CQ_ZONE, 2 ITU_ZONE, 3 AGE, 4 POWER, 5 CHECK, 6 LICENSE_YEAR,
    /// 7 GENERIC_NUMERIC. `full` = role 1 (prefix `599 `).
    Num {
        full: bool,
        kind: u8,
        value: u32,
    },
    /// EXCH_LOC: `kind` 0 STATE_PROVINCE .. 4 LOCAL_ADMINISTRATIVE_CODE; token of 2 or 3 base-36 chars.
    Loc {
        full: bool,
        kind: u8,
        token: String,
    },
    /// EXCH_PAIR schema 0.
    ZoneLoc3 {
        zone: u8,
        token: String,
    },
    /// EXCH_PAIR schema 1; `class` 0..=5 is A..=F, `section` 1..=86.
    ClassSection {
        count: u8,
        class: u8,
        section: u8,
    },
    /// EXCH_NUM_TIME.
    NumTime {
        full: bool,
        serial: u16,
        minute: u16,
    },
    /// MISC subtype 0, phrase id 0..=17.
    Control(u8),
    /// MISC subtype 1, four-character Maidenhead locator.
    Grid4 {
        full: bool,
        grid: String,
    },
    /// Five TEXT5 characters (padded with spaces on the right).
    Text5(String),
}

// [@ANCHOR: jtty_base36_value]
fn base36_value(token: &str) -> Option<u32> {
    let mut v = 0u32;
    for c in token.chars() {
        v = v * 36 + c.to_digit(36).filter(|_| !c.is_ascii_lowercase())?;
    }
    Some(v)
}

/// Spec section 6: base-36 token with its length bit; `None` unless 2 or 3 characters.
// [@ANCHOR: jtty_token_fields]
fn token_fields(token: &str) -> Option<(u32, u32)> {
    let n = token.len();
    if n != 2 && n != 3 {
        return None;
    }
    Some(((n - 2) as u32, base36_value(token)?))
}

// [@ANCHOR: jtty_token_text]
fn token_text(length1: u32, value: u32) -> Option<String> {
    let n = 2 + length1 as usize;
    let lo = if n == 3 { 36 * 36 } else { 0 };
    let hi = if n == 3 { 36 * 36 * 36 } else { 36 * 36 };
    if value < lo || value >= hi {
        return None;
    }
    let mut chars = Vec::new();
    let mut v = value;
    for _ in 0..n {
        chars.push(std::char::from_digit(v % 36, 36)?.to_ascii_uppercase());
        v /= 36;
    }
    chars.reverse();
    Some(chars.into_iter().collect())
}

/// Spec section 4.1: pack a standard call into call28 (`None` if it is not a valid JTTY call).
// [@ANCHOR: jtty_pack_call28]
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
    // Area digit: the last digit at position 2 or 3 (1-based), never position 1.
    let iarea = (1..n).rev().find(|&i| b[i].is_ascii_digit())? + 1;
    if iarea != 2 && iarea != 3 {
        return None;
    }
    // At least one letter before the digit, only letters after it.
    if !b[..iarea - 1].iter().any(|c| c.is_ascii_uppercase())
        || !b[iarea..].iter().all(|c| c.is_ascii_uppercase())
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
    let a2 = &a1[1..];
    let a3 = "0123456789";
    let a4 = " ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let idx = |a: &str, c: u8| a.bytes().position(|x| x == c).map(|p| p as u32);
    let (i1, i2, i3) = (idx(a1, f[0])?, idx(a2, f[1])?, idx(a3, f[2])?);
    let (i4, i5, i6) = (idx(a4, f[3])?, idx(a4, f[4])?, idx(a4, f[5])?);
    let v = 36 * 10 * 27 * 27 * 27 * i1
        + 10 * 27 * 27 * 27 * i2
        + 27 * 27 * 27 * i3
        + 27 * 27 * i4
        + 27 * i5
        + i6;
    Some(v + NTOKENS + MAX22)
}

/// Inverse of [`pack_call28`]; `None` for special tokens, hashes and anything that does not repack.
// [@ANCHOR: jtty_unpack_call28]
pub fn unpack_call28(n28: u32) -> Option<String> {
    let mut v = n28.checked_sub(NTOKENS + MAX22)?;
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
    let s = String::from_utf8(f.to_vec()).ok()?;
    let call = s.trim().to_string();
    (pack_call28(&call) == Some(n28)).then_some(call)
}

// [@ANCHOR: jtty_grid_code]
fn grid_code(grid: &str) -> Option<u32> {
    let b = grid.as_bytes();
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

// [@ANCHOR: jtty_grid_text]
fn grid_text(code: u32) -> Option<String> {
    if code >= 32400 {
        return None;
    }
    let (d2, r) = (code % 10, code / 10);
    let (d1, r) = (r % 10, r / 10);
    let (f2, f1) = (r % 18, r / 18);
    Some(format!(
        "{}{}{}{}",
        (b'A' + f1 as u8) as char,
        (b'A' + f2 as u8) as char,
        d1,
        d2
    ))
}

// [@ANCHOR: jtty_struct30]
fn struct30(body: u64, family: u64) -> u64 {
    (body << 5) | (family << 2) | 0b10
}

/// Encode one atom into the 34-bit payload; `eom` marks the last atom of a message.
/// `None` if any field is outside the spec's valid ranges.
// [@ANCHOR: jtty_encode_atom]
pub fn encode_atom(atom: &Atom, eom: bool) -> Option<u64> {
    let n32: u64 = match atom {
        Atom::Call { action, call } => {
            let n28 = pack_call28(call)? as u64;
            let a = *action as u64;
            let (i2, n2) = if a <= 3 { (0, a) } else { (1, a - 4) };
            (n28 << 4) | (n2 << 2) | i2
        }
        Atom::Num { full, kind, value } => {
            let ok = match kind {
                0 | 3 | 4 | 5 | 7 => *value <= 131_071,
                1 => (1..=40).contains(value),
                2 => (1..=90).contains(value),
                6 => *value <= 9999,
                _ => false,
            };
            if !ok {
                return None;
            }
            struct30(
                ((*full as u64) << 26) | ((*kind as u64) << 22) | ((*value as u64) << 5),
                0,
            )
        }
        Atom::Loc { full, kind, token } => {
            if *kind > 4 {
                return None;
            }
            let (len, val) = token_fields(token)?;
            token_text(len, val).filter(|t| t == token)?;
            struct30(
                ((*full as u64) << 26)
                    | ((*kind as u64) << 22)
                    | ((len as u64) << 21)
                    | ((val as u64) << 5),
                1,
            )
        }
        Atom::ZoneLoc3 { zone, token } => {
            if !(1..=40).contains(zone) {
                return None;
            }
            let (len, val) = token_fields(token)?;
            token_text(len, val).filter(|t| t == token)?;
            let data = ((*zone as u64) << 17) | ((len as u64) << 16) | val as u64;
            struct30(data << 1, 2)
        }
        Atom::ClassSection {
            count,
            class,
            section,
        } => {
            if !(1..=32).contains(count) || *class > 5 || !(1..=86).contains(section) {
                return None;
            }
            let data = ((*count as u64) << 17) | ((*class as u64) << 14) | ((*section as u64) << 7);
            struct30((1u64 << 24) | (data << 1), 2)
        }
        Atom::NumTime {
            full,
            serial,
            minute,
        } => {
            if *serial > 16_383 || *minute > 1439 {
                return None;
            }
            struct30(
                ((*full as u64) << 26) | ((*serial as u64) << 12) | ((*minute as u64) << 1),
                3,
            )
        }
        Atom::Control(id) => {
            if *id as usize >= CONTROL_PHRASES.len() {
                return None;
            }
            struct30((*id as u64) << 16, 4)
        }
        Atom::Grid4 { full, grid } => {
            let code = grid_code(grid)? as u64;
            struct30((1u64 << 23) | ((*full as u64) << 22) | (code << 7), 4)
        }
        Atom::Text5(text) => {
            let chars: Vec<char> = text.chars().collect();
            if chars.len() != 5 {
                return None;
            }
            let mut v = 0u64;
            for c in chars {
                v = (v << 6) | TEXT5_ALPHABET.chars().position(|a| a == c)? as u64;
            }
            (v << 2) | 0b11
        }
    };
    Some((n32 << 2) | eom as u64)
}

/// Decode and validate a 34-bit payload (after FEC and CRC): `(atom, eom)`, or `None` if the word
/// is invalid in version 1 (spec section 4: sentinel, reserved bit, unassigned or out-of-range).
// [@ANCHOR: jtty_decode_word]
pub fn decode_word(word: u64) -> Option<(Atom, bool)> {
    if word >> 34 != 0 || word & 0b10 != 0 {
        return None;
    }
    let eom = word & 1 == 1;
    let n32 = word >> 2;
    if n32 == 0 {
        return None;
    }
    let i2 = n32 & 3;
    let atom = match i2 {
        0 | 1 => {
            let n2 = (n32 >> 2) & 3;
            let action = match (i2, n2) {
                (0, 0) => CallAction::CqCall,
                (0, 1) => CallAction::Call,
                (0, 2) => CallAction::TuCq,
                (0, 3) => CallAction::CallTu,
                (1, 0) => CallAction::CallAgn,
                (1, 1) => CallAction::TuNowCall,
                _ => return None,
            };
            Atom::Call {
                action,
                call: unpack_call28((n32 >> 4) as u32)?,
            }
        }
        3 => {
            let chars: Vec<char> = TEXT5_ALPHABET.chars().collect();
            let v = n32 >> 2;
            let text: String = (0..5)
                .map(|i| chars[((v >> (6 * (4 - i))) & 63) as usize])
                .collect();
            Atom::Text5(text)
        }
        _ => decode_struct30(n32)?,
    };
    Some((atom, eom))
}

// [@ANCHOR: jtty_decode_struct30]
fn decode_struct30(n32: u64) -> Option<Atom> {
    let family = (n32 >> 2) & 7;
    let body = n32 >> 5;
    let role = (body >> 26) & 1 == 1;
    match family {
        0 => {
            let (kind, value) = (((body >> 22) & 15) as u8, ((body >> 5) & 0x1FFFF) as u32);
            if body & 31 != 0 {
                return None;
            }
            let atom = Atom::Num {
                full: role,
                kind,
                value,
            };
            encode_atom(&atom, false).map(|_| atom)
        }
        1 => {
            let kind = ((body >> 22) & 15) as u8;
            let token = token_text(((body >> 21) & 1) as u32, ((body >> 5) & 0xFFFF) as u32)?;
            if body & 31 != 0 || kind > 4 {
                return None;
            }
            Some(Atom::Loc {
                full: role,
                kind,
                token,
            })
        }
        2 => {
            let schema = (body >> 24) & 7;
            let data = (body >> 1) & 0x7F_FFFF;
            if body & 1 != 0 {
                return None;
            }
            match schema {
                0 => {
                    let zone = (data >> 17) as u8;
                    if !(1..=40).contains(&zone) {
                        return None;
                    }
                    let token = token_text(((data >> 16) & 1) as u32, (data & 0xFFFF) as u32)?;
                    Some(Atom::ZoneLoc3 { zone, token })
                }
                1 => {
                    let (count, class, section) = (
                        (data >> 17) as u8,
                        ((data >> 14) & 7) as u8,
                        ((data >> 7) & 127) as u8,
                    );
                    if data & 127 != 0
                        || !(1..=32).contains(&count)
                        || class > 5
                        || !(1..=86).contains(&section)
                    {
                        return None;
                    }
                    Some(Atom::ClassSection {
                        count,
                        class,
                        section,
                    })
                }
                _ => None,
            }
        }
        3 => {
            let (serial, minute) = (((body >> 12) & 0x3FFF) as u16, ((body >> 1) & 0x7FF) as u16);
            if body & 1 != 0 || minute > 1439 {
                return None;
            }
            Some(Atom::NumTime {
                full: role,
                serial,
                minute,
            })
        }
        4 => {
            let subtype = (body >> 23) & 15;
            let data = body & 0x7F_FFFF;
            match subtype {
                0 => {
                    let id = (data >> 16) as u8;
                    (data & 0xFFFF == 0 && (id as usize) < CONTROL_PHRASES.len())
                        .then_some(Atom::Control(id))
                }
                1 => {
                    if data & 127 != 0 {
                        return None;
                    }
                    let grid = grid_text(((data >> 7) & 0x7FFF) as u32)?;
                    Some(Atom::Grid4 {
                        full: (data >> 22) & 1 == 1,
                        grid,
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

impl Atom {
    /// Canonical rendering of a structured atom (no trailing space), or the five TEXT5 characters.
    // [@ANCHOR: jtty_atom_render]
    pub fn render(&self) -> String {
        let p = |full: &bool| if *full { "599 " } else { "" };
        match self {
            Atom::Call { action, call } => match action {
                CallAction::CqCall => format!("CQ {call} CQ"),
                CallAction::Call => call.clone(),
                CallAction::TuCq => format!("TU {call} CQ"),
                CallAction::CallTu => format!("{call} TU"),
                CallAction::CallAgn => format!("{call} AGN?"),
                CallAction::TuNowCall => format!("TU NOW {call}"),
            },
            Atom::Num { full, kind, value } => {
                let width = match kind {
                    0 => 3,
                    1 | 2 | 5 => 2,
                    6 => 4,
                    _ => 1,
                };
                format!("{}{:0width$}", p(full), value, width = width)
            }
            Atom::Loc { full, token, .. } => format!("{}{}", p(full), token),
            Atom::ZoneLoc3 { zone, token } => format!("599 {zone:02} {token}"),
            Atom::ClassSection {
                count,
                class,
                section,
            } => {
                format!(
                    "{}{} {}",
                    count,
                    (b'A' + class) as char,
                    ARRL_SECTIONS[*section as usize - 1]
                )
            }
            Atom::NumTime {
                full,
                serial,
                minute,
            } => {
                format!(
                    "{}{:03} {:02}{:02}",
                    p(full),
                    serial,
                    minute / 60,
                    minute % 60
                )
            }
            Atom::Control(id) => CONTROL_PHRASES[*id as usize].to_string(),
            Atom::Grid4 { full, grid } => format!("{}{}", p(full), grid),
            Atom::Text5(t) => t.clone(),
        }
    }
}

/// Spec section 5: concatenate the renderings of a decoded atom sequence into the displayed message
/// (structured atoms add one trailing space, TEXT5 is verbatim; trailing blanks stripped; 80 chars).
// [@ANCHOR: jtty_render_message]
pub fn render_message(atoms: &[Atom]) -> String {
    let mut s = String::new();
    for a in atoms {
        s.push_str(&a.render());
        if !matches!(a, Atom::Text5(_)) {
            s.push(' ');
        }
    }
    s.truncate(s.trim_end().len());
    s.chars()
        .take(80)
        .collect::<String>()
        .trim_end()
        .to_string()
}
