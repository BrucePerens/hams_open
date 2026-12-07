// SPDX-License-Identifier: AGPL-3.0-or-later
//! All integration tests of this crate in one test binary (one link step instead of 18); each old test file is a module.

mod common;

mod boundary;
mod dane;
mod deprecation;
mod deprecation_advance;
mod deprecation_chain_cap;
mod directory;
mod directory_fields;
mod fuzz_inputs;
mod fuzz_parsers;
mod gossip_catch_up;
mod log_line_control;
mod login;
mod peers;
mod peers_refused;
mod policy;
mod signed_list;
mod signed_list_utc;
mod siit;
