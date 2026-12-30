// SPDX-License-Identifier: AGPL-3.0-or-later
//! Amateur radio digital mode encode/decode. Moved here from hams_com's
//! proprietary hams_local_relay daemon specifically so decode
//! implementations can depend on GPL-3.0 reference code (e.g. an FT8/WSPR
//! decoder derived from or bound to the WSJT-X lineage) without a
//! license conflict -- an AGPL-3.0 project can incorporate GPL-3.0
//! dependencies; a proprietary/trade-secret one cannot. Licensing: AGPL-3.0-or-later. The Codec2 port is the
//! separate LGPL-2.1-only crate `ham_codec2`, re-exported here as `codec2_3200` / `codec2_1600`.
//! PSK31 is the separate LGPL-3.0-or-later crate `ham_psk31`, re-exported here as `psk31`.

// `no_std` support: with `--no-default-features` only the fixed-point Codec2 3200 path is built
// (core only, no heap, no floating point). Everything else needs `std`. See docs/CODEC2_NO_STD.md.
#![cfg_attr(not(feature = "std"), no_std)]

// AMBE codec family: ambe::float::<mode> (tia_102_baba, dstar, ambe_plus_2, general) and
// ambe::fixed::<mode>. AMBE+2 half-rate (ambe::float::ambe_plus_2 / ambe::fixed::ambe_plus_2) is
// gated off by default, pending patent clearance for any real deployment use -- see
// src/ambe/float/ambe_plus_2/mod.rs's own doc comment and
// src/ambe/float/ambe_plus_2/AMBE_PLUS_2_NOTES.md for the authorization history and scope.
// Build/test with `cargo build/test --features ambe_plus_2`.
#[cfg(feature = "std")]
pub mod ambe;
pub use ham_codec2::{codec2_1600, codec2_3200};
#[cfg(feature = "std")]
pub mod dmr_burst;
/// UDP socket for the DMR master link.
#[cfg(feature = "std")]
pub mod dmr_client;
#[cfg(feature = "std")]
pub mod dmr_crc;
/// DMR control signalling block fields.
#[cfg(feature = "std")]
pub mod dmr_csbk;
#[cfg(feature = "std")]
pub mod dmr_demod;
#[cfg(feature = "std")]
pub mod dmr_fec;
#[cfg(feature = "std")]
pub mod dmr_homebrew;
/// DMR link control, talker alias and embedded LC: who is talking (no vocoder).
#[cfg(feature = "std")]
pub mod dmr_lc;
/// DMR 4FSK modulator at baseband (bursts to frequency deviation; keys no transmitter).
#[cfg(feature = "std")]
pub mod dmr_mod;
#[cfg(feature = "std")]
pub mod dmr_rs;
/// DMR short link control.
#[cfg(feature = "std")]
pub mod dmr_short_lc;
/// DMR rate 3/4 trellis code.
#[cfg(feature = "std")]
pub mod dmr_trellis;
#[cfg(feature = "std")]
pub mod dstar;
/// D-STAR bit stream: header coding, voice frames and frame sync.
#[cfg(feature = "std")]
pub mod dstar_frame;
/// D-STAR GMSK modem at baseband (discriminator samples to bits and back).
#[cfg(feature = "std")]
pub mod dstar_gmsk;
#[cfg(feature = "std")]
pub mod dstar_reflector;
/// D-STAR slow data text message.
#[cfg(feature = "std")]
pub mod dstar_slow_data;
#[cfg(feature = "std")]
pub mod fano;
#[cfg(feature = "std")]
pub mod fst4;
#[cfg(feature = "std")]
pub mod ft8;
#[cfg(feature = "std")]
pub mod ftx;
#[cfg(feature = "std")]
pub mod golay;
pub mod jt4;
#[cfg(feature = "std")]
pub mod jt4_rx;
#[cfg(feature = "std")]
pub mod jt65;
#[cfg(feature = "std")]
pub mod jt9;
#[cfg(feature = "std")]
pub mod jt9_rx;
#[cfg(feature = "std")]
pub mod jt_code;
#[cfg(feature = "std")]
pub mod jtty;
#[cfg(feature = "std")]
pub mod mercury;
#[cfg(feature = "std")]
pub mod msk144;
#[cfg(feature = "std")]
pub use ham_psk31 as psk31;
/// NXDN 4800 bit/s modem at baseband (keys no transmitter).
#[cfg(feature = "std")]
pub mod nxdn_c4fm;
/// NXDN traffic channel frames (no voice decoding).
#[cfg(feature = "std")]
pub mod nxdn_frame;
/// Project 25 Phase 1 C4FM modem at baseband (keys no transmitter).
#[cfg(feature = "std")]
pub mod p25_c4fm;
/// Project 25 Phase 1 error control codes.
#[cfg(feature = "std")]
pub mod p25_fec;
/// Project 25 Phase 1 data units (no voice decoding).
#[cfg(feature = "std")]
pub mod p25_frame;
#[cfg(feature = "std")]
pub mod q65;
#[cfg(feature = "std")]
pub mod rtty;
#[cfg(feature = "std")]
pub mod timing_characterizer;
#[cfg(feature = "std")]
pub mod wspr;
#[cfg(feature = "std")]
pub mod wspr_decode;
#[cfg(feature = "std")]
pub mod wspr_sync;
#[cfg(feature = "std")]
pub mod ysf_c4fm;
#[cfg(feature = "std")]
pub mod ysf_client;
#[cfg(feature = "std")]
pub mod ysf_dch;
#[cfg(feature = "std")]
pub mod ysf_fich;
#[cfg(feature = "std")]
pub mod ysf_frame;
#[cfg(feature = "std")]
pub mod ysf_header;
#[cfg(feature = "std")]
pub mod ysf_reflector;
#[cfg(feature = "std")]
pub mod ysf_vd1;
#[cfg(feature = "std")]
pub mod ysf_voice;
