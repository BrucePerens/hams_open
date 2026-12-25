// SPDX-License-Identifier: AGPL-3.0-or-later
//! Monitor for SEPLOS BMS batteries (protocol 2.0) that runs user-defined commands when the
//! battery enters and leaves an emergency state. See [`emergency`] for the exact rules.

pub mod clock;
pub mod emergency;
pub mod heater;
pub mod history;
pub mod link;
pub mod notify;
pub mod protocol;
pub mod snapshot;
pub mod status_report;
pub mod sun;
pub mod telemetry;
pub mod web;
