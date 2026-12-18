// SPDX-License-Identifier: AGPL-3.0-or-later
//! All integration tests of this crate in one test binary (one link step instead of 8); each old test file is a module.

#[path = "../../src/test_serial.rs"]
mod test_serial;
#[path = "../../../../testdir.rs"]
mod testdir;

mod actor_link;
mod amp_key;
mod band_follow;
mod cat_power;
mod homeassistant;
mod modbus_pty;
mod rotator;
mod rotator_pty;
mod spawner;
mod switch_vs_keying;
