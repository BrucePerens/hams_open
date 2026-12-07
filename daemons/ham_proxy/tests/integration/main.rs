// SPDX-License-Identifier: AGPL-3.0-or-later
//! All integration tests of this crate in one test binary (one link step instead of 20); each old test file is a module.

mod common;

mod body;
mod callsign_cert;
mod crypto;
mod dane;
mod fuzz_certs;
mod fuzz_peers;
mod fuzz_pure;
mod gateway;
mod gateway_port;
mod idle;
mod indicator;
mod lan;
mod login;
mod member_local;
mod policy;
mod proxy;
mod resolve;
mod session;
mod sign_key_cli;
mod strip_x_ham;
