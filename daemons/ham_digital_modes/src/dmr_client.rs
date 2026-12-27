// SPDX-License-Identifier: AGPL-3.0-or-later

//! The UDP side of the Homebrew link: one socket around `DmrLink`, polled by the caller. Tested against a fake
//! master on loopback only; it has never been connected to a real DMR network.

use std::io::{self, ErrorKind};
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use crate::dmr_homebrew::{DmrConfig, DmrData, DmrLink, DmrLinkAction, DmrLinkState};

/// A hotspot-style client of one master.
#[derive(Debug)]
// [@ANCHOR: ham_digital_modes:DmrClient]
pub struct DmrClient {
    socket: UdpSocket,
    link: DmrLink,
    started: Instant,
}

impl DmrClient {
    /// Opens a socket and sends the login. `id` is the operator's own DMR ID and `password` the hotspot password
    /// of that member on this master.
    // [@ANCHOR: ham_digital_modes:DmrClient_connect]
    pub fn connect(
        master: SocketAddr,
        id: u32,
        password: &str,
        config: DmrConfig,
    ) -> io::Result<Self> {
        let local: SocketAddr = if master.is_ipv4() {
            (std::net::Ipv4Addr::UNSPECIFIED, 0).into()
        } else {
            (std::net::Ipv6Addr::UNSPECIFIED, 0).into()
        };
        let socket = UdpSocket::bind(local)?;
        let mut client = DmrClient {
            socket,
            link: DmrLink::new(id, password, config),
            started: Instant::now(),
        };
        let login = client.link.start(0, master);
        client.act(master, login)?;
        Ok(client)
    }

    pub fn state(&self) -> &DmrLinkState {
        self.link.state()
    }

    /// Waits up to `wait` (more than zero) for one datagram, then does the link's timed work. Returns what the
    /// caller has to know: `Linked`, `Received`, `Refused`, `Lost` or `Nothing`.
    // [@ANCHOR: ham_digital_modes:DmrClient_poll]
    pub fn poll(&mut self, wait: Duration) -> io::Result<DmrLinkAction> {
        self.socket.set_read_timeout(Some(wait))?;
        let mut buf = [0u8; 512];
        match self.socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                let action = self.link.on_datagram(self.now_ms(), from, &buf[..n]);
                let event = self.act(from, action)?;
                if event != DmrLinkAction::Nothing {
                    return Ok(event);
                }
            }
            // A refused port is reported on the next read on some systems; the link times out by itself.
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::ConnectionReset
                ) => {}
            Err(e) => return Err(e),
        }
        let now = self.now_ms();
        let action = self.link.tick(now);
        match self.link.master() {
            Some(master) => self.act(master, action),
            None => Ok(action),
        }
    }

    /// Sends one voice or data burst. `false` when nothing went out: not linked, or the transmit gate not held.
    // [@ANCHOR: ham_digital_modes:DmrClient_send]
    pub fn send(&mut self, data: DmrData, tx_gate_held: bool) -> io::Result<bool> {
        let now = self.now_ms();
        let (Some(master), DmrLinkAction::Send(bytes)) = (
            self.link.master(),
            self.link.send_data(now, data, tx_gate_held),
        ) else {
            return Ok(false);
        };
        self.socket.send_to(&bytes, master)?;
        Ok(true)
    }

    /// Tells the master this link is closing.
    // [@ANCHOR: ham_digital_modes:DmrClient_close]
    pub fn close(&mut self) -> io::Result<()> {
        let action = self.link.stop();
        if let Some(master) = self.link.master() {
            self.act(master, action)?;
        }
        Ok(())
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Carries out a `Send`; anything else is passed back.
    // [@ANCHOR: ham_digital_modes:DmrClient_act]
    fn act(&mut self, to: SocketAddr, action: DmrLinkAction) -> io::Result<DmrLinkAction> {
        match action {
            DmrLinkAction::Send(bytes) => {
                self.socket.send_to(&bytes, to)?;
                Ok(DmrLinkAction::Nothing)
            }
            other => Ok(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dmr_homebrew::{dmr_sha256, DmrPacket};

    const ID: u32 = 1_234_567;
    const SALT: [u8; 4] = [1, 2, 3, 4];

    fn master() -> (UdpSocket, SocketAddr) {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let addr = socket.local_addr().unwrap();
        (socket, addr)
    }

    fn read(m: &UdpSocket) -> (Vec<u8>, SocketAddr) {
        let mut buf = [0u8; 512];
        let (n, from) = m.recv_from(&mut buf).unwrap();
        (buf[..n].to_vec(), from)
    }

    fn ack(m: &UdpSocket, to: SocketAddr, tail: [u8; 4]) {
        m.send_to(&DmrPacket::Ack { tail }.encode(), to).unwrap();
    }

    fn burst() -> DmrData {
        DmrData {
            seq: 0,
            source: ID,
            destination: 9,
            repeater: 0,
            flags: 0,
            stream_id: 1,
            burst: [0x5a; 33],
        }
    }

    /// Answers login and checks the password hash; returns the client's address and whether the hash was right.
    fn challenge(m: &UdpSocket, client: &mut DmrClient) -> (SocketAddr, bool) {
        let (login, from) = read(m);
        assert_eq!(DmrPacket::parse(&login), Ok(DmrPacket::Login { id: ID }));
        ack(m, from, SALT);
        client.poll(Duration::from_secs(5)).unwrap();
        let (auth, _) = read(m);
        let expected = dmr_sha256(&[SALT.as_slice(), b"secret"].concat());
        let right = DmrPacket::parse(&auth)
            == Ok(DmrPacket::Auth {
                id: ID,
                hash: expected,
            });
        (from, right)
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrClient]
    // Tests [@ANCHOR: ham_digital_modes:DmrClient_connect]
    // Tests [@ANCHOR: ham_digital_modes:DmrClient_send]
    // Tests [@ANCHOR: ham_digital_modes:DmrClient_close]
    // Tests [@ANCHOR: ham_digital_modes:DmrClient_act]
    #[test]
    fn links_to_a_loopback_master_passes_data_both_ways_and_closes() {
        let (m, addr) = master();
        let mut c = DmrClient::connect(addr, ID, "secret", DmrConfig::default()).unwrap();
        let (from, right) = challenge(&m, &mut c);
        assert!(right);
        ack(&m, from, ID.to_be_bytes());
        c.poll(Duration::from_secs(5)).unwrap();
        assert!(read(&m).0.starts_with(b"RPTC"));
        assert!(!c.send(burst(), true).unwrap()); // not linked yet
        ack(&m, from, ID.to_be_bytes());
        assert_eq!(
            c.poll(Duration::from_secs(5)).unwrap(),
            DmrLinkAction::Linked
        );

        m.send_to(&DmrPacket::Data(burst()).encode(), from).unwrap();
        assert_eq!(
            c.poll(Duration::from_secs(5)).unwrap(),
            DmrLinkAction::Received(burst())
        );
        assert!(!c.send(burst(), false).unwrap()); // gate not held
        assert!(c.send(burst(), true).unwrap());
        // The first thing the master sees next is the gated burst, so nothing went out without the gate.
        let Ok(DmrPacket::Data(got)) = DmrPacket::parse(&read(&m).0) else {
            panic!("not a data packet");
        };
        assert_eq!(got.repeater, ID);
        c.close().unwrap();
        assert_eq!(
            DmrPacket::parse(&read(&m).0),
            Ok(DmrPacket::Close { id: ID })
        );
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrClient_poll]
    #[test]
    fn a_wrong_password_is_refused() {
        let (m, addr) = master();
        let mut c = DmrClient::connect(addr, ID, "wrong", DmrConfig::default()).unwrap();
        let (from, right) = challenge(&m, &mut c);
        assert!(!right);
        m.send_to(&DmrPacket::Nak { id: ID }.encode(), from)
            .unwrap();
        assert_eq!(
            c.poll(Duration::from_secs(5)).unwrap(),
            DmrLinkAction::Refused
        );
        assert_eq!(c.state(), &DmrLinkState::Unlinked);
    }
}
