// SPDX-License-Identifier: AGPL-3.0-or-later

//! The client side of the D-STAR reflector UDP protocols DExtra (port 30001) and DCS (port 30051): packet layouts
//! and a link state machine with no I/O.
//!
//! Our own implementation: nothing is copied. The layouts were read, for facts only, from G4KLX's ircDDBGateway.
//! DPlus is not implemented (it needs registration with its trust server).
//!
//! `C` is the caller's callsign padded to 8, `M` its module letter, `R` the reflector's module letter.
//!
//! | Packet | Protocol | Bytes | Layout |
//! |---|---|---|---|
//! | link | DExtra | 11 | `C`, `M`, `R`, 0 |
//! | unlink | DExtra | 11 | `C`, `M`, space, 0 |
//! | link | DCS | 519 | `C`, `M`, `R`, 0, reflector name (8), 500 bytes of client description (sent as zeros) |
//! | unlink | DCS | 19 | `C`, `M`, space, 0, reflector name (8) |
//! | accept, refuse | both | 14 | `C`, `M`, `R`, `ACK` or `NAK`, 0 |
//! | keepalive | DExtra | 9 | callsign (8), 0; each side sends its own |
//! | keepalive | DCS | 17 or 22 | from the reflector; answered with 17: `C` with `M` in byte 7, 0, reflector with `R` in byte 7 |
//! | header | DExtra | 56 | `DSVT`, `10 00 00 00 20 00 02 01`, stream id (2), `80`, 41-byte routing header |
//! | voice | DExtra | 27 | `DSVT`, `20 00 00 00 20 00 02 01`, stream id (2), sequence, 9 AMBE, 3 slow data |
//! | voice | DCS | 100 | `0001`, header without checksum (39), stream id (2), sequence, 9 AMBE, 3 slow data, frame counter (3), `01 00 21`, 36 bytes of text |
//!
//! The sequence byte runs 0 to 20; bit `0x40` marks the last frame of a transmission.

use crate::dstar::{dstar_checksum_verify, DStarHeader, DStarHeaderError};
use std::net::SocketAddr;

/// Milliseconds between DExtra keepalives.
pub const DSTAR_POLL_INTERVAL_MS: u64 = 10_000;
/// Milliseconds without any packet from the reflector after which the link is lost.
pub const DSTAR_LINK_TIMEOUT_MS: u64 = 60_000;
/// Milliseconds before an unanswered link request is sent again.
pub const DSTAR_CONNECT_RETRY_MS: u64 = 2_000;
/// Milliseconds after which an unanswered link request is given up.
pub const DSTAR_CONNECT_TIMEOUT_MS: u64 = 30_000;

const END_BIT: u8 = 0x40;

/// Which reflector family the link speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DStarProtocol]
pub enum DStarProtocol {
    DExtra,
    Dcs,
}

/// One 20 ms voice frame.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DStarVoice]
pub struct DStarVoice {
    pub stream_id: u16,
    /// Position in the 21-frame superframe, 0..=20.
    pub seq: u8,
    /// True on the last frame of a transmission.
    pub end: bool,
    pub ambe: [u8; 9],
    pub slow_data: [u8; 3],
}

/// Where a link stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DStarLinkState]
pub enum DStarLinkState {
    Unlinked,
    Linking,
    Linked,
}

/// What the caller should do after feeding the link an event.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DStarLinkAction]
pub enum DStarLinkAction {
    Nothing,
    /// Send these bytes to the reflector.
    Send(Vec<u8>),
    Linked,
    /// The reflector refused the link.
    Refused,
    /// The reflector unlinked us or went silent.
    Lost,
    /// The routing header of a transmission (on DCS, reported when the stream id changes).
    Header {
        stream_id: u16,
        header: DStarHeader,
    },
    Voice(DStarVoice),
    /// DCS only: the first frame of a transmission, which carries both.
    HeaderAndVoice {
        header: DStarHeader,
        voice: DStarVoice,
    },
}

/// One client's link to one reflector module. It does no I/O and reads no clock: the caller passes the time in
/// milliseconds and sends what it is told to send. Datagrams from any address other than the one given to `start`
/// are ignored.
#[derive(Debug, Clone)]
// [@ANCHOR: ham_digital_modes:DStarLink]
pub struct DStarLink {
    protocol: DStarProtocol,
    callsign: String,
    module: char,
    reflector: String,
    reflector_module: char,
    state: DStarLinkState,
    addr: Option<SocketAddr>,
    started_ms: u64,
    last_sent_ms: u64,
    last_heard_ms: u64,
    /// The stream whose header was last reported (DCS repeats it in every frame).
    rx_stream: Option<u16>,
    /// The transmission in progress: stream id and header.
    tx: Option<(u16, DStarHeader)>,
    tx_counter: u32,
}

/// `text` cut to `width - 1` characters and space padded to `width`, then `last` in the final position.
// [@ANCHOR: ham_digital_modes:dstar_call_field]
fn call_field(text: &str, last: char) -> String {
    let mut s: String = text
        .chars()
        .filter(char::is_ascii_graphic)
        .take(7)
        .collect();
    while s.len() < 7 {
        s.push(' ');
    }
    s.push(last);
    s
}

impl DStarLink {
    /// `module` is our own module letter; `reflector` the reflector's name, such as `XRF030` or `DCS001`.
    pub fn new(
        protocol: DStarProtocol,
        callsign: &str,
        module: char,
        reflector: &str,
        reflector_module: char,
    ) -> Self {
        DStarLink {
            protocol,
            callsign: callsign.to_string(),
            module,
            reflector: reflector.to_string(),
            reflector_module,
            state: DStarLinkState::Unlinked,
            addr: None,
            started_ms: 0,
            last_sent_ms: 0,
            last_heard_ms: 0,
            rx_stream: None,
            tx: None,
            tx_counter: 0,
        }
    }

    pub fn state(&self) -> DStarLinkState {
        self.state
    }

    /// The link (`reflector_module` letter) or unlink (space) request.
    // [@ANCHOR: ham_digital_modes:DStarLink_link_packet]
    fn link_packet(&self, link: bool) -> Vec<u8> {
        let mut out = call_field(&self.callsign, ' ').into_bytes();
        out.push(self.module as u8);
        out.push(if link {
            self.reflector_module as u8
        } else {
            b' '
        });
        out.push(0);
        if self.protocol == DStarProtocol::Dcs {
            out.extend_from_slice(call_field(&self.reflector, ' ').as_bytes());
            if link {
                out.resize(519, 0);
            }
        }
        out
    }

    /// Starts linking to the reflector at `addr`: returns the link request to send.
    // [@ANCHOR: ham_digital_modes:DStarLink_start]
    pub fn start(&mut self, now_ms: u64, addr: SocketAddr) -> DStarLinkAction {
        self.addr = Some(addr);
        self.state = DStarLinkState::Linking;
        self.started_ms = now_ms;
        self.last_sent_ms = now_ms;
        self.last_heard_ms = now_ms;
        self.rx_stream = None;
        self.tx = None;
        DStarLinkAction::Send(self.link_packet(true))
    }

    /// Ends the link: returns the unlink to send (nothing when already unlinked).
    // [@ANCHOR: ham_digital_modes:DStarLink_stop]
    pub fn stop(&mut self) -> DStarLinkAction {
        if self.state == DStarLinkState::Unlinked {
            return DStarLinkAction::Nothing;
        }
        self.state = DStarLinkState::Unlinked;
        self.tx = None;
        DStarLinkAction::Send(self.link_packet(false))
    }

    /// Time passing: repeats the link request, sends DExtra keepalives and notices a silent reflector.
    // [@ANCHOR: ham_digital_modes:DStarLink_tick]
    pub fn tick(&mut self, now_ms: u64) -> DStarLinkAction {
        match self.state {
            DStarLinkState::Unlinked => DStarLinkAction::Nothing,
            DStarLinkState::Linking => {
                if now_ms.saturating_sub(self.started_ms) >= DSTAR_CONNECT_TIMEOUT_MS {
                    self.state = DStarLinkState::Unlinked;
                    DStarLinkAction::Lost
                } else if now_ms.saturating_sub(self.last_sent_ms) >= DSTAR_CONNECT_RETRY_MS {
                    self.last_sent_ms = now_ms;
                    DStarLinkAction::Send(self.link_packet(true))
                } else {
                    DStarLinkAction::Nothing
                }
            }
            DStarLinkState::Linked => {
                if now_ms.saturating_sub(self.last_heard_ms) >= DSTAR_LINK_TIMEOUT_MS {
                    self.state = DStarLinkState::Unlinked;
                    self.tx = None;
                    DStarLinkAction::Lost
                } else if self.protocol == DStarProtocol::DExtra
                    && now_ms.saturating_sub(self.last_sent_ms) >= DSTAR_POLL_INTERVAL_MS
                {
                    self.last_sent_ms = now_ms;
                    let mut out = call_field(&self.callsign, ' ').into_bytes();
                    out.push(0);
                    DStarLinkAction::Send(out)
                } else {
                    DStarLinkAction::Nothing
                }
            }
        }
    }

    /// Starts a transmission. The repeater fields of `header` are replaced by ours (`rpt1`) and the reflector's
    /// (`rpt2`). Nothing happens unless linked with the transmit gate held. DExtra returns the header packet to send;
    /// DCS has none, the header goes out in every voice frame.
    // [@ANCHOR: ham_digital_modes:DStarLink_send_header]
    pub fn send_header(
        &mut self,
        stream_id: u16,
        mut header: DStarHeader,
        tx_gate_held: bool,
    ) -> Result<DStarLinkAction, DStarHeaderError> {
        if !tx_gate_held || self.state != DStarLinkState::Linked {
            return Ok(DStarLinkAction::Nothing);
        }
        header.rpt1 = call_field(&self.callsign, self.module);
        header.rpt2 = call_field(&self.reflector, self.reflector_module);
        let bytes = header.pack_with_fcs()?;
        self.tx = Some((stream_id, header));
        if self.protocol == DStarProtocol::Dcs {
            return Ok(DStarLinkAction::Nothing);
        }
        let mut out = dsvt(0x10, stream_id);
        out.push(0x80);
        out.extend_from_slice(&bytes);
        Ok(DStarLinkAction::Send(out))
    }

    /// One voice frame of the transmission `send_header` started. Nothing is produced unless linked, with the gate
    /// held, and the stream id matches.
    // [@ANCHOR: ham_digital_modes:DStarLink_send_voice]
    pub fn send_voice(&mut self, voice: &DStarVoice, tx_gate_held: bool) -> DStarLinkAction {
        if !tx_gate_held || self.state != DStarLinkState::Linked {
            return DStarLinkAction::Nothing;
        }
        let Some((stream_id, header)) = &self.tx else {
            return DStarLinkAction::Nothing;
        };
        if *stream_id != voice.stream_id {
            return DStarLinkAction::Nothing;
        }
        let seq = (voice.seq % 21) | if voice.end { END_BIT } else { 0 };
        let out = match self.protocol {
            DStarProtocol::DExtra => {
                let mut out = dsvt(0x20, voice.stream_id);
                out.push(seq);
                out.extend_from_slice(&voice.ambe);
                out.extend_from_slice(&voice.slow_data);
                out
            }
            DStarProtocol::Dcs => {
                let Ok(body) = header.pack() else {
                    return DStarLinkAction::Nothing;
                };
                let mut out = b"0001".to_vec();
                out.extend_from_slice(&body);
                out.extend_from_slice(&voice.stream_id.to_le_bytes());
                out.push(seq);
                out.extend_from_slice(&voice.ambe);
                out.extend_from_slice(if voice.end {
                    &[0x55, 0x55, 0x55]
                } else {
                    &voice.slow_data
                });
                out.extend_from_slice(&self.tx_counter.to_le_bytes()[..3]);
                out.extend_from_slice(&[0x01, 0x00, 0x21]);
                out.resize(100, 0);
                self.tx_counter = self.tx_counter.wrapping_add(1);
                out
            }
        };
        if voice.end {
            self.tx = None;
        }
        DStarLinkAction::Send(out)
    }

    /// A datagram from `from`. Anything from another address, anything unrecognised and anything while unlinked is
    /// ignored.
    // [@ANCHOR: ham_digital_modes:DStarLink_on_datagram]
    pub fn on_datagram(&mut self, now_ms: u64, from: SocketAddr, buf: &[u8]) -> DStarLinkAction {
        if self.state == DStarLinkState::Unlinked || self.addr != Some(from) {
            return DStarLinkAction::Nothing;
        }
        let linked = self.state == DStarLinkState::Linked;
        let dcs = self.protocol == DStarProtocol::Dcs;
        let action = match buf.len() {
            14 if buf[8] == self.module as u8 && &buf[10..13] == b"ACK" && !linked => {
                self.state = DStarLinkState::Linked;
                self.last_sent_ms = now_ms;
                DStarLinkAction::Linked
            }
            14 if buf[8] == self.module as u8 && &buf[10..13] == b"NAK" && !linked => {
                self.state = DStarLinkState::Unlinked;
                return DStarLinkAction::Refused;
            }
            11 if !dcs && linked && buf[8] == self.module as u8 && buf[9] == b' ' => {
                self.state = DStarLinkState::Unlinked;
                return DStarLinkAction::Lost;
            }
            19 if dcs && linked && buf[8] == self.module as u8 && buf[9] == b' ' => {
                self.state = DStarLinkState::Unlinked;
                return DStarLinkAction::Lost;
            }
            9 if !dcs && linked && buf[8] == 0 => DStarLinkAction::Nothing,
            17 | 22 if dcs && linked => {
                let mut out = call_field(&self.callsign, self.module).into_bytes();
                out.push(0);
                out.extend_from_slice(
                    call_field(&self.reflector, self.reflector_module).as_bytes(),
                );
                DStarLinkAction::Send(out)
            }
            56 if !dcs && linked && buf.starts_with(b"DSVT\x10") => {
                // Some senders put FF FF where the checksum goes.
                let header = &buf[15..56];
                if !dstar_checksum_verify(header) && header[39..] != [0xFF, 0xFF] {
                    return DStarLinkAction::Nothing;
                }
                let Ok(body) = header[..39].try_into() else {
                    return DStarLinkAction::Nothing;
                };
                DStarLinkAction::Header {
                    stream_id: u16::from_le_bytes([buf[12], buf[13]]),
                    header: DStarHeader::unpack(body),
                }
            }
            27 if !dcs && linked && buf.starts_with(b"DSVT\x20") => {
                DStarLinkAction::Voice(read_voice([buf[12], buf[13]], &buf[14..27]))
            }
            100 if dcs && linked && buf.starts_with(b"0001") => {
                let voice = read_voice([buf[43], buf[44]], &buf[45..58]);
                let Ok(body) = buf[4..43].try_into() else {
                    return DStarLinkAction::Nothing;
                };
                let new_stream = self.rx_stream != Some(voice.stream_id);
                self.rx_stream = (!voice.end).then_some(voice.stream_id);
                if new_stream {
                    DStarLinkAction::HeaderAndVoice {
                        header: DStarHeader::unpack(body),
                        voice,
                    }
                } else {
                    DStarLinkAction::Voice(voice)
                }
            }
            _ => return DStarLinkAction::Nothing,
        };
        self.last_heard_ms = now_ms;
        action
    }
}

/// The 14 bytes before the header or voice part of a DExtra packet; `kind` is 0x10 (header) or 0x20 (voice).
// [@ANCHOR: ham_digital_modes:dstar_dsvt_prefix]
fn dsvt(kind: u8, stream_id: u16) -> Vec<u8> {
    let mut out = b"DSVT".to_vec();
    out.extend_from_slice(&[kind, 0, 0, 0, 0x20, 0x00, 0x02, 0x01]);
    out.extend_from_slice(&stream_id.to_le_bytes());
    out
}

/// A voice frame from the stream id and the 13 bytes sequence, AMBE, slow data.
// [@ANCHOR: ham_digital_modes:dstar_read_voice]
fn read_voice(id: [u8; 2], b: &[u8]) -> DStarVoice {
    let mut ambe = [0u8; 9];
    ambe.copy_from_slice(&b[1..10]);
    DStarVoice {
        stream_id: u16::from_le_bytes(id),
        seq: b[0] & 0x1F,
        end: b[0] & END_BIT != 0,
        ambe,
        slow_data: [b[10], b[11], b[12]],
    }
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: ham_digital_modes:DStarProtocol]
    // Tests [@ANCHOR: ham_digital_modes:DStarVoice]
    // Tests [@ANCHOR: ham_digital_modes:DStarLinkState]
    // Tests [@ANCHOR: ham_digital_modes:DStarLinkAction]
    // Tests [@ANCHOR: ham_digital_modes:DStarLink]
    // Tests [@ANCHOR: ham_digital_modes:dstar_call_field]
    use super::*;
    use std::net::UdpSocket;
    use std::time::Duration;

    fn addr() -> SocketAddr {
        "192.0.2.1:30001".parse().unwrap()
    }

    fn header() -> DStarHeader {
        DStarHeader {
            flags: [0; 3],
            rpt2: String::new(),
            rpt1: String::new(),
            ur_call: "CQCQCQ".into(),
            my_call: "K6BP".into(),
            my_call_suffix: "PORT".into(),
        }
    }

    fn voice(seq: u8, end: bool) -> DStarVoice {
        DStarVoice {
            stream_id: 0x1234,
            seq,
            end,
            ambe: [seq + 1; 9],
            slow_data: [0x16, 0x29, 0xF5],
        }
    }

    fn sent(action: DStarLinkAction) -> Vec<u8> {
        match action {
            DStarLinkAction::Send(b) => b,
            other => panic!("expected Send, got {other:?}"),
        }
    }

    fn ack(word: &[u8]) -> Vec<u8> {
        [b"K6BP    BC".as_slice(), word, &[0]].concat()
    }

    fn linked(protocol: DStarProtocol) -> DStarLink {
        let mut link = DStarLink::new(protocol, "K6BP", 'B', "REF001", 'C');
        link.start(0, addr());
        assert_eq!(
            link.on_datagram(1, addr(), &ack(b"ACK")),
            DStarLinkAction::Linked
        );
        link
    }

    // Tests [@ANCHOR: ham_digital_modes:DStarLink_link_packet]
    // Tests [@ANCHOR: ham_digital_modes:DStarLink_start]
    // Tests [@ANCHOR: ham_digital_modes:DStarLink_stop]
    #[test]
    fn link_and_unlink_requests() {
        let mut x = DStarLink::new(DStarProtocol::DExtra, "K6BP", 'B', "XRF001", 'C');
        assert_eq!(x.stop(), DStarLinkAction::Nothing);
        assert_eq!(sent(x.start(0, addr())), b"K6BP    BC\0");
        assert_eq!(sent(x.stop()), b"K6BP    B \0");

        let mut d = DStarLink::new(DStarProtocol::Dcs, "K6BP", 'B', "DCS001", 'C');
        let link = sent(d.start(0, addr()));
        assert_eq!(link.len(), 519);
        assert_eq!(&link[..19], b"K6BP    BC\0DCS001  ");
        assert_eq!(sent(d.stop()), b"K6BP    B \0DCS001  ");
    }

    // Tests [@ANCHOR: ham_digital_modes:DStarLink_tick]
    #[test]
    fn retry_give_up_keepalive_and_silence() {
        let mut link = DStarLink::new(DStarProtocol::DExtra, "K6BP", 'B', "XRF001", 'C');
        link.start(0, addr());
        assert_eq!(link.tick(1_999), DStarLinkAction::Nothing);
        assert_eq!(sent(link.tick(2_000)).len(), 11);
        assert_eq!(link.tick(30_000), DStarLinkAction::Lost);
        assert_eq!(link.state(), DStarLinkState::Unlinked);

        let mut link = linked(DStarProtocol::DExtra);
        assert_eq!(sent(link.tick(10_001)), b"K6BP    \0");
        assert_eq!(
            link.on_datagram(20_000, addr(), b"XRF001  \0"),
            DStarLinkAction::Nothing
        );
        assert_ne!(link.tick(79_999), DStarLinkAction::Lost);
        assert_eq!(link.tick(80_000), DStarLinkAction::Lost);
    }

    // Tests [@ANCHOR: ham_digital_modes:DStarLink_on_datagram]
    #[test]
    fn refusal_strangers_junk_and_remote_unlink() {
        let mut link = DStarLink::new(DStarProtocol::DExtra, "K6BP", 'B', "XRF001", 'C');
        link.start(0, addr());
        let stranger: SocketAddr = "192.0.2.2:30001".parse().unwrap();
        assert_eq!(
            link.on_datagram(1, stranger, &ack(b"ACK")),
            DStarLinkAction::Nothing
        );
        assert_eq!(
            link.on_datagram(1, addr(), &ack(b"NAK")),
            DStarLinkAction::Refused
        );
        for protocol in [DStarProtocol::DExtra, DStarProtocol::Dcs] {
            let mut link = linked(protocol);
            for len in 0..600 {
                if ![17, 22, 100].contains(&len) {
                    link.on_datagram(2, addr(), &vec![0xA5; len]);
                }
            }
            assert_eq!(link.state(), DStarLinkState::Linked);
        }
        let mut link = linked(DStarProtocol::DExtra);
        assert_eq!(
            link.on_datagram(2, addr(), b"XRF001  B \0"),
            DStarLinkAction::Lost
        );
    }

    // Tests [@ANCHOR: ham_digital_modes:DStarLink_send_header]
    // Tests [@ANCHOR: ham_digital_modes:DStarLink_send_voice]
    #[test]
    fn nothing_is_sent_without_the_gate_the_link_or_a_header() {
        let mut link = DStarLink::new(DStarProtocol::DExtra, "K6BP", 'B', "XRF001", 'C');
        assert_eq!(
            link.send_header(1, header(), true),
            Ok(DStarLinkAction::Nothing)
        );
        let mut link = linked(DStarProtocol::DExtra);
        assert_eq!(
            link.send_header(0x1234, header(), false),
            Ok(DStarLinkAction::Nothing)
        );
        assert_eq!(
            link.send_voice(&voice(0, false), true),
            DStarLinkAction::Nothing
        );
        link.send_header(0x1234, header(), true).unwrap();
        assert_eq!(
            link.send_voice(&voice(0, false), false),
            DStarLinkAction::Nothing
        );
        sent(link.send_voice(&voice(1, true), true));
        assert_eq!(
            link.send_voice(&voice(2, false), true),
            DStarLinkAction::Nothing
        );
    }

    /// A fake reflector on loopback: accepts the link, then returns every header and voice packet to the sender.
    fn fake_reflector(protocol: DStarProtocol) -> (SocketAddr, std::thread::JoinHandle<()>) {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let at = sock.local_addr().unwrap();
        let thread = std::thread::spawn(move || {
            let mut buf = [0u8; 600];
            loop {
                let (n, from) = sock.recv_from(&mut buf).unwrap();
                let p = &buf[..n];
                match n {
                    11 | 19 if p[9] == b' ' => return,
                    11 | 519 => {
                        sock.send_to(&[&p[..10], b"ACK\0".as_slice()].concat(), from)
                            .unwrap();
                        if protocol == DStarProtocol::Dcs {
                            sock.send_to(&[b' '; 22], from).unwrap();
                        }
                    }
                    17 => assert_eq!(p, b"K6BP   B\0REF001 C"),
                    _ => {
                        sock.send_to(p, from).unwrap();
                    }
                }
            }
        });
        (at, thread)
    }

    // Tests [@ANCHOR: ham_digital_modes:dstar_dsvt_prefix]
    // Tests [@ANCHOR: ham_digital_modes:dstar_read_voice]
    #[test]
    fn a_transmission_goes_round_a_loopback_reflector() {
        for protocol in [DStarProtocol::DExtra, DStarProtocol::Dcs] {
            let (at, thread) = fake_reflector(protocol);
            let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut link = DStarLink::new(protocol, "K6BP", 'B', "REF001", 'C');
            let mut buf = [0u8; 600];
            let out = sent(link.start(0, at));
            sock.send_to(&out, at).unwrap();
            let mut recv = |link: &mut DStarLink| {
                let (n, from) = sock.recv_from(&mut buf).unwrap();
                link.on_datagram(1, from, &buf[..n])
            };
            assert_eq!(recv(&mut link), DStarLinkAction::Linked);
            if protocol == DStarProtocol::Dcs {
                let reply = sent(recv(&mut link));
                sock.send_to(&reply, at).unwrap();
            }
            let mut expect = header();
            expect.rpt1 = "K6BP   B".into();
            expect.rpt2 = "REF001 C".into();
            if let DStarLinkAction::Send(b) = link.send_header(0x1234, header(), true).unwrap() {
                assert_eq!(b.len(), 56);
                sock.send_to(&b, at).unwrap();
                assert_eq!(
                    recv(&mut link),
                    DStarLinkAction::Header {
                        stream_id: 0x1234,
                        header: expect.clone()
                    }
                );
            }
            for (seq, end) in [(0, false), (1, true)] {
                let out = sent(link.send_voice(&voice(seq, end), true));
                sock.send_to(&out, at).unwrap();
                let mut want = voice(seq, end);
                if end && protocol == DStarProtocol::Dcs {
                    want.slow_data = [0x55; 3];
                }
                let got = recv(&mut link);
                if seq == 0 && protocol == DStarProtocol::Dcs {
                    assert_eq!(
                        got,
                        DStarLinkAction::HeaderAndVoice {
                            header: expect.clone(),
                            voice: want
                        }
                    );
                } else {
                    assert_eq!(got, DStarLinkAction::Voice(want));
                }
            }
            sock.send_to(&sent(link.stop()), at).unwrap();
            thread.join().unwrap();
        }
    }
}
