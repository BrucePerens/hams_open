// SPDX-License-Identifier: AGPL-3.0-or-later
//! All integration tests of this crate in one test binary (one link step instead of 25); each old test file is a module.

mod common;
#[path = "../../../../testdir.rs"]
mod testdir;

mod arbitration;
mod cat_power;
mod drt1;
mod help;
mod hostile;
mod levels;
mod limits;
mod link_down_transmit;
mod manual;
mod manual_covers;
mod meters;
mod parser_props;
mod protocol;
mod radiod_served;
mod rigctl_oracle;
mod rotator;
mod selftest_cli;
mod selftest_update;
mod serial_pty;
mod service_refusals;
mod station_follow;
mod stop_signals;
mod strength_icom;
mod strength_kenwood;
mod strength_props;
mod strength_yaesu;
mod ts890_lan;
mod usb;
