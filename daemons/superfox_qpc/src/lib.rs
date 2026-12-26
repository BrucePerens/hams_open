// SPDX-License-Identifier: CC0-1.0
//! The forward error correction of the FT8 "SuperFox" transmission: a q-ary polar code (127,50) over 128 symbols,
//! with a list decoder and a small receiver front end.  Public domain (CC0 1.0); see `LICENSE` and `README.md`.
//!
//! # Provenance (2026-12-24)
//!
//! Clean room.  No file in WSJT-X's `lib/superfox/qpc/` directory was opened, printed, searched or copied by the
//! author of this crate (Claude, an AI model, working for Bruce Perens).  Those files were COMPILED, with compiler
//! output discarded, into a black-box encoder; the code was then recovered from its input and output
//! (`tools/recover.py`).  `README.md` gives the full account, including what else was read.
//!
//! # The code
//!
//! * Symbols are 7-bit values, added with XOR.  No multiplication in GF(128) is involved.
//! * `u` has 128 symbols: 50 carry information ([`INFO_POSITIONS`]), the other 78 are zero ("frozen").
//! * The transform is `x[j] = XOR of u[i] for every i whose one bits are all set in j` ([`polar_transform`]):
//!   Arikan's kernel applied 7 times, no bit reversal.  It is its own inverse.
//! * `x[0] = u[0] = 0` always, so it is not sent ("punctured").  Code symbol `k` of the 127 sent is `x[k + 1]`.
//! * On the air a code symbol of value `v` is tone `v + 1`; tone 0 is the sync tone ([`SYNC_POSITIONS`]).
//!
//! The polar transform and successive cancellation decoding are from E. Arikan, "Channel polarization", IEEE Trans.
//! Inf. Theory 55(7), 2009.  q-ary polarization is from E. Sasoglu, E. Telatar, E. Arikan, "Polarization for
//! arbitrary discrete memoryless channels", 2009.  List decoding with a CRC is from I. Tal and A. Vardy, "List
//! decoding of polar codes", 2011.  The fast Walsh-Hadamard transform computes XOR convolutions.

pub mod crc;
pub mod decode;
mod positions;
pub mod rx;
pub mod sim;

pub use positions::INFO_POSITIONS;

/// Length of the polar transform.
pub const N: usize = 128;
/// Information symbols: 3 of CRC and 47 of payload.
pub const K: usize = 50;
/// Symbol alphabet size.
pub const Q: usize = 128;
/// Code symbols sent (x[0] is punctured).
pub const CODE_SYMBOLS: usize = N - 1;
/// Symbols in a transmission: 127 code symbols and 24 sync symbols.
pub const TX_SYMBOLS: usize = 151;
/// The sync symbols' numbers, counting from 1 (from the published signal description).
pub const SYNC_POSITIONS: [usize; 24] = [
    1, 2, 4, 7, 11, 16, 22, 29, 37, 39, 42, 43, 45, 48, 52, 57, 63, 70, 78, 80, 83, 84, 86, 89,
];

// [@ANCHOR: superfox_qpc_polar_transform]
/// `x[j] = XOR of u[i] over all i with i & j == i`.  Applying it twice returns the input.
pub fn polar_transform(v: &mut [u8; N]) {
    let mut half = 1;
    while half < N {
        for j in 0..N {
            if j & half != 0 {
                v[j] ^= v[j ^ half];
            }
        }
        half *= 2;
    }
}

// [@ANCHOR: superfox_qpc_encode]
/// All 128 code symbols for 50 information symbols (each below 128).  `[0]` is always 0 and is not sent.
pub fn encode(info: &[u8; K]) -> [u8; N] {
    let mut v = [0u8; N];
    for (&p, &s) in INFO_POSITIONS.iter().zip(info) {
        v[p] = s & 0x7f;
    }
    polar_transform(&mut v);
    v
}

// [@ANCHOR: superfox_qpc_tones]
/// The tone number (0..=128) of each of the 151 transmitted symbols.
pub fn tones(info: &[u8; K]) -> [u8; TX_SYMBOLS] {
    let x = encode(info);
    let mut out = [0u8; TX_SYMBOLS];
    let mut k = 1;
    for (n, tone) in out.iter_mut().enumerate() {
        if !SYNC_POSITIONS.contains(&(n + 1)) {
            *tone = x[k] + 1;
            k += 1;
        }
    }
    out
}
