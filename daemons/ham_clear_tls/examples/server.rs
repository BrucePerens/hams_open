// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Bruce Perens K6BP

//! Answer calls and echo each line back.
//! `cargo run --example server -- ME.pem 0.0.0.0:7373 [--root ROOT.pem] [--crl LIST]...`

#[path = "common/mod.rs"]
mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (station, address) =
        common::endpoint("server ME.pem LISTEN_ADDRESS:PORT [--root ROOT.pem] [--crl LIST]...")?;
    let listener = TcpListener::bind(&address)?;
    println!("listening on {address}");
    for tcp in listener.incoming() {
        let tcp = tcp?;
        tcp.set_read_timeout(Some(Duration::from_secs(600)))?;
        // One caller at a time keeps the example short; a real program starts a thread here.
        let mut link = match station.accept(tcp) {
            Ok(link) => link,
            Err(e) => {
                eprintln!("refused: {e}");
                continue;
            }
        };
        println!(
            "{} connected, suite {:#06x}",
            link.peer_callsign(),
            link.suite()
        );
        let mut buf = [0; 4096];
        loop {
            match link.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => link.write_all(&buf[..n])?,
                Err(e) => {
                    eprintln!("link lost: {e}");
                    break;
                }
            }
        }
    }
    Ok(())
}
