// SPDX-License-Identifier: AGPL-3.0-or-later
//! JTTY (K1JT, WSJT-X 3.2+): untimed keyboard-to-keyboard 4-GFSK mode, our own implementation.
//! Protocol facts: docs/references/JTTY_SPEC.md. WSJT-X is used only as a test oracle
//! (tools/jtty_oracle), never by this module.

pub mod decode;
pub mod pack;
pub mod source;
pub mod wire;

pub use pack::pack_text;
pub use source::{decode_word, encode_atom, Atom, CallAction};

/// Payloads (34-bit, EOM set on the last) for a message, or `None` if it cannot be packed.
// [@ANCHOR: jtty_encode_message]
pub fn encode_message(text: &str) -> Option<Vec<u64>> {
    let atoms = pack_text(text)?;
    let last = atoms.len() - 1;
    atoms
        .iter()
        .enumerate()
        .map(|(i, a)| encode_atom(a, i == last))
        .collect()
}

/// Channel tones of a whole transmission: the 59-symbol frames back to back.
// [@ANCHOR: jtty_message_tones]
pub fn message_tones(text: &str) -> Option<Vec<u8>> {
    Some(
        encode_message(text)?
            .iter()
            .flat_map(|w| wire::frame_tones(*w))
            .collect(),
    )
}

/// Audio (12 kHz mono) for a message with tone 0 at `f0` Hz.
// [@ANCHOR: jtty_synthesize]
pub fn synthesize(text: &str, f0: f64) -> Option<Vec<f32>> {
    Some(wire::modulate(&message_tones(text)?, f0))
}
