// SPDX-License-Identifier: AGPL-3.0-or-later
//! Two small formal models of radioctl's transmit protocol. See manual chapter 17
//! (`docs/manual/17-transmit-protocol.md`) for what the protocol is and what these prove.
//!
//! - [`port`]: the PTT-on critical section and the hand-off between the radio actor and an off-only sender, checked by `loom`
//!   over every thread interleaving (and every C11 memory-order behaviour loom models).
//! - [`protocol`]: the whole protocol (radio actors, a switch owner, leases, off-only layers, message delay and loss, actor
//!   death), checked by `stateright` over every reachable state of a bounded configuration.
pub mod keying;
pub mod port;
pub mod protocol;
