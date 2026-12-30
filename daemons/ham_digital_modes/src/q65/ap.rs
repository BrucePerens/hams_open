// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 a priori (AP) decoding: the message bits an operator already knows (CQ, his own call, the other station's call, the closing
//! RRR, 73 or RR73) turned into masks that forbid every symbol value contradicting them (docs/references/Q65_SPEC.md section 8.5).
//! Own implementation written from that spec.
use super::decode::Dist;
use super::{CODEWORD_SYMBOLS, MESSAGE_SYMBOLS};
use crate::ftx::message::pack77;

// [@ANCHOR: ham_digital_modes_q65_ap_context]
/// Who is calling whom, and what to expect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApContext {
    /// Own call (a standard call; anything that does not pack leaves only the CQ type).
    pub mycall: String,
    /// The station being worked, if known.
    pub hiscall: Option<String>,
    /// Pileup mode: bit 78 carries the copied-last-transmission indication, so it is not forced to zero in type 3.
    pub pileup: bool,
    /// Try only the CQ type.
    pub cq_only: bool,
}

// [@ANCHOR: ham_digital_modes_q65_ap_mask]
/// Known bits of the 78-bit payload (the 77 message bits and the spare bit sent as the doubled last symbol's low bit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApMask {
    /// Whether bit `i` (zero-based, most significant first) is known.
    pub mask: [bool; 78],
    /// The known value of bit `i` (meaningful where `mask[i]`).
    pub bits: [u8; 78],
}

fn bits_of(text: &str) -> Option<[u8; 77]> {
    pack77(text)
}

// [@ANCHOR: q65_ap_mask_of]
fn mask_of(ranges: &[(usize, usize)], source: &[u8; 78]) -> ApMask {
    let mut m = ApMask {
        mask: [false; 78],
        bits: [0; 78],
    };
    for &(a, b) in ranges {
        m.mask[a..b].fill(true);
        m.bits[a..b].copy_from_slice(&source[a..b]);
    }
    m
}

/// The masks that apply, as `(type, mask)`: type 1 CQ (bits 1 to 29 and 75 to 78, counting from one), type 2 own call (bits 1 to 29 and
/// 75 to 78), type 3 own call and his (bits 1 to 58, 75 to 77, and 78 unless pileup), types 4, 5 and 6 own call, his call and RRR, 73 or
/// RR73 (all of 1 to 78 except 72 to 74, one-based, which are left free so the three closings are told apart by the data). Types 2 to 6 need own
/// call to pack as a standard call and types 3 to 6 his. The known bits come from packing the same messages with `pack77`.
// [@ANCHOR: q65_ap_masks]
pub fn ap_masks(ctx: &ApContext) -> Vec<(u8, ApMask)> {
    let mut out = Vec::new();
    let take = |text: &str| -> Option<[u8; 78]> {
        let b = bits_of(text)?;
        if b[74..77] != [0, 0, 1] {
            return None; // not a standard (type 1) message
        }
        let mut a = [0u8; 78];
        a[..77].copy_from_slice(&b);
        Some(a)
    };
    if let Some(cq) = take("CQ K1ABC FN42") {
        out.push((1, mask_of(&[(0, 29), (74, 78)], &cq)));
    }
    if ctx.cq_only {
        return out;
    }
    let my = ctx.mycall.trim();
    let Some(a) = take(&format!("{my} KA1ABC RRR")) else {
        return out;
    };
    out.push((2, mask_of(&[(0, 29), (74, 78)], &a)));
    let Some(his) = ctx.hiscall.as_deref().map(str::trim) else {
        return out;
    };
    let (Some(rrr), Some(s73), Some(rr73)) = (
        take(&format!("{my} {his} RRR")),
        take(&format!("{my} {his} 73")),
        take(&format!("{my} {his} RR73")),
    ) else {
        return out;
    };
    let end = if ctx.pileup { 77 } else { 78 };
    out.push((3, mask_of(&[(0, 58), (74, end)], &rrr)));
    for (t, src) in [(4, rrr), (5, s73), (6, rr73)] {
        out.push((t, mask_of(&[(0, 71), (74, 78)], &src)));
    }
    out
}

/// The likelihoods with every symbol value that contradicts a known bit set to zero. Message symbol `s` holds bits `6s` to `6s + 5`
/// (the last one's sixth bit is the spare bit); the check symbols are untouched.
// [@ANCHOR: q65_apply_ap]
pub fn apply_ap(like: &[Dist; CODEWORD_SYMBOLS], ap: &ApMask) -> [Dist; CODEWORD_SYMBOLS] {
    let mut out = *like;
    for (s, row) in out.iter_mut().enumerate().take(MESSAGE_SYMBOLS) {
        let (mut m, mut v) = (0usize, 0usize);
        for b in 0..6 {
            m = (m << 1) | usize::from(ap.mask[6 * s + b]);
            v = (v << 1) | usize::from(ap.bits[6 * s + b]);
        }
        if m == 0 {
            continue;
        }
        for (x, p) in row.iter_mut().enumerate() {
            if (x ^ v) & m != 0 {
                *p = 0.0;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: q65_ap_mask_of]
    #[test]
    fn mask_of_knows_only_the_bits_in_the_ranges() {
        let m = mask_of(&[(0, 3), (74, 78)], &[1; 78]);
        for i in 0..78 {
            let known = !(3..74).contains(&i);
            assert_eq!((m.mask[i], m.bits[i]), (known, u8::from(known)), "bit {i}");
        }
    }
}
