// SPDX-License-Identifier: AGPL-3.0-or-later
//! `radioctl-station`: the station-control layer of radioctl (external switches and power control).
//!
//! Placement: a new crate in the radioctl workspace (decided with Bruce, 2026-10-30; recorded in
//! `docs/DESIGN.md` and the to-do). It uses `radioctl-core` for the keyed-state of rigs and its
//! reconnect backoff, and the same rules: no global state, no runtime of its own (the caller
//! passes a tokio `Handle` where a task is needed), protocol code sans-IO, nothing switches at
//! start-up. Proposal: `RELAY_EXTERNAL_SWITCHES_AND_POWER_CONTROL.md`.
//!
//! - [`model`]: channels, devices, profiles and the station definition, with validation.
//! - [`gpio_map`]: the GPIO function-map format (TOML) and board models, with validation.
//! - [`cm6646`]: the CM6646 USB rig interface as a driver bank (GPIO over HID), with its amplifier key line.
//! - [`fx2`]: host side of the FX2LP Station I/O board (sans-IO: records, map requests, heartbeat, refusals).
//! - [`actor_link`]: the real rig actor behind the manager: spawn, respawn, the unkey pass.
//! - [`band_follow`]: a selector follows the rig's transmit frequency (`active_tx_frequency`), behind the interlock.
//! - [`channel`]: channel drivers, the virtual bank, the switchboard (commanded and confirmed
//!   state, break-before-make selectors, momentary pulses, debounced inputs).
//! - [`modbus`]: sans-IO Modbus framing and the coil relay driver (ASCII and RTU).
//! - [`homeassistant`]: the Home Assistant driver (WebSocket state events, REST service calls).
//! - [`ws`]: a small sans-IO WebSocket codec used by it.
//! - [`http_relay`]: Shelly Gen2 and Tasmota channel drivers.
//! - [`lifecycle`]: the radio lifecycle state machine (sans-IO).
//! - [`manager`]: lifecycle per radio, power button, reconnect with backoff, start-up reconcile.
//! - [`power_meter`]: external RF power meters (Elecraft KPA500 and KPA1500 reads), the freshness-checked
//!   feed behind `radioctl_core::power::RfPowerReader`, and a virtual meter for tests.
//! - [`rotator`]: rotator descriptions, the rotctld and GS-232 engines, the command handle.
//! - [`virtual_rotator`]: a virtual rotator (both protocols) for tests, served on a socket.
//! - [`record`]: the durable radio record (JSON, owner-only, atomic).
//! - [`spawner`]: the ready-made `RigSpawner` from rig descriptions and endpoints.
//! - [`station`]: the dependency graph, profiles, interlocks and the emergency all-off.

pub mod actor_link;
pub mod band_follow;
pub mod channel;
pub mod cm6646;
pub mod error;
pub mod fx2;
pub mod gpio_map;
pub mod homeassistant;
pub mod http_relay;
pub mod lifecycle;
pub mod manager;
pub mod modbus;
pub mod model;
pub mod power_meter;
pub mod record;
pub mod rotator;
pub mod spawner;
pub mod station;
pub mod tls;
pub mod virtual_rotator;
pub mod ws;

#[cfg(test)]
mod test_serial;
#[cfg(test)]
#[path = "../../../testdir.rs"]
mod testdir;
