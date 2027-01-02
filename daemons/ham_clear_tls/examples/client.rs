// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Bruce Perens K6BP

//! Call a station, send one line, print the echo.
//! `cargo run --example client -- ME.pem HOST:PORT [--station CALL] [--root ROOT.pem] [--crl LIST]...`

#[path = "common/mod.rs"]
mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (station, address) = common::endpoint(
        "client ME.pem HOST:PORT [--station CALL] [--root ROOT.pem] [--crl LIST]...",
    )?;
    let args: Vec<String> = std::env::args().collect();
    let wanted = args
        .iter()
        .position(|a| a == "--station")
        .and_then(|i| args.get(i + 1));
    let tcp = TcpStream::connect(&address)?;
    tcp.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut link = station.connect(tcp, wanted.map(String::as_str))?;
    println!(
        "connected to {}, suite {:#06x}",
        link.peer_callsign(),
        link.suite()
    );
    link.write_all(b"hello from the client\n")?;
    let mut reply = [0; 4096];
    let n = link.read(&mut reply)?;
    print!("echo: {}", String::from_utf8_lossy(&reply[..n]));
    link.close()?;
    Ok(())
}
