// SPDX-License-Identifier: AGPL-3.0-or-later
//! FST4 and FST4W: slow four-tone GFSK modes with LDPC(240,101) and LDPC(240,74) codes
//! (docs/references/FST4_SPEC.md). Own implementation written from that spec; WSJT-X's code is read for the spec and
//! used only as a test oracle (`tools/fst4_oracle`), never copied.

pub mod ldpc;
pub mod tables;

/// Channel symbols per transmission: 40 sync and 120 data.
pub const CHANNEL_SYMBOLS: usize = 160;
/// Data symbols (two code word bits each).
pub const DATA_SYMBOLS: usize = 120;
/// Code word length of both codes.
pub const CODEWORD_BITS: usize = 240;
