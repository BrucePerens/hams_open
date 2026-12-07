// SPDX-License-Identifier: AGPL-3.0-or-later
//! A Mercury-compatible HF data modem: the physical layer (MFSK floor mode, OFDM data modes, LDPC, interleaver, CRC, framing,
//! NAV tones), the carousel ARQ and the connect handshake. Written from our own spec of the Mercury protocol, interoperable with
//! Mercury (Rhizomatica, GPL-3.0); no Mercury code is copied. Pure sample and byte processing: no audio device, no sockets, no
//! radio control, no clock. See `docs/stories/mercury_modem.md` and the README's Mercury section.

/// The carousel ARQ: erasure-coded blocks, control and data frames, timing-master turn rules, link adaptation.
pub mod arq;
/// The call and accept frames that open a session.
pub mod connect;
/// The MFSK floor mode: modulator, demodulator, LDPC (rate 8/16), CRC, arithmetic-coded callsigns.
pub mod mfsk;
/// The OFDM data modes (DATAC family) and their accumulator LDPC codes.
pub mod ofdm;
/// The short on-air patterns (ack, break, hail) and their detectors.
pub mod patterns;
/// The PSK3 data frame and the PSKC control frame (Mercury 1.9.27): three-carrier differential QPSK, no preamble.
pub mod psk;
/// The session layer: connect, data, hang-up, over the ARQ and the modem frames.
pub mod session;
