// SPDX-License-Identifier: AGPL-3.0-or-later
//! Authenticated, unencrypted SSH for amateur radio (HAM-0004): every byte is readable on the air, every packet carries an
//! HMAC-SHA-256, and both ends prove a callsign with a hams.com certificate presented in the connection. Nothing is looked up
//! online. See the crate README.

mod identity;
mod session;
mod trust;

pub use identity::Identity;
pub use russh;
pub use session::{
    accept, connect, connect_stream, Client, Config, Connection, ExpectedServer, Output, Session,
};
pub use trust::{Peer, Role, Trust};

/// The TCP port of HAM-0004 and HAM-0003.
pub const PORT: u16 = 2022;

// [@ANCHOR: ham_clear_ssh_error]
/// Why a certificate or a connection was refused.
#[derive(Debug)]
pub enum Error {
    /// A file could not be read.
    Io(std::io::Error),
    /// A certificate, key, root bundle or revocation list of our own could not be used.
    Setup(String),
    /// The peer's certificate or identity was refused.
    Refused(String),
    /// The SSH protocol failed (including a packet whose MAC does not verify).
    Ssh(russh::Error),
}

impl std::fmt::Display for Error {
    // [@ANCHOR: ham_clear_ssh_error_display]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Setup(s) => write!(f, "setup: {s}"),
            Error::Refused(s) => write!(f, "refused: {s}"),
            Error::Ssh(e) => write!(f, "ssh: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<russh::Error> for Error {
    fn from(e: russh::Error) -> Self {
        Error::Ssh(e)
    }
}
