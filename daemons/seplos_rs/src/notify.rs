// SPDX-License-Identifier: AGPL-3.0-or-later
//! The systemd watchdog ping (`sd_notify`), written by hand so the crate needs no dependency: one
//! datagram to the socket named in `$NOTIFY_SOCKET`.

use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};

// [@ANCHOR: seplos_rs_notify]
/// Send `message` (for example `WATCHDOG=1`) to the notify socket `path`; a leading `@` names an
/// abstract socket. `None` (not run by systemd, or no watchdog) does nothing and succeeds.
pub fn notify(path: Option<&str>, message: &str) -> std::io::Result<()> {
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    let sock = UnixDatagram::unbound()?;
    if let Some(name) = path.strip_prefix('@') {
        let addr = SocketAddr::from_abstract_name(name.as_bytes())?;
        sock.send_to_addr(message.as_bytes(), &addr)?;
    } else {
        sock.send_to(message.as_bytes(), path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: seplos_rs_notify]
    #[test]
    fn the_message_arrives_on_a_path_socket_and_no_socket_is_a_no_op() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("notify");
        let rx = UnixDatagram::bind(&path).expect("bind");
        notify(path.to_str(), "WATCHDOG=1").expect("send");
        let mut buf = [0u8; 32];
        let n = rx.recv(&mut buf).expect("recv");
        assert_eq!(&buf[..n], b"WATCHDOG=1");
        assert!(notify(None, "WATCHDOG=1").is_ok());
        assert!(notify(Some(""), "WATCHDOG=1").is_ok());
        assert!(
            notify(dir.path().join("absent").to_str(), "WATCHDOG=1").is_err(),
            "a dead socket is an error the caller may ignore"
        );
    }

    // Tests [@ANCHOR: seplos_rs_notify]
    #[test]
    fn the_message_arrives_on_an_abstract_socket() {
        let name = format!("seplos_rs_test_{}", std::process::id());
        let addr = SocketAddr::from_abstract_name(name.as_bytes()).expect("addr");
        let rx = UnixDatagram::bind_addr(&addr).expect("bind");
        notify(Some(&format!("@{name}")), "WATCHDOG=1").expect("send");
        let mut buf = [0u8; 32];
        let n = rx.recv(&mut buf).expect("recv");
        assert_eq!(&buf[..n], b"WATCHDOG=1");
    }
}
