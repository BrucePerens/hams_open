// SPDX-License-Identifier: AGPL-3.0-or-later
//! JTTY automatic text packing: keyboard text to the fewest source atoms
//! (docs/references/JTTY_SPEC.md section 7, "unknown" exchange profile).

use super::source::{
    encode_atom, Atom, CallAction, ARRL_SECTIONS, CONTROL_PHRASES, TEXT5_ALPHABET,
};

/// Most frames one message may use.
pub const MAX_FRAMES: usize = 16;
/// The literal source interface accepts at most this many characters.
pub const MAX_CHARS: usize = 80;

/// Spec section 7: uppercase, drop characters outside the TEXT5 alphabet (replaced by `#`),
/// squeeze runs of spaces and strip both ends. Input is cut to 80 characters first.
// [@ANCHOR: jtty_normalize_text]
pub fn normalize_text(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.chars().take(MAX_CHARS) {
        let c = c.to_ascii_uppercase();
        let c = if TEXT5_ALPHABET.contains(c) { c } else { '#' };
        if c == ' ' && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        out.push(c);
    }
    out.trim_end().to_string()
}

// [@ANCHOR: jtty_atom_key]
fn atom_key(a: &Atom) -> u32 {
    // 100*kind + 2*subtype + role, the tie-break order of spec section 7.
    match a {
        Atom::Call { action, .. } => *action as u32 * 2,
        Atom::Num { full, kind, .. } => 100 + 2 * *kind as u32 + *full as u32,
        Atom::Loc { full, kind, .. } => 200 + 2 * *kind as u32 + *full as u32,
        Atom::ZoneLoc3 { .. } => 300,
        Atom::ClassSection { .. } => 302,
        Atom::NumTime { full, .. } => 400 + *full as u32,
        Atom::Control(id) => 500 + 2 * *id as u32,
        Atom::Grid4 { full, .. } => 600 + *full as u32,
        Atom::Text5(_) => 700,
    }
}

// [@ANCHOR: jtty_decimal]
fn decimal(word: &str) -> Option<u32> {
    if word.is_empty() || word.len() > 6 || !word.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    word.parse().ok().filter(|v| *v <= 131_071)
}

const CALL_ACTIONS: [CallAction; 6] = [
    CallAction::CqCall,
    CallAction::Call,
    CallAction::TuCq,
    CallAction::CallTu,
    CallAction::CallAgn,
    CallAction::TuNowCall,
];

/// Every compact atom that could start at the beginning of `rest` (the text from a token start).
// [@ANCHOR: jtty_candidates]
fn candidates(rest: &str) -> Vec<Atom> {
    let words: Vec<&str> = rest.split(' ').take(3).collect();
    let mut v = Vec::new();
    for w in &words {
        if w.len() <= 13 {
            for action in CALL_ACTIONS {
                v.push(Atom::Call {
                    action,
                    call: w.to_string(),
                });
            }
        }
    }
    for id in 0..CONTROL_PHRASES.len() {
        v.push(Atom::Control(id as u8));
    }
    for full in [false, true] {
        let field = if full {
            if words[0] != "599" || words.len() < 2 {
                continue;
            }
            words[1]
        } else {
            words[0]
        };
        if let Some(value) = decimal(field) {
            v.push(Atom::Num {
                full,
                kind: 7,
                value,
            });
        }
        if field.len() == 4 {
            v.push(Atom::Grid4 {
                full,
                grid: field.to_string(),
            });
        }
        if full && (2..=3).contains(&field.len()) && field.bytes().any(|c| c.is_ascii_uppercase()) {
            v.push(Atom::Loc {
                full,
                kind: 3,
                token: field.to_string(),
            });
        }
    }
    let w0 = words[0];
    if words.len() >= 2 && (2..=3).contains(&w0.len()) {
        let (count, class) = w0.split_at(w0.len() - 1);
        if let (Some(count), Some(section)) = (
            decimal(count),
            ARRL_SECTIONS.iter().position(|s| *s == words[1]),
        ) {
            let class = class.as_bytes()[0];
            if (b'A'..=b'F').contains(&class) {
                v.push(Atom::ClassSection {
                    count: count as u8,
                    class: class - b'A',
                    section: section as u8 + 1,
                });
            }
        }
    }
    v
}

/// Spec section 7: the minimum-frame atom sequence for `raw` (normalised first), or `None` when the
/// text is empty or needs more than 16 frames. Equal-cost choices prefer a structured atom, then
/// the longest consumed span, then the lowest atom key.
// [@ANCHOR: jtty_pack_text]
pub fn pack_text(raw: &str) -> Option<Vec<Atom>> {
    let msg: Vec<char> = normalize_text(raw).chars().collect();
    let n = msg.len();
    if n == 0 {
        return None;
    }
    const INF: usize = 999;
    let mut dp = vec![INF; n + 2];
    let mut next_of = vec![0usize; n + 1];
    let mut choice: Vec<Option<Atom>> = vec![None; n + 1];
    // Index 0..n are 0-based offsets; dp[n] = 0 (nothing left).
    dp[n] = 0;
    for ipos in (0..n).rev() {
        let mut consider = |atom: Atom, next: usize, dp: &mut Vec<usize>| {
            let cost = 1 + dp[next];
            if cost > MAX_FRAMES || cost > dp[ipos] {
                return;
            }
            if cost == dp[ipos] {
                let cur = choice[ipos].as_ref().unwrap();
                let (rank, best_rank) = (
                    matches!(atom, Atom::Text5(_)) as u8,
                    matches!(cur, Atom::Text5(_)) as u8,
                );
                if rank > best_rank {
                    return;
                }
                if rank == best_rank
                    && (next < next_of[ipos]
                        || (next == next_of[ipos] && atom_key(&atom) >= atom_key(cur)))
                {
                    return;
                }
            }
            dp[ipos] = cost;
            next_of[ipos] = next;
            choice[ipos] = Some(atom);
        };
        let end = (ipos + 5).min(n);
        let mut t: String = msg[ipos..end].iter().collect();
        while t.len() < 5 {
            t.push(' ');
        }
        consider(Atom::Text5(t), end, &mut dp);
        if ipos > 0 && msg[ipos - 1] != ' ' {
            continue;
        }
        let rest: String = msg[ipos..].iter().collect();
        for atom in candidates(&rest) {
            if encode_atom(&atom, false).is_none() {
                continue;
            }
            let rendered = atom.render();
            let len = rendered.chars().count();
            if ipos + len > n || msg[ipos..ipos + len].iter().collect::<String>() != rendered {
                continue;
            }
            let next = if ipos + len < n {
                if msg[ipos + len] != ' ' {
                    continue;
                }
                ipos + len + 1
            } else {
                n
            };
            consider(atom, next, &mut dp);
        }
    }
    if dp[0] > MAX_FRAMES {
        return None;
    }
    let mut atoms = Vec::new();
    let mut ipos = 0;
    while ipos < n {
        atoms.push(choice[ipos].clone()?);
        ipos = next_of[ipos];
    }
    Some(atoms)
}
