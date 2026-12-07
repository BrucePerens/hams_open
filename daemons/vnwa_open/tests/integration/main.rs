// SPDX-License-Identifier: AGPL-3.0-or-later
//! All integration tests of this crate in one test binary (one link step instead of 5); each old test file is a module.
//! The `hil_*` modules drive real hardware and are `#[ignore]`d; run them with `--test-threads=1` so two never use the unit at once.

#[path = "../../src/testdir.rs"]
mod testdir;

mod cli;
mod hil_monitor;
mod hil_overrun;
mod hil_sweep;
mod soak_gonogo;
