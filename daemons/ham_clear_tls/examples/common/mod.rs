// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Bruce Perens K6BP

//! Command line shared by the two examples.

use ham_clear_tls::{Endpoint, Identity, Trust};

/// The station and the address from `ME.pem ADDRESS [--root ROOT.pem] [--crl LIST]...`.
pub fn endpoint(usage: &str) -> Result<(Endpoint, String), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [me, address, ..] = args.as_slice() else {
        return Err(format!("usage: {usage}").into());
    };
    let values = |flag: &'static str| {
        args.windows(2)
            .filter(move |w| w[0] == flag)
            .map(|w| w[1].clone())
    };
    let mut trust = match values("--root").next() {
        Some(path) => Trust::with_root_pem(&std::fs::read(path)?)?,
        None => Trust::hams()?,
    };
    for path in values("--crl") {
        trust.add_crl(&std::fs::read(path)?)?;
    }
    Ok((
        Endpoint::new(Identity::from_pem_file(me)?, trust),
        address.clone(),
    ))
}
