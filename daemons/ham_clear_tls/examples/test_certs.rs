// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Bruce Perens K6BP

//! Make throw-away TEST certificates (their own root, not hams.com) to try the examples without a hams.com certificate.
//! `cargo run --example test_certs -- DIRECTORY` writes `root.pem`, `server.pem` (station N0SRV) and `client.pem` (member N0CLI).

#[path = "../tests/support/mod.rs"]
mod support;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::path::PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or("usage: test_certs DIRECTORY")?,
    );
    std::fs::create_dir_all(&dir)?;
    let ca = support::Ca::new()?;
    std::fs::write(dir.join("root.pem"), ca.root_pem())?;
    std::fs::write(dir.join("server.pem"), ca.station("N0SRV")?.pem)?;
    std::fs::write(dir.join("client.pem"), ca.member("N0CLI")?.pem)?;
    println!("test certificates written to {}", dir.display());
    Ok(())
}
