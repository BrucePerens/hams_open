// SPDX-License-Identifier: AGPL-3.0-or-later
//! All integration tests of this crate in one test binary (one link step instead of 10); each old test file is a module.

mod bcast;
mod bcast_errors;
mod bcast_overflow;
#[cfg(feature = "x509")]
mod bin_errors;
#[cfg(feature = "x509")]
mod certs;
mod chain;
mod coverage_gaps;
mod crl_sub;
mod daemon;
mod delegation;
#[cfg(feature = "x509")]
mod delegation_files;
mod delegation_flood;
#[cfg(feature = "x509")]
mod delegation_proof;
mod flood;
mod fuzz_inputs;
mod hosts;
mod hub_cert;
#[cfg(feature = "x509")]
mod hub_issue;
#[cfg(feature = "x509")]
mod hub_router_cert;
mod kernel;
mod linkconf;
mod lsdb;
mod node_hosts;
#[cfg(feature = "x509")]
mod own_publish;
mod probe;
mod publish_and_admission;
mod rank;
mod router;
mod routing;
mod store;
mod vectors;
