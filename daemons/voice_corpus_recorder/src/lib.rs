// SPDX-License-Identifier: AGPL-3.0-or-later
//! Receive-only recorder for the callsign speech corpus: finds SSB voice on the HF phone sub-bands in a `radiod`
//! receiver's spectrum, opens a demodulated channel on each signal, and writes each transmission period as a WAV
//! (optionally FLAC) segment with a JSON sidecar. It also decodes FT8 on the usual dial frequencies into a daily
//! JSON-lines log, which the labelling step uses as on-air evidence of who was on the band.
//!
//! It talks to `radiod` only through [`radiod_client`]'s closed command schema on loopback multicast (TTL 0), so
//! nothing leaves the host and nothing can transmit. Channel ids (SSRCs) come from `ssrc_base` upward; on a host
//! where the relay's shared-receiver gateway also runs, `ssrc_base` must be above `0xEFFF_FFFF` (the gateway closes
//! unknown channels in its own range) and clear of the relay rigs' block at `0xF000_0000` (4096 ids).
//!
//! Modules: [`config`] settings, [`detect`] signal finding and channel tracking, [`segment`] audio files,
//! [`ft8log`] FT8 slots and log, [`utc`] time stamps, [`run`] the two loops.

pub mod config;
pub mod detect;
pub mod ft8log;
pub mod run;
pub mod segment;
pub mod utc;

#[cfg(test)]
mod testdir;
