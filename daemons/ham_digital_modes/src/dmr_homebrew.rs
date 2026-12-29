// SPDX-License-Identifier: AGPL-3.0-or-later

//! The DMR "Homebrew" master protocol (the MMDVM/hotspot UDP protocol that Brandmeister, TGIF and DMR+ masters
//! speak): packet codec and a client link state machine with no I/O. Our own implementation, written from the
//! protocol's documented behaviour; layouts still need a second check against a real master in a test.
//!
//! | Packet | Bytes | Layout |
//! |---|---|---|
//! | login (client) | 8 | `RPTL` + repeater id (4, big endian) |
//! | ack (master) | 10 | `RPTACK` + 4 bytes (the salt after a login, the repeater id after the other steps) |
//! | auth (client) | 40 | `RPTK` + id (4) + SHA-256(salt + password) (32) |
//! | config (client) | 302 | `RPTC` + id (4) + text fields (see `DmrConfig`) |
//! | nak (master) | 10 | `MSTNAK` + id (4) |
//! | ping (client) | 11 | `RPTPING` + id (4) |
//! | pong (master) | 11 | `MSTPONG` + id (4) |
//! | close (client) | 9 | `RPTCL` + id (4) |
//! | master closing | 5 | `MSTCL` |
//! | voice/data | 55 | `DMRD` + seq (1) + source id (3) + destination id (3) + repeater id (4) + flags (1) + stream id (4) + burst (33) + BER (1) + RSSI (1); some masters send 53, without the last two |
//!
//! Flags: bit 7 slot 2, bit 6 private call, bits 5-4 frame type (0 voice, 1 voice sync, 2 data sync), bits 3-0
//! the voice sequence or data type. The DMR id is the operator's own, set per member; the password is the member's.

use std::net::SocketAddr;

pub const DMR_PING_INTERVAL_MS: u64 = 5_000;
/// Milliseconds without any packet from the master after which the link is lost.
pub const DMR_LINK_TIMEOUT_MS: u64 = 30_000;
pub const DMR_CONFIG_LEN: usize = 302;
pub const DMR_DATA_LEN: usize = 55;
pub const DMR_BURST_LEN: usize = 33;

/// SHA-256 (FIPS 180-4); the master's login challenge needs it and the crate has no hash dependency.
// [@ANCHOR: ham_digital_modes:dmr_sha256]
pub fn dmr_sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [
                t1.wrapping_add(t2),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[4 * i..4 * i + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

/// The repeater description a hotspot sends once after authenticating. All fields are text, as on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
// [@ANCHOR: ham_digital_modes:DmrConfig]
pub struct DmrConfig {
    pub callsign: String,
    pub rx_freq_hz: String,
    pub tx_freq_hz: String,
    pub power: String,
    pub color_code: String,
    pub latitude: String,
    pub longitude: String,
    pub height: String,
    pub location: String,
    pub description: String,
    pub slots: String,
    pub url: String,
    pub software_id: String,
    pub package_id: String,
}

// [@ANCHOR: ham_digital_modes:dmr_put_field]
fn put(out: &mut Vec<u8>, text: &str, width: usize) {
    let mut n = 0;
    for c in text.chars().take(width) {
        out.push(if c.is_ascii_graphic() || c == ' ' {
            c as u8
        } else {
            b'?'
        });
        n += 1;
    }
    out.resize(out.len() + (width - n), b' ');
}

/// One voice or data burst.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrData]
pub struct DmrData {
    pub seq: u8,
    /// 24-bit DMR id of the talker.
    pub source: u32,
    /// 24-bit talkgroup or private-call id.
    pub destination: u32,
    pub repeater: u32,
    pub flags: u8,
    pub stream_id: u32,
    pub burst: [u8; DMR_BURST_LEN],
}

impl DmrData {
    pub fn slot2(&self) -> bool {
        self.flags & 0x80 != 0
    }
    pub fn private_call(&self) -> bool {
        self.flags & 0x40 != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrPacket]
pub enum DmrPacket {
    Login {
        id: u32,
    },
    /// `RPTACK` plus four bytes: the salt after a login, the repeater id after the later steps.
    Ack {
        tail: [u8; 4],
    },
    Auth {
        id: u32,
        hash: [u8; 32],
    },
    Config {
        id: u32,
        config: Box<DmrConfig>,
    },
    Nak {
        id: u32,
    },
    Ping {
        id: u32,
    },
    Pong {
        id: u32,
    },
    Close {
        id: u32,
    },
    MasterClosing,
    Data(DmrData),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrParseError]
pub enum DmrParseError {
    BadLength,
    UnknownTag,
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}
fn be24(b: &[u8]) -> u32 {
    u32::from_be_bytes([0, b[0], b[1], b[2]])
}

impl DmrPacket {
    // [@ANCHOR: ham_digital_modes:DmrPacket_encode]
    pub fn encode(&self) -> Vec<u8> {
        let with_id = |tag: &[u8], id: u32| {
            let mut v = tag.to_vec();
            v.extend_from_slice(&id.to_be_bytes());
            v
        };
        match self {
            DmrPacket::Login { id } => with_id(b"RPTL", *id),
            DmrPacket::Ack { tail } => [b"RPTACK".as_slice(), tail].concat(),
            DmrPacket::Auth { id, hash } => {
                let mut v = with_id(b"RPTK", *id);
                v.extend_from_slice(hash);
                v
            }
            DmrPacket::Config { id, config: c } => {
                let mut v = with_id(b"RPTC", *id);
                put(&mut v, &c.callsign, 8);
                put(&mut v, &c.rx_freq_hz, 9);
                put(&mut v, &c.tx_freq_hz, 9);
                put(&mut v, &c.power, 2);
                put(&mut v, &c.color_code, 2);
                put(&mut v, &c.latitude, 8);
                put(&mut v, &c.longitude, 9);
                put(&mut v, &c.height, 3);
                put(&mut v, &c.location, 20);
                put(&mut v, &c.description, 19);
                put(&mut v, &c.slots, 1);
                put(&mut v, &c.url, 124);
                put(&mut v, &c.software_id, 40);
                put(&mut v, &c.package_id, 40);
                v
            }
            DmrPacket::Nak { id } => with_id(b"MSTNAK", *id),
            DmrPacket::Ping { id } => with_id(b"RPTPING", *id),
            DmrPacket::Pong { id } => with_id(b"MSTPONG", *id),
            DmrPacket::Close { id } => with_id(b"RPTCL", *id),
            DmrPacket::MasterClosing => b"MSTCL".to_vec(),
            DmrPacket::Data(d) => {
                let mut v = b"DMRD".to_vec();
                v.push(d.seq);
                v.extend_from_slice(&d.source.to_be_bytes()[1..]);
                v.extend_from_slice(&d.destination.to_be_bytes()[1..]);
                v.extend_from_slice(&d.repeater.to_be_bytes());
                v.push(d.flags);
                v.extend_from_slice(&d.stream_id.to_be_bytes());
                v.extend_from_slice(&d.burst);
                v.extend_from_slice(&[0, 0]); // BER and RSSI: not measured
                v
            }
        }
    }

    /// Reads a packet a master sends (ack, nak, pong, closing, data) or a client sends (login, auth, ping, close,
    /// data). `Config` is encode-only: the client never receives one.
    // [@ANCHOR: ham_digital_modes:DmrPacket_parse]
    pub fn parse(buf: &[u8]) -> Result<DmrPacket, DmrParseError> {
        let exact = |tag: &[u8], len: usize| -> Result<bool, DmrParseError> {
            if !buf.starts_with(tag) {
                return Ok(false);
            }
            if buf.len() == len {
                Ok(true)
            } else {
                Err(DmrParseError::BadLength)
            }
        };
        // Longer tags first: RPTPING, RPTACK and RPTCL all start with RPT.
        if exact(b"RPTPING", 11)? {
            return Ok(DmrPacket::Ping {
                id: be32(&buf[7..]),
            });
        }
        if exact(b"RPTACK", 10)? {
            return Ok(DmrPacket::Ack {
                tail: [buf[6], buf[7], buf[8], buf[9]],
            });
        }
        if exact(b"MSTPONG", 11)? {
            return Ok(DmrPacket::Pong {
                id: be32(&buf[7..]),
            });
        }
        if exact(b"MSTNAK", 10)? {
            return Ok(DmrPacket::Nak {
                id: be32(&buf[6..]),
            });
        }
        if exact(b"MSTCL", 5)? {
            return Ok(DmrPacket::MasterClosing);
        }
        if exact(b"RPTCL", 9)? {
            return Ok(DmrPacket::Close {
                id: be32(&buf[5..]),
            });
        }
        if exact(b"RPTL", 8)? {
            return Ok(DmrPacket::Login {
                id: be32(&buf[4..]),
            });
        }
        if exact(b"RPTK", 40)? {
            let mut hash = [0u8; 32];
            hash.copy_from_slice(&buf[8..]);
            return Ok(DmrPacket::Auth {
                id: be32(&buf[4..]),
                hash,
            });
        }
        if buf.starts_with(b"DMRD") && buf.len() == DMR_DATA_LEN - 2 {
            return Self::parse(&[buf, &[0, 0]].concat());
        }
        if exact(b"DMRD", DMR_DATA_LEN)? {
            let mut burst = [0u8; DMR_BURST_LEN];
            burst.copy_from_slice(&buf[20..53]);
            return Ok(DmrPacket::Data(DmrData {
                seq: buf[4],
                source: be24(&buf[5..]),
                destination: be24(&buf[8..]),
                repeater: be32(&buf[11..]),
                flags: buf[15],
                stream_id: be32(&buf[16..]),
                burst,
            }));
        }
        Err(DmrParseError::UnknownTag)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrLinkState]
pub enum DmrLinkState {
    Unlinked,
    /// Login sent, waiting for the salt.
    LoggingIn,
    /// Auth sent, waiting for the ack.
    Authenticating,
    /// Config sent, waiting for the ack.
    Configuring,
    Linked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrLinkAction]
pub enum DmrLinkAction {
    Nothing,
    Send(Vec<u8>),
    Linked,
    Received(DmrData),
    /// The master refused the login, password or config.
    Refused,
    /// The master closed the link or went silent.
    Lost,
}

/// One hotspot-style client link to one master. No I/O and no clock: the caller passes the time in milliseconds and
/// sends what it is told to send. Datagrams from any address but the master's are ignored.
#[derive(Debug, Clone)]
// [@ANCHOR: ham_digital_modes:DmrLink]
pub struct DmrLink {
    id: u32,
    password: String,
    config: DmrConfig,
    state: DmrLinkState,
    master: Option<SocketAddr>,
    last_sent_ms: u64,
    last_heard_ms: u64,
}

impl DmrLink {
    pub fn new(id: u32, password: &str, config: DmrConfig) -> Self {
        DmrLink {
            id,
            password: password.to_string(),
            config,
            state: DmrLinkState::Unlinked,
            master: None,
            last_sent_ms: 0,
            last_heard_ms: 0,
        }
    }

    pub fn state(&self) -> &DmrLinkState {
        &self.state
    }

    /// The address given to `start`.
    pub(crate) fn master(&self) -> Option<SocketAddr> {
        self.master
    }

    // [@ANCHOR: ham_digital_modes:DmrLink_start]
    pub fn start(&mut self, now_ms: u64, master: SocketAddr) -> DmrLinkAction {
        self.master = Some(master);
        self.state = DmrLinkState::LoggingIn;
        self.last_sent_ms = now_ms;
        self.last_heard_ms = now_ms;
        DmrLinkAction::Send(DmrPacket::Login { id: self.id }.encode())
    }

    // [@ANCHOR: ham_digital_modes:DmrLink_stop]
    pub fn stop(&mut self) -> DmrLinkAction {
        let was = std::mem::replace(&mut self.state, DmrLinkState::Unlinked);
        if was == DmrLinkState::Unlinked {
            DmrLinkAction::Nothing
        } else {
            DmrLinkAction::Send(DmrPacket::Close { id: self.id }.encode())
        }
    }

    /// Pings every `DMR_PING_INTERVAL_MS` once linked; gives up after `DMR_LINK_TIMEOUT_MS` of silence.
    // [@ANCHOR: ham_digital_modes:DmrLink_tick]
    pub fn tick(&mut self, now_ms: u64) -> DmrLinkAction {
        if self.state == DmrLinkState::Unlinked {
            return DmrLinkAction::Nothing;
        }
        if now_ms.saturating_sub(self.last_heard_ms) >= DMR_LINK_TIMEOUT_MS {
            self.state = DmrLinkState::Unlinked;
            return DmrLinkAction::Lost;
        }
        if self.state == DmrLinkState::Linked
            && now_ms.saturating_sub(self.last_sent_ms) >= DMR_PING_INTERVAL_MS
        {
            self.last_sent_ms = now_ms;
            return DmrLinkAction::Send(DmrPacket::Ping { id: self.id }.encode());
        }
        DmrLinkAction::Nothing
    }

    /// Voice or data to the master. Nothing is produced unless linked and `tx_gate_held` is true: the same
    /// transmit gate the relay's other links honour.
    // [@ANCHOR: ham_digital_modes:DmrLink_send_data]
    pub fn send_data(
        &mut self,
        now_ms: u64,
        mut data: DmrData,
        tx_gate_held: bool,
    ) -> DmrLinkAction {
        if self.state != DmrLinkState::Linked || !tx_gate_held {
            return DmrLinkAction::Nothing;
        }
        data.repeater = self.id;
        self.last_sent_ms = now_ms;
        DmrLinkAction::Send(DmrPacket::Data(data).encode())
    }

    // [@ANCHOR: ham_digital_modes:DmrLink_on_datagram]
    pub fn on_datagram(&mut self, now_ms: u64, from: SocketAddr, buf: &[u8]) -> DmrLinkAction {
        if self.state == DmrLinkState::Unlinked || self.master != Some(from) {
            return DmrLinkAction::Nothing;
        }
        let Ok(packet) = DmrPacket::parse(buf) else {
            return DmrLinkAction::Nothing;
        };
        self.last_heard_ms = now_ms;
        match (&self.state, packet) {
            (DmrLinkState::LoggingIn, DmrPacket::Ack { tail }) => {
                let mut input = tail.to_vec();
                input.extend_from_slice(self.password.as_bytes());
                self.state = DmrLinkState::Authenticating;
                DmrLinkAction::Send(
                    DmrPacket::Auth {
                        id: self.id,
                        hash: dmr_sha256(&input),
                    }
                    .encode(),
                )
            }
            (DmrLinkState::Authenticating, DmrPacket::Ack { .. }) => {
                self.state = DmrLinkState::Configuring;
                DmrLinkAction::Send(
                    DmrPacket::Config {
                        id: self.id,
                        config: Box::new(self.config.clone()),
                    }
                    .encode(),
                )
            }
            (DmrLinkState::Configuring, DmrPacket::Ack { .. }) => {
                self.state = DmrLinkState::Linked;
                DmrLinkAction::Linked
            }
            (_, DmrPacket::Nak { .. }) => {
                self.state = DmrLinkState::Unlinked;
                DmrLinkAction::Refused
            }
            (_, DmrPacket::MasterClosing) => {
                self.state = DmrLinkState::Unlinked;
                DmrLinkAction::Lost
            }
            (DmrLinkState::Linked, DmrPacket::Data(d)) => DmrLinkAction::Received(d),
            _ => DmrLinkAction::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: ham_digital_modes:dmr_sha256]
    // Tests [@ANCHOR: ham_digital_modes:DmrConfig]
    // Tests [@ANCHOR: ham_digital_modes:DmrData]
    // Tests [@ANCHOR: ham_digital_modes:DmrPacket]
    // Tests [@ANCHOR: ham_digital_modes:DmrParseError]
    // Tests [@ANCHOR: ham_digital_modes:DmrLinkState]
    // Tests [@ANCHOR: ham_digital_modes:DmrLinkAction]
    // Tests [@ANCHOR: ham_digital_modes:DmrLink]
    use super::*;

    fn master() -> SocketAddr {
        "192.0.2.9:62031".parse().unwrap()
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn data() -> DmrData {
        let mut burst = [0u8; DMR_BURST_LEN];
        for (i, b) in burst.iter_mut().enumerate() {
            *b = i as u8 * 3;
        }
        DmrData {
            seq: 7,
            source: 3_100_001,
            destination: 91,
            repeater: 310_000_001,
            flags: 0x80 | 0x10 | 0x01,
            stream_id: 0xdead_beef,
            burst,
        }
    }

    fn cfg() -> DmrConfig {
        DmrConfig {
            callsign: "K6BP".into(),
            rx_freq_hz: "435000000".into(),
            tx_freq_hz: "435000000".into(),
            power: "01".into(),
            color_code: "01".into(),
            slots: "3".into(),
            software_id: "hams.com".into(),
            ..Default::default()
        }
    }

    /// A simulated master: answers the client's steps and checks the password hash.
    fn sim_master(link: &mut DmrLink, password: &str, salt: [u8; 4], now: u64) -> DmrLinkAction {
        let DmrLinkAction::Send(login) = link.start(now, master()) else {
            panic!()
        };
        assert_eq!(&login[..4], b"RPTL");
        let ack = |tail: [u8; 4]| DmrPacket::Ack { tail }.encode();
        let DmrLinkAction::Send(auth) = link.on_datagram(now, master(), &ack(salt)) else {
            panic!()
        };
        let Ok(DmrPacket::Auth { hash, .. }) = DmrPacket::parse(&auth) else {
            panic!()
        };
        let mut input = salt.to_vec();
        input.extend_from_slice(password.as_bytes());
        assert_eq!(hash, dmr_sha256(&input));
        let DmrLinkAction::Send(conf) = link.on_datagram(now, master(), &ack([0, 0, 0, 1])) else {
            panic!()
        };
        assert_eq!(conf.len(), DMR_CONFIG_LEN);
        assert_eq!(&conf[..4], b"RPTC");
        link.on_datagram(now, master(), &ack([0, 0, 0, 1]))
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            hex(&dmr_sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&dmr_sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // 56 bytes: the padding spills into a second block.
        assert_eq!(
            hex(&dmr_sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrPacket_encode]
    // Tests [@ANCHOR: ham_digital_modes:DmrPacket_parse]
    #[test]
    fn packets_round_trip_and_have_the_documented_sizes() {
        let all = [
            (DmrPacket::Login { id: 310_000_001 }, 8),
            (DmrPacket::Ack { tail: [1, 2, 3, 4] }, 10),
            (
                DmrPacket::Auth {
                    id: 5,
                    hash: [9; 32],
                },
                40,
            ),
            (DmrPacket::Nak { id: 5 }, 10),
            (DmrPacket::Ping { id: 5 }, 11),
            (DmrPacket::Pong { id: 5 }, 11),
            (DmrPacket::Close { id: 5 }, 9),
            (DmrPacket::MasterClosing, 5),
            (DmrPacket::Data(data()), DMR_DATA_LEN),
        ];
        for (p, len) in all {
            let bytes = p.encode();
            assert_eq!(bytes.len(), len, "{p:?}");
            assert_eq!(DmrPacket::parse(&bytes), Ok(p.clone()), "{p:?}");
        }
        assert_eq!(
            DmrPacket::Config {
                id: 1,
                config: Box::new(cfg())
            }
            .encode()
            .len(),
            DMR_CONFIG_LEN
        );
        let d = data();
        assert!(d.slot2() && !d.private_call());
        let bytes = DmrPacket::Data(d).encode();
        assert_eq!(&bytes[5..8], &[0x2f, 0x4d, 0x61]); // 3100001 as 24 bits
        assert_eq!(bytes[15], 0x91);
    }

    #[test]
    fn parse_rejects_wrong_length_unknown_tag_and_never_panics() {
        assert_eq!(DmrPacket::parse(b"RPTL"), Err(DmrParseError::BadLength));
        assert_eq!(DmrPacket::parse(b"DMRD1234"), Err(DmrParseError::BadLength));
        // Without the BER and RSSI bytes it is still a packet.
        let short = &DmrPacket::Data(data()).encode()[..DMR_DATA_LEN - 2];
        assert_eq!(DmrPacket::parse(short), Ok(DmrPacket::Data(data())));
        assert_eq!(
            DmrPacket::parse(b"XXXXXXXX"),
            Err(DmrParseError::UnknownTag)
        );
        assert_eq!(DmrPacket::parse(b""), Err(DmrParseError::UnknownTag));
        for n in 0..80 {
            let _ = DmrPacket::parse(&vec![b'R'; n]);
            let _ = DmrPacket::parse(&[&b"DMRD"[..], &vec![0u8; n]].concat());
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrLink_start]
    // Tests [@ANCHOR: ham_digital_modes:DmrLink_on_datagram]
    #[test]
    fn login_challenge_config_then_linked() {
        let mut link = DmrLink::new(310_000_001, "passw0rd", cfg());
        assert_eq!(
            sim_master(&mut link, "passw0rd", [0xde, 0xad, 0xbe, 0xef], 0),
            DmrLinkAction::Linked
        );
        assert_eq!(link.state(), &DmrLinkState::Linked);
    }

    #[test]
    fn a_nak_refuses_and_unlinks() {
        let mut link = DmrLink::new(1, "pw", cfg());
        link.start(0, master());
        let nak = DmrPacket::Nak { id: 1 }.encode();
        assert_eq!(link.on_datagram(1, master(), &nak), DmrLinkAction::Refused);
        assert_eq!(link.state(), &DmrLinkState::Unlinked);
    }

    #[test]
    fn datagrams_from_other_addresses_and_voice_before_linked_are_ignored() {
        let mut link = DmrLink::new(1, "pw", cfg());
        let other: SocketAddr = "192.0.2.10:62031".parse().unwrap();
        let ack = DmrPacket::Ack { tail: [1, 1, 1, 1] }.encode();
        assert_eq!(link.on_datagram(0, master(), &ack), DmrLinkAction::Nothing); // not started
        link.start(0, master());
        assert_eq!(link.on_datagram(1, other, &ack), DmrLinkAction::Nothing);
        assert_eq!(link.state(), &DmrLinkState::LoggingIn);
        let voice = DmrPacket::Data(data()).encode();
        assert_eq!(
            link.on_datagram(2, master(), &voice),
            DmrLinkAction::Nothing
        );
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrLink_tick]
    #[test]
    fn pings_when_linked_and_times_out_on_silence() {
        let mut link = DmrLink::new(1, "pw", cfg());
        sim_master(&mut link, "pw", [1, 2, 3, 4], 0);
        assert_eq!(link.tick(DMR_PING_INTERVAL_MS - 1), DmrLinkAction::Nothing);
        let DmrLinkAction::Send(p) = link.tick(DMR_PING_INTERVAL_MS) else {
            panic!()
        };
        assert_eq!(DmrPacket::parse(&p), Ok(DmrPacket::Ping { id: 1 }));
        let pong = DmrPacket::Pong { id: 1 }.encode();
        link.on_datagram(10_000, master(), &pong);
        assert_eq!(
            link.tick(10_000 + DMR_LINK_TIMEOUT_MS - 1),
            DmrLinkAction::Send(DmrPacket::Ping { id: 1 }.encode())
        );
        assert_eq!(link.tick(10_000 + DMR_LINK_TIMEOUT_MS), DmrLinkAction::Lost);
        assert_eq!(link.state(), &DmrLinkState::Unlinked);
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrLink_send_data]
    #[test]
    fn no_voice_goes_out_without_the_gate_or_before_linked() {
        let mut link = DmrLink::new(310_000_001, "pw", cfg());
        assert_eq!(link.send_data(0, data(), true), DmrLinkAction::Nothing); // not linked
        sim_master(&mut link, "pw", [1, 2, 3, 4], 0);
        assert_eq!(link.send_data(1, data(), false), DmrLinkAction::Nothing); // gate not held
        let DmrLinkAction::Send(bytes) = link.send_data(1, data(), true) else {
            panic!()
        };
        let Ok(DmrPacket::Data(d)) = DmrPacket::parse(&bytes) else {
            panic!()
        };
        assert_eq!(d.repeater, 310_000_001);
        assert_eq!(d.source, 3_100_001);
    }

    #[test]
    fn linked_voice_is_passed_up_and_master_closing_ends_the_link() {
        let mut link = DmrLink::new(1, "pw", cfg());
        sim_master(&mut link, "pw", [1, 2, 3, 4], 0);
        let voice = DmrPacket::Data(data()).encode();
        assert_eq!(
            link.on_datagram(5, master(), &voice),
            DmrLinkAction::Received(data())
        );
        assert_eq!(
            link.on_datagram(6, master(), &DmrPacket::MasterClosing.encode()),
            DmrLinkAction::Lost
        );
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrLink_stop]
    #[test]
    fn stop_sends_close_only_when_started() {
        let mut link = DmrLink::new(1, "pw", cfg());
        assert_eq!(link.stop(), DmrLinkAction::Nothing);
        link.start(0, master());
        let DmrLinkAction::Send(b) = link.stop() else {
            panic!()
        };
        assert_eq!(DmrPacket::parse(&b), Ok(DmrPacket::Close { id: 1 }));
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_put_field]
    #[test]
    fn put_pads_truncates_and_masks_a_text_field() {
        let mut out = Vec::new();
        put(&mut out, "A B\n", 6);
        put(&mut out, "LONGTEXT", 4);
        assert_eq!(out, b"A B?  LONG");
    }
}
