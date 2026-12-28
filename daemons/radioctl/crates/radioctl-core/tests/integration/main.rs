// SPDX-License-Identifier: AGPL-3.0-or-later
//! All integration tests of this crate in one test binary (one link step instead of 9); each old test file is a module.

mod actor;
mod baud_probe;
mod conventions;
mod easy;
mod net;
mod stages;
mod transports;
mod tx_actor;
mod usb_libusb;
mod usb_link;
