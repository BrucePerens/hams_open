// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Yaesu System Fusion (YSF) reflector UDP protocol: packet codec and a link state machine with no I/O.
//!
//! A YSF reflector is a UDP server. A client links by sending a poll, keeps the link alive by polling every few
//! seconds, and sends and receives 155-byte voice/data packets. The layouts here are the ones the open YSF
//! reflector family (YSFReflector / YSFGateway) puts on the wire: this is our own implementation (nothing is
//! copied), and the packet sizes and field offsets were recalled from that family's documented behaviour, so
//! they still need a second check against a vendored real reflector in a test (originals are for tests only).
//!
//! | Packet | Bytes | Layout |
//! |---|---|---|
//! | poll (client to reflector) | 14 | `YSFP` + callsign (10, space padded) |
//! | poll reply (reflector to client) | 14 | the same layout, `YSFP` + reflector name (10, space padded) |
//! | unlink | 14 | `YSFU` + callsign (10) |
//! | status request | 4 | `YSFS` |
//! | status reply | 42 | `YSFS` + id (5 digits) + name (16) + description (14) + user count (3 digits) |
//! | data | 155 | `YSFD` + gateway (10) + source (10) + destination (10) + counter (1) + payload (120) |
//!
//! The data counter is the frame number shifted left one bit; bit 0 set marks the last frame of a transmission.
//! The 120-byte payload is one C4FM frame (sync, FICH and the channel data); decoding it is a separate module.

use std::fmt;
use std::net::SocketAddr;

pub const YSF_CALL_LEN: usize = 10;
pub const YSF_POLL_LEN: usize = 14;
pub const YSF_STATUS_LEN: usize = 42;
pub const YSF_DATA_LEN: usize = 155;
pub const YSF_PAYLOAD_LEN: usize = 120;

/// Milliseconds between polls while linked.
pub const POLL_INTERVAL_MS: u64 = 5_000;
/// Milliseconds without any packet from the reflector after which the link is lost.
pub const LINK_TIMEOUT_MS: u64 = 60_000;

/// What a packet from (or to) a reflector says.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:YsfPacket]
pub enum YsfPacket {
    /// A poll. From a client the text is its callsign; the reflector's reply has the same layout with the reflector's
    /// name, so only the direction tells them apart.
    Poll {
        name: String,
    },
    Unlink {
        callsign: String,
    },
    StatusRequest,
    Status {
        id: u32,
        name: String,
        description: String,
        users: u32,
    },
    Data(YsfData),
}

/// One voice/data packet.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:YsfData]
pub struct YsfData {
    pub gateway: String,
    pub source: String,
    pub destination: String,
    /// Frame number 0..=127.
    pub frame: u8,
    /// True on the last frame of a transmission.
    pub end: bool,
    pub payload: [u8; YSF_PAYLOAD_LEN],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:YsfParseError]
pub enum YsfParseError {
    /// A length no YSF packet has, or a known tag with the wrong length.
    BadLength,
    /// The first four bytes are not a YSF tag.
    UnknownTag,
    /// A field that must be ASCII (a callsign, a name, a digit field) holds something else.
    BadField,
}

impl fmt::Display for YsfParseError {
    // [@ANCHOR: ham_digital_modes:ysf_parse_error_fmt]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            YsfParseError::BadLength => "wrong packet length",
            YsfParseError::UnknownTag => "not a YSF packet",
            YsfParseError::BadField => "bad field",
        })
    }
}

impl std::error::Error for YsfParseError {}

/// A text field of fixed width, space padded on the right; longer text is cut, characters outside printable ASCII
/// become `?`.
// [@ANCHOR: ham_digital_modes:ysf_put_text]
fn put_text(out: &mut Vec<u8>, text: &str, width: usize) {
    let mut bytes: Vec<u8> = text
        .bytes()
        .map(|b| if (0x20..0x7f).contains(&b) { b } else { b'?' })
        .take(width)
        .collect();
    bytes.resize(width, b' ');
    out.extend_from_slice(&bytes);
}

// [@ANCHOR: ham_digital_modes:ysf_get_text]
fn get_text(bytes: &[u8]) -> Result<String, YsfParseError> {
    if bytes.iter().any(|b| !(0x20..0x7f).contains(b)) {
        return Err(YsfParseError::BadField);
    }
    Ok(String::from_utf8_lossy(bytes).trim_end().to_string())
}

// [@ANCHOR: ham_digital_modes:ysf_get_number]
fn get_number(bytes: &[u8]) -> Result<u32, YsfParseError> {
    if bytes.is_empty() || bytes.iter().any(|b| !b.is_ascii_digit()) {
        return Err(YsfParseError::BadField);
    }
    Ok(bytes.iter().fold(0u32, |n, b| n * 10 + (b - b'0') as u32))
}

impl YsfPacket {
    /// The bytes of this packet as sent over UDP.
    // [@ANCHOR: ham_digital_modes:YsfPacket_encode]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(YSF_DATA_LEN);
        match self {
            YsfPacket::Poll { name } => {
                out.extend_from_slice(b"YSFP");
                put_text(&mut out, name, YSF_CALL_LEN);
            }
            YsfPacket::Unlink { callsign } => {
                out.extend_from_slice(b"YSFU");
                put_text(&mut out, callsign, YSF_CALL_LEN);
            }
            YsfPacket::StatusRequest => out.extend_from_slice(b"YSFS"),
            YsfPacket::Status {
                id,
                name,
                description,
                users,
            } => {
                out.extend_from_slice(b"YSFS");
                out.extend_from_slice(format!("{:05}", id % 100_000).as_bytes());
                put_text(&mut out, name, 16);
                put_text(&mut out, description, 14);
                out.extend_from_slice(format!("{:03}", users % 1000).as_bytes());
            }
            YsfPacket::Data(d) => {
                out.extend_from_slice(b"YSFD");
                put_text(&mut out, &d.gateway, YSF_CALL_LEN);
                put_text(&mut out, &d.source, YSF_CALL_LEN);
                put_text(&mut out, &d.destination, YSF_CALL_LEN);
                out.push(((d.frame & 0x7f) << 1) | d.end as u8);
                out.extend_from_slice(&d.payload);
            }
        }
        out
    }

    /// Reads one UDP datagram. Never panics; a datagram that is not exactly a YSF packet is an error.
    // [@ANCHOR: ham_digital_modes:YsfPacket_parse]
    pub fn parse(buf: &[u8]) -> Result<YsfPacket, YsfParseError> {
        if buf.len() < 4 {
            return Err(YsfParseError::BadLength);
        }
        match &buf[..4] {
            b"YSFP" | b"YSFU" => {
                if buf.len() != YSF_POLL_LEN {
                    return Err(YsfParseError::BadLength);
                }
                let text = get_text(&buf[4..])?;
                Ok(if &buf[..4] == b"YSFU" {
                    YsfPacket::Unlink { callsign: text }
                } else {
                    YsfPacket::Poll { name: text }
                })
            }
            b"YSFS" => match buf.len() {
                4 => Ok(YsfPacket::StatusRequest),
                YSF_STATUS_LEN => Ok(YsfPacket::Status {
                    id: get_number(&buf[4..9])?,
                    name: get_text(&buf[9..25])?,
                    description: get_text(&buf[25..39])?,
                    users: get_number(&buf[39..42])?,
                }),
                _ => Err(YsfParseError::BadLength),
            },
            b"YSFD" => {
                if buf.len() != YSF_DATA_LEN {
                    return Err(YsfParseError::BadLength);
                }
                let mut payload = [0u8; YSF_PAYLOAD_LEN];
                payload.copy_from_slice(&buf[35..]);
                Ok(YsfPacket::Data(YsfData {
                    gateway: get_text(&buf[4..14])?,
                    source: get_text(&buf[14..24])?,
                    destination: get_text(&buf[24..34])?,
                    frame: buf[34] >> 1,
                    end: buf[34] & 1 == 1,
                    payload,
                }))
            }
            _ => Err(YsfParseError::UnknownTag),
        }
    }
}

/// Where a link stands.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:YsfLinkState]
pub enum YsfLinkState {
    Unlinked,
    /// A poll is out; waiting for the reflector's reply.
    Linking,
    Linked {
        reflector: String,
    },
}

/// What the caller should do after feeding the link an event.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:YsfLinkAction]
pub enum YsfLinkAction {
    Nothing,
    /// Send these bytes to the reflector.
    Send(Vec<u8>),
    /// The reflector accepted the link.
    Linked(String),
    /// A voice/data packet from the reflector.
    Received(YsfData),
    /// The reflector went silent for `LINK_TIMEOUT_MS`.
    Lost,
}

/// One client's link to one reflector. It does no I/O and reads no clock: the caller passes the time in
/// milliseconds and sends what it is told to send. It remembers the reflector's address given to `start` and
/// ignores datagrams from any other source.
#[derive(Debug, Clone)]
// [@ANCHOR: ham_digital_modes:YsfLink]
pub struct YsfLink {
    callsign: String,
    state: YsfLinkState,
    reflector_addr: Option<SocketAddr>,
    last_sent_ms: u64,
    last_heard_ms: u64,
}

impl YsfLink {
    pub fn new(callsign: &str) -> Self {
        YsfLink {
            callsign: callsign.to_string(),
            state: YsfLinkState::Unlinked,
            reflector_addr: None,
            last_sent_ms: 0,
            last_heard_ms: 0,
        }
    }

    pub fn state(&self) -> &YsfLinkState {
        &self.state
    }

    /// Starts linking to the reflector at `reflector`: returns the poll to send.
    // [@ANCHOR: ham_digital_modes:YsfLink_start]
    pub fn start(&mut self, now_ms: u64, reflector: SocketAddr) -> YsfLinkAction {
        self.reflector_addr = Some(reflector);
        self.state = YsfLinkState::Linking;
        self.last_sent_ms = now_ms;
        self.last_heard_ms = now_ms;
        YsfLinkAction::Send(
            YsfPacket::Poll {
                name: self.callsign.clone(),
            }
            .encode(),
        )
    }

    /// Ends the link: returns the unlink to send (nothing when not linked or linking).
    // [@ANCHOR: ham_digital_modes:YsfLink_stop]
    pub fn stop(&mut self) -> YsfLinkAction {
        let was = std::mem::replace(&mut self.state, YsfLinkState::Unlinked);
        match was {
            YsfLinkState::Unlinked => YsfLinkAction::Nothing,
            _ => YsfLinkAction::Send(
                YsfPacket::Unlink {
                    callsign: self.callsign.clone(),
                }
                .encode(),
            ),
        }
    }

    /// Time passing: polls every `POLL_INTERVAL_MS` and gives up after `LINK_TIMEOUT_MS` of silence.
    // [@ANCHOR: ham_digital_modes:YsfLink_tick]
    pub fn tick(&mut self, now_ms: u64) -> YsfLinkAction {
        if self.state == YsfLinkState::Unlinked {
            return YsfLinkAction::Nothing;
        }
        if now_ms.saturating_sub(self.last_heard_ms) >= LINK_TIMEOUT_MS {
            self.state = YsfLinkState::Unlinked;
            return YsfLinkAction::Lost;
        }
        if now_ms.saturating_sub(self.last_sent_ms) >= POLL_INTERVAL_MS {
            self.last_sent_ms = now_ms;
            return YsfLinkAction::Send(
                YsfPacket::Poll {
                    name: self.callsign.clone(),
                }
                .encode(),
            );
        }
        YsfLinkAction::Nothing
    }

    /// Voice or data to the reflector. Nothing is produced unless the link is `Linked` and the caller says the
    /// transmit gate is held (the same gate the relay's other links honour); the caller's `gateway` is set to ours.
    // [@ANCHOR: ham_digital_modes:YsfLink_send_data]
    pub fn send_data(&mut self, mut data: YsfData, tx_gate_held: bool) -> YsfLinkAction {
        if !tx_gate_held || !matches!(self.state, YsfLinkState::Linked { .. }) {
            return YsfLinkAction::Nothing;
        }
        data.gateway = self.callsign.clone();
        YsfLinkAction::Send(YsfPacket::Data(data).encode())
    }

    /// A datagram from `from`. Anything from another address, anything unparseable and anything while unlinked is
    /// ignored.
    // [@ANCHOR: ham_digital_modes:YsfLink_on_datagram]
    pub fn on_datagram(&mut self, now_ms: u64, from: SocketAddr, buf: &[u8]) -> YsfLinkAction {
        if self.state == YsfLinkState::Unlinked || self.reflector_addr != Some(from) {
            return YsfLinkAction::Nothing;
        }
        let Ok(packet) = YsfPacket::parse(buf) else {
            return YsfLinkAction::Nothing;
        };
        match packet {
            YsfPacket::Poll { name } => {
                self.last_heard_ms = now_ms;
                if matches!(self.state, YsfLinkState::Linked { .. }) {
                    return YsfLinkAction::Nothing;
                }
                self.state = YsfLinkState::Linked {
                    reflector: name.clone(),
                };
                YsfLinkAction::Linked(name)
            }
            // Voice only counts once the reflector has answered our poll.
            YsfPacket::Data(data) if matches!(self.state, YsfLinkState::Linked { .. }) => {
                self.last_heard_ms = now_ms;
                YsfLinkAction::Received(data)
            }
            _ => YsfLinkAction::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    fn refl() -> std::net::SocketAddr {
        "192.0.2.1:42000".parse().unwrap()
    }

    // Tests [@ANCHOR: ham_digital_modes:YsfPacket]
    // Tests [@ANCHOR: ham_digital_modes:YsfData]
    // Tests [@ANCHOR: ham_digital_modes:YsfParseError]
    // Tests [@ANCHOR: ham_digital_modes:YsfLinkState]
    // Tests [@ANCHOR: ham_digital_modes:YsfLinkAction]
    // Tests [@ANCHOR: ham_digital_modes:YsfLink]
    use super::*;
    use std::net::UdpSocket;
    use std::time::Duration;

    fn data(frame: u8, end: bool) -> YsfData {
        let mut payload = [0u8; YSF_PAYLOAD_LEN];
        for (i, b) in payload.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(7).wrapping_add(frame);
        }
        YsfData {
            gateway: "K6BP".into(),
            source: "K6BP-7".into(),
            destination: "ALL".into(),
            frame,
            end,
            payload,
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:YsfLink_send_data]
    #[test]
    fn no_voice_goes_out_without_the_gate_or_before_linked() {
        let mut link = YsfLink::new("K6BP");
        assert_eq!(link.send_data(data(1, false), true), YsfLinkAction::Nothing); // not linked
        link.start(0, refl());
        assert_eq!(link.send_data(data(1, false), true), YsfLinkAction::Nothing); // still linking
        let reply = YsfPacket::Poll {
            name: "US-Test".into(),
        }
        .encode();
        link.on_datagram(1, refl(), &reply);
        assert_eq!(
            link.send_data(data(1, false), false),
            YsfLinkAction::Nothing
        ); // gate not held
        let mut d = data(2, true);
        d.gateway = "XXXX".into();
        let YsfLinkAction::Send(bytes) = link.send_data(d, true) else {
            panic!()
        };
        let Ok(YsfPacket::Data(sent)) = YsfPacket::parse(&bytes) else {
            panic!()
        };
        assert_eq!(sent.gateway, "K6BP");
        assert!(sent.end);
    }

    // Tests [@ANCHOR: ham_digital_modes:YsfPacket_encode]
    // Tests [@ANCHOR: ham_digital_modes:YsfPacket_parse]
    // Tests [@ANCHOR: ham_digital_modes:ysf_get_text]
    #[test]
    fn every_packet_kind_round_trips() {
        let all = [
            YsfPacket::Poll {
                name: "K6BP".into(),
            },
            YsfPacket::Poll {
                name: "US-Test".into(),
            },
            YsfPacket::Unlink {
                callsign: "K6BP".into(),
            },
            YsfPacket::StatusRequest,
            YsfPacket::Status {
                id: 12345,
                name: "US Test Reflect".into(),
                description: "Test".into(),
                users: 7,
            },
            YsfPacket::Data(data(0, false)),
            YsfPacket::Data(data(127, true)),
        ];
        for packet in all {
            assert_eq!(
                YsfPacket::parse(&packet.encode()),
                Ok(packet.clone()),
                "{packet:?}"
            );
        }
    }

    #[test]
    fn wire_layout_is_the_documented_one() {
        assert_eq!(
            YsfPacket::Poll {
                name: "K6BP".into()
            }
            .encode(),
            b"YSFPK6BP      ".to_vec()
        );
        assert_eq!(
            YsfPacket::Unlink {
                callsign: "K6BP".into()
            }
            .encode(),
            b"YSFUK6BP      ".to_vec()
        );
        assert_eq!(YsfPacket::StatusRequest.encode(), b"YSFS".to_vec());
        let status = YsfPacket::Status {
            id: 42,
            name: "Name".into(),
            description: "Desc".into(),
            users: 5,
        }
        .encode();
        assert_eq!(status.len(), YSF_STATUS_LEN);
        assert_eq!(&status[..9], b"YSFS00042");
        assert_eq!(&status[9..25], b"Name            ");
        assert_eq!(&status[25..39], b"Desc          ");
        assert_eq!(&status[39..], b"005");
        let wire = YsfPacket::Data(data(3, true)).encode();
        assert_eq!(wire.len(), YSF_DATA_LEN);
        assert_eq!(&wire[..4], b"YSFD");
        assert_eq!(&wire[4..14], b"K6BP      ");
        assert_eq!(&wire[14..24], b"K6BP-7    ");
        assert_eq!(&wire[24..34], b"ALL       ");
        assert_eq!(wire[34], (3 << 1) | 1);
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_parse_error_fmt]
    // Tests [@ANCHOR: ham_digital_modes:ysf_get_number]
    #[test]
    fn bad_datagrams_are_refused_without_panicking() {
        assert_eq!(YsfPacket::parse(b""), Err(YsfParseError::BadLength));
        assert_eq!(YsfPacket::parse(b"YSF"), Err(YsfParseError::BadLength));
        assert_eq!(YsfPacket::parse(b"YSFP"), Err(YsfParseError::BadLength));
        assert_eq!(
            YsfPacket::parse(b"YSFPK6BP     "),
            Err(YsfParseError::BadLength)
        ); // 13 bytes
        assert_eq!(
            YsfPacket::parse(b"XXXXK6BP      "),
            Err(YsfParseError::UnknownTag)
        );
        assert_eq!(
            YsfPacket::parse(b"YSFPK6\x00P      "),
            Err(YsfParseError::BadField)
        );
        assert_eq!(
            YsfPacket::parse(&[b'Y', b'S', b'F', b'D', 1, 2, 3]),
            Err(YsfParseError::BadLength)
        );
        let mut status = YsfPacket::Status {
            id: 1,
            name: "n".into(),
            description: "d".into(),
            users: 1,
        }
        .encode();
        status[5] = b'x';
        assert_eq!(YsfPacket::parse(&status), Err(YsfParseError::BadField));
        // Every length from 0 to 200 of every tag, filled with 0xff, must give an error or a packet, never a panic.
        for tag in [b"YSFP", b"YSFU", b"YSFS", b"YSFD"] {
            for len in 4..200 {
                let mut buf = vec![0xffu8; len];
                buf[..4].copy_from_slice(tag);
                let _ = YsfPacket::parse(&buf);
            }
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_put_text]
    #[test]
    fn long_and_odd_text_is_cut_and_made_printable() {
        let wire = YsfPacket::Poll {
            name: "VERYLONGCALLSIGN".into(),
        }
        .encode();
        assert_eq!(wire.len(), YSF_POLL_LEN);
        assert_eq!(&wire[4..], b"VERYLONGCA");
        let wire = YsfPacket::Poll {
            name: "K6\u{e9}P".into(),
        }
        .encode();
        assert!(YsfPacket::parse(&wire).is_ok());
    }

    // Tests [@ANCHOR: ham_digital_modes:YsfLink_start]
    // Tests [@ANCHOR: ham_digital_modes:YsfLink_on_datagram]
    #[test]
    fn link_goes_from_linking_to_linked_on_the_poll_reply() {
        let mut link = YsfLink::new("K6BP");
        assert_eq!(
            link.on_datagram(0, refl(), b"YSFPUS-Test   "),
            YsfLinkAction::Nothing
        ); // not started: ignore
        assert_eq!(
            link.start(1_000, refl()),
            YsfLinkAction::Send(b"YSFPK6BP      ".to_vec())
        );
        assert_eq!(*link.state(), YsfLinkState::Linking);
        assert_eq!(
            link.on_datagram(1_100, refl(), &YsfPacket::Data(data(0, false)).encode()),
            YsfLinkAction::Nothing
        ); // voice before the reply
        assert_eq!(
            link.on_datagram(1_200, refl(), b"YSFPUS-Test   "),
            YsfLinkAction::Linked("US-Test".into())
        );
        assert_eq!(
            *link.state(),
            YsfLinkState::Linked {
                reflector: "US-Test".into()
            }
        );
        assert_eq!(
            link.on_datagram(1_300, refl(), b"YSFPUS-Test   "),
            YsfLinkAction::Nothing
        ); // a later reply is a keepalive
        assert_eq!(
            link.on_datagram(1_400, refl(), b"garbage"),
            YsfLinkAction::Nothing
        );
        let packet = data(9, false);
        assert_eq!(
            link.on_datagram(1_500, refl(), &YsfPacket::Data(packet.clone()).encode()),
            YsfLinkAction::Received(packet)
        );
    }

    // Tests [@ANCHOR: ham_digital_modes:YsfLink_on_datagram]
    #[test]
    fn datagrams_from_another_address_are_ignored() {
        let other: std::net::SocketAddr = "192.0.2.99:42000".parse().unwrap();
        let mut link = YsfLink::new("K6BP");
        link.start(0, refl());
        assert_eq!(
            link.on_datagram(10, other, b"YSFPUS-Test   "),
            YsfLinkAction::Nothing
        );
        assert_eq!(*link.state(), YsfLinkState::Linking);
        link.on_datagram(20, refl(), b"YSFPUS-Test   ");
        let voice = YsfPacket::Data(data(1, false)).encode();
        assert_eq!(link.on_datagram(30, other, &voice), YsfLinkAction::Nothing);
        assert_eq!(link.tick(LINK_TIMEOUT_MS + 20), YsfLinkAction::Lost); // the stranger did not refresh it
    }

    // Tests [@ANCHOR: ham_digital_modes:YsfLink_tick]
    #[test]
    fn link_polls_every_interval_and_is_lost_after_silence() {
        let mut link = YsfLink::new("K6BP");
        assert_eq!(link.tick(10_000), YsfLinkAction::Nothing); // unlinked
        link.start(0, refl());
        link.on_datagram(100, refl(), b"YSFPUS-Test   ");
        assert_eq!(link.tick(4_999), YsfLinkAction::Nothing);
        assert_eq!(
            link.tick(5_000),
            YsfLinkAction::Send(b"YSFPK6BP      ".to_vec())
        );
        assert_eq!(link.tick(5_001), YsfLinkAction::Nothing);
        assert_eq!(
            link.tick(10_000),
            YsfLinkAction::Send(b"YSFPK6BP      ".to_vec())
        );
        link.on_datagram(30_000, refl(), b"YSFPUS-Test   "); // the reflector is still there
        assert_ne!(link.tick(89_999), YsfLinkAction::Lost);
        assert_eq!(link.tick(90_000), YsfLinkAction::Lost);
        assert_eq!(*link.state(), YsfLinkState::Unlinked);
        assert_eq!(link.tick(95_000), YsfLinkAction::Nothing);
        // A link that never got a reply is lost too.
        let mut link = YsfLink::new("K6BP");
        link.start(0, refl());
        assert_eq!(link.tick(LINK_TIMEOUT_MS), YsfLinkAction::Lost);
    }

    // Tests [@ANCHOR: ham_digital_modes:YsfLink_stop]
    #[test]
    fn stop_sends_an_unlink_once() {
        let mut link = YsfLink::new("K6BP");
        assert_eq!(link.stop(), YsfLinkAction::Nothing);
        link.start(0, refl());
        assert_eq!(link.stop(), YsfLinkAction::Send(b"YSFUK6BP      ".to_vec()));
        assert_eq!(*link.state(), YsfLinkState::Unlinked);
        assert_eq!(link.stop(), YsfLinkAction::Nothing);
    }

    /// The whole conversation over real UDP on loopback against a minimal reflector written in this test:
    /// poll, reply, voice relayed back, unlink.
    #[test]
    fn conversation_with_a_loopback_reflector() {
        let reflector = UdpSocket::bind("127.0.0.1:0").unwrap();
        reflector
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let reflector_addr = reflector.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            let mut seen = Vec::new();
            loop {
                let (n, from) = reflector.recv_from(&mut buf).unwrap();
                let packet = YsfPacket::parse(&buf[..n]).unwrap();
                seen.push(packet.clone());
                match packet {
                    YsfPacket::Poll { .. } => {
                        reflector
                            .send_to(
                                &YsfPacket::Poll {
                                    name: "US-Test".into(),
                                }
                                .encode(),
                                from,
                            )
                            .unwrap();
                    }
                    YsfPacket::Data(d) => {
                        reflector
                            .send_to(&YsfPacket::Data(d).encode(), from)
                            .unwrap(); // echo as if another client spoke
                    }
                    YsfPacket::Unlink { .. } => return seen,
                    _ => {}
                }
            }
        });
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut link = YsfLink::new("K6BP");
        let send = |action: YsfLinkAction| match action {
            YsfLinkAction::Send(bytes) => {
                client.send_to(&bytes, reflector_addr).unwrap();
            }
            other => panic!("expected a send, got {other:?}"),
        };
        let mut buf = [0u8; 512];
        send(link.start(0, reflector_addr));
        let n = client.recv(&mut buf).unwrap();
        assert_eq!(
            link.on_datagram(10, reflector_addr, &buf[..n]),
            YsfLinkAction::Linked("US-Test".into())
        );
        let voice = data(4, false);
        client
            .send_to(&YsfPacket::Data(voice.clone()).encode(), reflector_addr)
            .unwrap();
        let n = client.recv(&mut buf).unwrap();
        assert_eq!(
            link.on_datagram(20, reflector_addr, &buf[..n]),
            YsfLinkAction::Received(voice.clone())
        );
        send(link.stop());
        let seen = server.join().unwrap();
        assert_eq!(seen.len(), 3);
        assert_eq!(
            seen[2],
            YsfPacket::Unlink {
                callsign: "K6BP".into()
            }
        );
    }
}
