// SPDX-License-Identifier: AGPL-3.0-or-later
//! All integration tests of this crate in one test binary (one link step instead of 13); each old test file is a module.
//! The `hil_*` modules drive real instruments and are `#[ignore]`d; run them with `--test-threads=1` so two never use the same unit at once.

#[path = "../support/radioctld_binary.rs"]
mod radioctld_binary;
#[path = "../../src/testdir.rs"]
mod testdir;

mod hil;
mod hil_audio;
mod hil_ch347;
mod hil_elad;
mod hil_example;
mod hil_glasgow;
mod hil_radioctl;
mod hil_rx888;
mod hil_sa;
mod hil_usb_blaster;
mod proc_e2e;
mod radioctl_e2e;
mod radioctl_guard;
