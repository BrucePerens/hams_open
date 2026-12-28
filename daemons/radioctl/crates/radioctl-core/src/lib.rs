// SPDX-License-Identifier: AGPL-3.0-or-later
//! `radioctl-core`: the typed vocabulary and the rig actor of radioctl.
//!
//! Design rules (see `docs/DESIGN.md`): no global state, no library-wide lock, no runtime of
//! its own by default (the caller supplies a tokio runtime `Handle`), units in type names,
//! protocol engines sans-IO.

pub mod backoff;
pub mod baud_probe;
pub mod capability;
pub mod description;
pub mod engine;
pub mod error;
pub mod event;
pub mod keyer;
pub mod net;
pub mod op;
pub mod poll;
pub mod power;
pub mod prelude;
pub mod rig;
pub mod rigfile;
pub mod scope;
pub mod serial;
pub mod tcp;
pub mod transcript;
pub mod transport;
pub mod transverter;
pub mod tx_actor;
pub mod tx_switch;
pub mod txstate;
pub mod units;
pub mod usb;
pub mod usb_device;
#[cfg(feature = "usb")]
pub mod usb_libusb;
pub mod usb_link;
pub mod usb_wire;
