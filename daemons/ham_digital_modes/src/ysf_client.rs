// SPDX-License-Identifier: AGPL-3.0-or-later

//! The UDP side of a System Fusion reflector link: one socket around `YsfLink`, polled by the caller. Tested
//! against a fake reflector on loopback only; it has never been connected to a real reflector.

use std::io::{self, ErrorKind};
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use crate::ysf_reflector::{YsfData, YsfLink, YsfLinkAction, YsfLinkState};

/// A client of one reflector.
#[derive(Debug)]
// [@ANCHOR: ham_digital_modes:YsfClient]
pub struct YsfClient {
    socket: UdpSocket,
    link: YsfLink,
    reflector: SocketAddr,
    started: Instant,
}

impl YsfClient {
    /// Opens a socket and sends the first poll under the operator's own callsign.
    // [@ANCHOR: ham_digital_modes:YsfClient_connect]
    pub fn connect(reflector: SocketAddr, callsign: &str) -> io::Result<Self> {
        let local: SocketAddr = if reflector.is_ipv4() {
            (std::net::Ipv4Addr::UNSPECIFIED, 0).into()
        } else {
            (std::net::Ipv6Addr::UNSPECIFIED, 0).into()
        };
        let mut client = YsfClient {
            socket: UdpSocket::bind(local)?,
            link: YsfLink::new(callsign),
            reflector,
            started: Instant::now(),
        };
        let poll = client.link.start(0, reflector);
        client.act(poll)?;
        Ok(client)
    }

    pub fn state(&self) -> &YsfLinkState {
        self.link.state()
    }

    /// Waits up to `wait` (more than zero) for one datagram, then does the link's timed work. Returns what the
    /// caller has to know: `Linked`, `Received`, `Lost` or `Nothing`.
    // [@ANCHOR: ham_digital_modes:YsfClient_poll]
    pub fn poll(&mut self, wait: Duration) -> io::Result<YsfLinkAction> {
        self.socket.set_read_timeout(Some(wait))?;
        let mut buf = [0u8; 512];
        match self.socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                let now = self.now_ms();
                let action = self.link.on_datagram(now, from, &buf[..n]);
                let event = self.act(action)?;
                if event != YsfLinkAction::Nothing {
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
        self.act(action)
    }

    /// Sends one voice or data frame. `false` when nothing went out: not linked, or the transmit gate not held.
    // [@ANCHOR: ham_digital_modes:YsfClient_send]
    pub fn send(&mut self, data: YsfData, tx_gate_held: bool) -> io::Result<bool> {
        let action = self.link.send_data(data, tx_gate_held);
        let sends = matches!(action, YsfLinkAction::Send(_));
        self.act(action)?;
        Ok(sends)
    }

    /// Tells the reflector this link is closing.
    // [@ANCHOR: ham_digital_modes:YsfClient_close]
    pub fn close(&mut self) -> io::Result<()> {
        let action = self.link.stop();
        self.act(action)?;
        Ok(())
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Carries out a `Send`; anything else is passed back.
    // [@ANCHOR: ham_digital_modes:YsfClient_act]
    fn act(&mut self, action: YsfLinkAction) -> io::Result<YsfLinkAction> {
        match action {
            YsfLinkAction::Send(bytes) => {
                self.socket.send_to(&bytes, self.reflector)?;
                Ok(YsfLinkAction::Nothing)
            }
            other => Ok(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ysf_reflector::YsfPacket;

    fn read(r: &UdpSocket) -> (YsfPacket, SocketAddr) {
        let mut buf = [0u8; 512];
        let (n, from) = r.recv_from(&mut buf).unwrap();
        (YsfPacket::parse(&buf[..n]).unwrap(), from)
    }

    fn frame() -> YsfData {
        YsfData {
            gateway: "OTHER".to_string(),
            source: "N0CALL".to_string(),
            destination: "ALL".to_string(),
            frame: 1,
            end: false,
            payload: [0x5a; 120],
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:YsfClient]
    // Tests [@ANCHOR: ham_digital_modes:YsfClient_connect]
    // Tests [@ANCHOR: ham_digital_modes:YsfClient_poll]
    // Tests [@ANCHOR: ham_digital_modes:YsfClient_send]
    // Tests [@ANCHOR: ham_digital_modes:YsfClient_close]
    // Tests [@ANCHOR: ham_digital_modes:YsfClient_act]
    #[test]
    fn links_to_a_loopback_reflector_passes_frames_both_ways_and_closes() {
        let r = UdpSocket::bind("127.0.0.1:0").unwrap();
        r.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut c = YsfClient::connect(r.local_addr().unwrap(), "N0CALL").unwrap();
        let (first, from) = read(&r);
        assert_eq!(
            first,
            YsfPacket::Poll {
                name: "N0CALL".to_string()
            }
        );
        assert!(!c.send(frame(), true).unwrap()); // not linked yet
        let reply = YsfPacket::Poll {
            name: "FAKE".to_string(),
        };
        r.send_to(&reply.encode(), from).unwrap();
        assert_eq!(
            c.poll(Duration::from_secs(5)).unwrap(),
            YsfLinkAction::Linked("FAKE".to_string())
        );

        r.send_to(&YsfPacket::Data(frame()).encode(), from).unwrap();
        assert_eq!(
            c.poll(Duration::from_secs(5)).unwrap(),
            YsfLinkAction::Received(frame())
        );
        assert!(!c.send(frame(), false).unwrap()); // gate not held
        assert!(c.send(frame(), true).unwrap());
        // The first thing the reflector sees next is the gated frame, so nothing went out without the gate.
        let YsfPacket::Data(got) = read(&r).0 else {
            panic!("not a data packet");
        };
        assert_eq!(got.gateway, "N0CALL");
        c.close().unwrap();
        assert_eq!(
            read(&r).0,
            YsfPacket::Unlink {
                callsign: "N0CALL".to_string()
            }
        );
        assert_eq!(c.state(), &YsfLinkState::Unlinked);
    }
}
