// SPDX-License-Identifier: AGPL-3.0-or-later
//! SuperFox message: the 329-bit payload and its 50 seven-bit symbols (docs/references/SUPERFOX_SPEC.md,
//! "Message"). The 47 payload symbols carry a Fox call, up to nine Hound calls with reports or RR73,
//! free text or a CQ; three more symbols carry a 21-bit CRC. The error-correcting code that turns the
//! 50 symbols into 127 channel symbols is a separate step.

use super::message::{pack_call28, pack_free_text, unpack_call28, unpack_free_text};

const QU1RKS: u32 = 203_514_677; // c28 of the unused-slot call "QU1RKS"
const RR73: u32 = 31;
const BITS: usize = 329;
const CQ_CHARS: &str = " 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ/";

/// What the Fox sends besides its own call.
// [@ANCHOR: ftx_superfox_body]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// Hound calls answered with RR73 or a report (-18 to +12 dB), with free text if present.
    /// Without free text: up to 5 RR73, up to 4 reports, 9 in all; with free text: 4 in all.
    Hounds {
        rr73: Vec<String>,
        reports: Vec<(String, i32)>,
        free_text: Option<String>,
    },
    /// `CQ FOXCALL GRID`, with optional free text (up to 26 characters). The Fox call is 3 to 11
    /// characters of `0-9 A-Z /`.
    Cq {
        grid: String,
        free_text: Option<String>,
    },
}

/// A SuperFox message.
// [@ANCHOR: ftx_superfox_message]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// Fox call: a standard call in `Hounds`, the CQ call in `Cq`.
    pub fox: String,
    pub body: Body,
    /// The "MoreCQs" flag: receivers also show `CQ FOXCALL`.
    pub more_cqs: bool,
    /// The 20-bit field before the message type (the sender's 6-digit one-time number; 0 if none).
    pub signature: u32,
}

// [@ANCHOR: ftx_superfox_sf_put]
fn put(bits: &mut [u8; BITS], pos: usize, len: usize, v: u64) {
    for i in 0..len {
        bits[pos + i] = ((v >> (len - 1 - i)) & 1) as u8;
    }
}

// [@ANCHOR: ftx_superfox_sf_get]
fn get(bits: &[u8; BITS], pos: usize, len: usize) -> u64 {
    (0..len).fold(0, |a, i| (a << 1) | bits[pos + i] as u64)
}

/// Jenkins lookup3 `hashlittle` of `key` with `initval`, the hash behind the CRC.
// [@ANCHOR: ftx_superfox_hashlittle]
pub fn hashlittle(key: &[u8], initval: u32) -> u32 {
    fn mix(a: &mut u32, b: &mut u32, c: &mut u32) {
        *a = a.wrapping_sub(*c) ^ c.rotate_left(4);
        *c = c.wrapping_add(*b);
        *b = b.wrapping_sub(*a) ^ a.rotate_left(6);
        *a = a.wrapping_add(*c);
        *c = c.wrapping_sub(*b) ^ b.rotate_left(8);
        *b = b.wrapping_add(*a);
        *a = a.wrapping_sub(*c) ^ c.rotate_left(16);
        *c = c.wrapping_add(*b);
        *b = b.wrapping_sub(*a) ^ a.rotate_left(19);
        *a = a.wrapping_add(*c);
        *c = c.wrapping_sub(*b) ^ b.rotate_left(4);
        *b = b.wrapping_add(*a);
    }
    let word = |b: &[u8]| {
        b.iter()
            .enumerate()
            .fold(0u32, |w, (i, &x)| w | (x as u32) << (8 * i))
    };
    let seed = 0xdead_beefu32
        .wrapping_add(key.len() as u32)
        .wrapping_add(initval);
    let (mut a, mut b, mut c) = (seed, seed, seed);
    let mut rest = key;
    while rest.len() > 12 {
        a = a.wrapping_add(word(&rest[0..4]));
        b = b.wrapping_add(word(&rest[4..8]));
        c = c.wrapping_add(word(&rest[8..12]));
        mix(&mut a, &mut b, &mut c);
        rest = &rest[12..];
    }
    if rest.is_empty() {
        return c;
    }
    let mut tail = [0u8; 12];
    tail[..rest.len()].copy_from_slice(rest);
    a = a.wrapping_add(word(&tail[0..4]));
    b = b.wrapping_add(word(&tail[4..8]));
    c = c.wrapping_add(word(&tail[8..12]));
    // final mixing
    c ^= b;
    c = c.wrapping_sub(b.rotate_left(14));
    a ^= c;
    a = a.wrapping_sub(c.rotate_left(11));
    b ^= a;
    b = b.wrapping_sub(a.rotate_left(25));
    c ^= b;
    c = c.wrapping_sub(b.rotate_left(16));
    a ^= c;
    a = a.wrapping_sub(c.rotate_left(4));
    b ^= a;
    b = b.wrapping_sub(a.rotate_left(14));
    c ^= b;
    c.wrapping_sub(b.rotate_left(24))
}

/// The 21-bit CRC of the 47 payload symbols: `hashlittle` with initial value 571, low 21 bits.
// [@ANCHOR: ftx_superfox_crc21]
pub fn crc21(payload: &[u8; 47]) -> u32 {
    hashlittle(payload, 571) & 0x1f_ffff
}

/// The 15-bit grid number, as in the JT65 message (not the FT8 one): a 4-character locator to its
/// square's centre in 2-degree longitude steps, then 1-degree latitude steps.
// [@ANCHOR: ftx_superfox_pack_grid]
fn pack_grid(g: &str) -> Option<u32> {
    super::message::grid_index(g)?;
    let b = g.as_bytes();
    let dlong = 180.0 - 20.0 * f64::from(b[0] - b'A') - 2.0 * f64::from(b[2] - b'0') - 62.5 / 60.0;
    let lat = 10 * u32::from(b[1] - b'A') + u32::from(b[3] - b'0');
    let long = dlong.trunc() as i32;
    Some((((long + 180) / 2) as u32) * 180 + lat)
}

/// The locator of a 15-bit grid number (a number of 32400 or more is a report, not a grid).
// [@ANCHOR: ftx_superfox_unpack_grid]
fn unpack_grid(n: u32) -> Option<String> {
    if n >= 32_400 {
        return None;
    }
    let dlat = f64::from(n % 180) - 90.0;
    let dlong = f64::from((n / 180) * 2) - 178.0;
    let nlong = (60.0 * (180.0 - dlong) / 5.0) as u32;
    let nlat = (60.0 * (dlat + 90.0) / 2.5) as u32;
    let c = |base: u8, v: u32| (base + v as u8) as char;
    Some(format!(
        "{}{}{}{}",
        c(b'A', nlong / 240),
        c(b'A', nlat / 240),
        c(b'0', (nlong % 240) / 24),
        c(b'0', (nlat % 240) / 24)
    ))
}

fn call28(call: &str) -> Option<u32> {
    let n = pack_call28(call)?;
    (unpack_call28(n)? == call).then_some(n)
}

// [@ANCHOR: ftx_superfox_sf_put_text]
fn put_text(bits: &mut [u8; BITS], pos: usize, text: &str) -> Option<()> {
    let t = text.trim_end();
    if t.is_empty() || t.len() > 26 {
        return None;
    }
    let padded = format!("{t:.<26}");
    for (k, part) in [&padded[..13], &padded[13..]].into_iter().enumerate() {
        let w = pack_free_text(part)?;
        bits[pos + 71 * k..pos + 71 * (k + 1)].copy_from_slice(&w[..71]);
    }
    Some(())
}

// [@ANCHOR: ftx_superfox_sf_get_text]
fn get_text(bits: &[u8; BITS], pos: usize) -> Option<String> {
    let mut s = String::new();
    for k in 0..2 {
        let mut w = [0u8; 77];
        w[..71].copy_from_slice(&bits[pos + 71 * k..pos + 71 * (k + 1)]);
        s += &format!("{:<13}", unpack_free_text(&w).unwrap_or_default());
    }
    Some(s.trim_end_matches(['.', ' ']).to_string())
}

fn report_code(r: i32) -> Option<u64> {
    (-18..=12).contains(&r).then(|| (r + 18) as u64)
}

impl Message {
    /// The 329 payload bits.
    // [@ANCHOR: ftx_superfox_pack_bits]
    pub fn to_bits(&self) -> Option<[u8; BITS]> {
        let mut bits = [0u8; BITS];
        if self.signature >= 1 << 20 {
            return None;
        }
        put(&mut bits, 305, 1, self.more_cqs as u64);
        put(&mut bits, 306, 20, self.signature as u64);
        match &self.body {
            Body::Cq { grid, free_text } => {
                let c = self.fox.as_str();
                if !(3..=11).contains(&c.len()) || c.contains(' ') {
                    return None;
                }
                let mut n58 = 0u64;
                for ch in format!("{c:<11}").chars() {
                    n58 = n58 * 38 + CQ_CHARS.chars().position(|a| a == ch)? as u64;
                }
                put(&mut bits, 0, 58, n58);
                put(&mut bits, 58, 15, pack_grid(grid)? as u64);
                match free_text {
                    Some(t) => put_text(&mut bits, 73, t)?,
                    None => (0..7).for_each(|i| put(&mut bits, 73 + 32 * i, 32, QU1RKS as u64)),
                }
                put(&mut bits, 326, 3, 3);
            }
            Body::Hounds {
                rr73,
                reports,
                free_text,
            } => {
                put(&mut bits, 0, 28, call28(&self.fox)? as u64);
                let n = rr73.len() + reports.len();
                if reports.len() > 4 {
                    return None;
                }
                match free_text {
                    None => {
                        if rr73.len() > 5 || n > 9 {
                            return None;
                        }
                        for i in 1..=9 {
                            put(&mut bits, 28 * i, 28, QU1RKS as u64);
                        }
                        for (i, c) in rr73.iter().enumerate() {
                            put(&mut bits, 28 * (i + 1), 28, call28(c)? as u64);
                        }
                        for (i, (c, r)) in reports.iter().enumerate() {
                            put(&mut bits, 28 * (6 + i), 28, call28(c)? as u64);
                            put(&mut bits, 280 + 5 * i, 5, report_code(*r)?);
                        }
                    }
                    Some(t) => {
                        if n > 4 {
                            return None;
                        }
                        put(&mut bits, 140, 20, 0xf_ffff); // every report RR73 by default
                        for (i, c) in rr73.iter().enumerate() {
                            put(&mut bits, 28 * (i + 1), 28, call28(c)? as u64);
                        }
                        for (i, (c, r)) in reports.iter().enumerate() {
                            let slot = rr73.len() + i;
                            put(&mut bits, 28 * (slot + 1), 28, call28(c)? as u64);
                            put(&mut bits, 140 + 5 * slot, 5, report_code(*r)?);
                        }
                        put_text(&mut bits, 160, t)?;
                        put(&mut bits, 326, 3, 2);
                    }
                }
            }
        }
        Some(bits)
    }

    /// The 50 seven-bit information symbols in the order the code takes them: the three CRC symbols
    /// (low seven bits first) and then the payload symbols last to first.
    // [@ANCHOR: ftx_superfox_symbols]
    pub fn to_symbols(&self) -> Option<[u8; 50]> {
        Some(Self::symbols_from_bits(&self.to_bits()?))
    }

    /// The 50 symbols (CRC first) of 329 payload bits.
    // [@ANCHOR: ftx_superfox_symbols_from_bits]
    fn symbols_from_bits(bits: &[u8; BITS]) -> [u8; 50] {
        let mut p = [0u8; 47];
        for (i, s) in p.iter_mut().enumerate() {
            *s = get(bits, 7 * i, 7) as u8;
        }
        let crc = crc21(&p);
        let mut out = [0u8; 50];
        out[0] = (crc & 127) as u8;
        out[1] = ((crc >> 7) & 127) as u8;
        out[2] = (crc >> 14) as u8;
        for i in 0..47 {
            out[3 + i] = p[46 - i];
        }
        out
    }

    /// The message in 50 symbols (see `to_symbols`); `None` if the CRC fails or the type is not one
    /// we know (the compound-call type 1 is not sent by any transmitter).
    // [@ANCHOR: ftx_superfox_from_symbols]
    pub fn from_symbols(sym: &[u8; 50]) -> Option<Message> {
        if sym.iter().any(|&s| s > 127) {
            return None;
        }
        let mut p = [0u8; 47];
        for i in 0..47 {
            p[i] = sym[49 - i];
        }
        let crc = (sym[0] as u32) | (sym[1] as u32) << 7 | (sym[2] as u32) << 14;
        if crc != crc21(&p) {
            return None;
        }
        let mut bits = [0u8; BITS];
        for (i, s) in p.iter().enumerate() {
            put(&mut bits, 7 * i, 7, *s as u64);
        }
        let more_cqs = bits[305] == 1;
        let signature = get(&bits, 306, 20) as u32;
        let hound_call = |slot: usize| {
            let n = get(&bits, 28 * slot, 28) as u32;
            (n != 0 && n != QU1RKS).then(|| unpack_call28(n)).flatten()
        };
        let fox_call = || unpack_call28(get(&bits, 0, 28) as u32);
        match get(&bits, 326, 3) {
            0 => {
                let (mut rr73, mut reports) = (vec![], vec![]);
                for slot in 1..=5 {
                    rr73.extend(hound_call(slot));
                }
                for k in 0..4 {
                    let code = get(&bits, 280 + 5 * k, 5) as i32;
                    if let Some(c) = hound_call(6 + k) {
                        if code == RR73 as i32 {
                            rr73.push(c);
                        } else {
                            reports.push((c, code - 18));
                        }
                    }
                }
                Some(Message {
                    fox: fox_call()?,
                    body: Body::Hounds {
                        rr73,
                        reports,
                        free_text: None,
                    },
                    more_cqs,
                    signature,
                })
            }
            2 => {
                let (mut rr73, mut reports) = (vec![], vec![]);
                for k in 0..4 {
                    let code = get(&bits, 140 + 5 * k, 5) as u32;
                    if let Some(c) = hound_call(k + 1) {
                        if code == RR73 {
                            rr73.push(c);
                        } else {
                            reports.push((c, code as i32 - 18));
                        }
                    }
                }
                Some(Message {
                    fox: fox_call()?,
                    body: Body::Hounds {
                        rr73,
                        reports,
                        free_text: Some(get_text(&bits, 160)?),
                    },
                    more_cqs,
                    signature,
                })
            }
            3 => {
                let mut n58 = get(&bits, 0, 58);
                let mut c = [' '; 11];
                for i in (0..11).rev() {
                    c[i] = CQ_CHARS.chars().nth((n58 % 38) as usize)?;
                    n58 /= 38;
                }
                let none = (0..7).all(|i| get(&bits, 73 + 32 * i, 32) == QU1RKS as u64);
                Some(Message {
                    fox: c.iter().collect::<String>().trim().to_string(),
                    body: Body::Cq {
                        grid: unpack_grid(get(&bits, 58, 15) as u32)?,
                        free_text: if none {
                            None
                        } else {
                            Some(get_text(&bits, 73)?)
                        },
                    },
                    more_cqs,
                    signature,
                })
            }
            _ => None,
        }
    }

    /// The lines a receiver shows, one per Hound (`K1ABC KH1DX RR73`, `W9XYZ KH1DX -14`), then free
    /// text, then `CQ FOXCALL` if the MoreCQs flag is set (as a CQ message always is).
    // [@ANCHOR: ftx_superfox_lines]
    pub fn lines(&self) -> Vec<String> {
        let mut v = vec![];
        match &self.body {
            Body::Hounds {
                rr73,
                reports,
                free_text,
            } => {
                v.extend(rr73.iter().map(|c| format!("{c} {} RR73", self.fox)));
                v.extend(
                    reports
                        .iter()
                        .map(|(c, r)| format!("{c} {} {r:+03}", self.fox)),
                );
                v.extend(free_text.clone().filter(|t| !t.is_empty()));
                if self.more_cqs {
                    v.push(format!("CQ {}", self.fox));
                }
            }
            Body::Cq { grid, free_text } => {
                v.push(format!("CQ {} {grid}", self.fox));
                v.extend(free_text.clone().filter(|t| !t.is_empty()));
            }
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // Tests [@ANCHOR: ftx_superfox_hashlittle]
    fn hashlittle_matches_the_published_vectors() {
        let s = b"Four score and seven years ago";
        assert_eq!(hashlittle(s, 0), 0x1777_0551);
        assert_eq!(hashlittle(s, 1), 0xcd62_8161);
        assert_eq!(hashlittle(b"", 7), 0xdead_beef_u32.wrapping_add(7));
    }

    // Value from WSJT-X's own nhash2 (lookup3) over the same 47 bytes, built as a test oracle.
    #[test]
    // Tests [@ANCHOR: ftx_superfox_crc21]
    fn crc21_matches_wsjtx_nhash2() {
        let mut p = [0u8; 47];
        for (i, b) in p.iter_mut().enumerate() {
            *b = ((i * 37 + 5) % 128) as u8;
        }
        assert_eq!(crc21(&p), 0x8e79_6dc7 & 0x1f_ffff);
    }

    fn hounds(rr: &[&str], rp: &[(&str, i32)], text: Option<&str>) -> Message {
        Message {
            fox: "KH1DX".into(),
            body: Body::Hounds {
                rr73: rr.iter().map(|s| s.to_string()).collect(),
                reports: rp.iter().map(|(c, r)| (c.to_string(), *r)).collect(),
                free_text: text.map(str::to_string),
            },
            more_cqs: true,
            signature: 123_456,
        }
    }

    #[test]
    // Tests [@ANCHOR: ftx_superfox_symbols]
    // Tests [@ANCHOR: ftx_superfox_from_symbols]
    // Tests [@ANCHOR: ftx_superfox_pack_bits]
    // Tests [@ANCHOR: ftx_superfox_body]
    // Tests [@ANCHOR: ftx_superfox_sf_put]
    // Tests [@ANCHOR: ftx_superfox_sf_get]
    // Tests [@ANCHOR: ftx_superfox_sf_put_text]
    // Tests [@ANCHOR: ftx_superfox_sf_get_text]
    // Tests [@ANCHOR: ftx_superfox_message]
    fn messages_round_trip_through_the_symbols() {
        let cases = [
            hounds(&["K1ABC"], &[], None),
            hounds(
                &["K1ABC", "W9XYZ", "G4AAA", "JA1ABC", "VK2ABC"],
                &[("N5AB", -18), ("W1AW", 12), ("K3LR", 0), ("DL1ABC", -5)],
                None,
            ),
            hounds(&["K1ABC"], &[("W9XYZ", -14)], Some("TNX QSL 73")),
            hounds(&[], &[], Some("TEST")),
            Message {
                fox: "VP8PJ".into(),
                body: Body::Cq {
                    grid: "GD18".into(),
                    free_text: None,
                },
                more_cqs: false,
                signature: 0,
            },
            Message {
                fox: "3Y0J/B".into(),
                body: Body::Cq {
                    grid: "JD15".into(),
                    free_text: Some("UP 1 KHZ SPLIT".into()),
                },
                more_cqs: true,
                signature: (1 << 20) - 1,
            },
        ];
        for m in cases {
            let sym = m.to_symbols().unwrap();
            assert_eq!(Message::from_symbols(&sym), Some(m.clone()), "{m:?}");
        }
    }

    #[test]
    // Tests [@ANCHOR: ftx_superfox_from_symbols]
    fn a_wrong_symbol_fails_the_crc() {
        let mut sym = hounds(&["K1ABC"], &[], None).to_symbols().unwrap();
        sym[20] ^= 1;
        assert_eq!(Message::from_symbols(&sym), None);
    }

    #[test]
    // Tests [@ANCHOR: ftx_superfox_pack_bits]
    fn limits_are_enforced() {
        assert!(hounds(&["A1A"; 6], &[], None).to_bits().is_none());
        assert!(hounds(&[], &[("K1ABC", 13)], None).to_bits().is_none());
        assert!(
            hounds(&["K1ABC"; 3], &[("W1AW", 1), ("K3LR", 1)], Some("HI"))
                .to_bits()
                .is_none()
        );
        let mut m = hounds(&[], &[], None);
        m.signature = 1 << 20;
        assert!(m.to_bits().is_none());
    }

    #[test]
    // Tests [@ANCHOR: ftx_superfox_lines]
    fn lines_show_one_line_per_hound() {
        let m = hounds(&["K1ABC"], &[("W9XYZ", -14), ("G4AAA", 5)], None);
        let back = Message::from_symbols(&m.to_symbols().unwrap()).unwrap();
        assert_eq!(
            back.lines(),
            [
                "K1ABC KH1DX RR73",
                "W9XYZ KH1DX -14",
                "G4AAA KH1DX +05",
                "CQ KH1DX"
            ]
        );
    }

    #[test]
    // Tests [@ANCHOR: ftx_superfox_pack_grid]
    // Tests [@ANCHOR: ftx_superfox_unpack_grid]
    fn every_grid_round_trips() {
        for a in b'A'..=b'R' {
            for b in b'A'..=b'R' {
                for c in 0..10 {
                    for d in 0..10 {
                        let g = format!("{}{}{c}{d}", a as char, b as char);
                        assert_eq!(unpack_grid(pack_grid(&g).unwrap()).unwrap(), g);
                    }
                }
            }
        }
    }

    #[test]
    // Tests [@ANCHOR: ftx_superfox_from_symbols]
    // Tests [@ANCHOR: ftx_superfox_symbols_from_bits]
    fn a_type_0_report_of_31_is_rr73() {
        let mut bits = hounds(&[], &[("W9XYZ", -14)], None).to_bits().unwrap();
        put(&mut bits, 280, 5, 31);
        let m = Message::from_symbols(&Message::symbols_from_bits(&bits)).unwrap();
        assert_eq!(m.lines()[0], "W9XYZ KH1DX RR73");
    }
}
