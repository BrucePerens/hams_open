// SPDX-License-Identifier: AGPL-3.0-or-later
//! All integration tests of this crate in one test binary (one link step instead of 6); each old test file is a module.

#[cfg(unix)]
mod common;

mod broker;
mod cli;
mod conventions;
mod fuzz_parser;
mod hub_netns;
mod windows_service;
