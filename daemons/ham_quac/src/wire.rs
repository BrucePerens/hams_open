//! The bytes of HAM-0029 sections 3 and 4: hello packets, the client and server hellos, data packets and their frames.

use crate::crypto::{tag8, tags_equal, VERSION};
use std::collections::BTreeSet;

/// Type byte of a client hello packet.
pub const CLIENT_HELLO: u8 = 0xC0;
/// Type byte of a server hello packet.
pub const SERVER_HELLO: u8 = 0xC1;
/// Type byte of a resumed client hello (section 16.3).
pub const RESUME_HELLO: u8 = 0xC5;
/// Type byte of a resumed server hello (section 16.3).
pub const RESUME_ANSWER: u8 = 0xC6;
/// Type byte of a data packet from the server.
pub const DATA: u8 = 0x40;
/// Type byte of a data packet to the server: it carries the connection identifier (section 3.2).
pub const DATA_TO_SERVER: u8 = 0x42;
/// Largest UDP payload (section 1).
pub const MAX_PACKET: usize = 1200;
/// Largest hello (section 1).
pub const MAX_HELLO: usize = 16384;

// [@ANCHOR: ham_quac_reader]
/// A cursor over received bytes; every read fails with `None` instead of going past the end.
pub struct Reader<'a> {
    b: &'a [u8],
    /// The position of the next read.
    pub pos: usize,
}

impl<'a> Reader<'a> {
    /// Start at the beginning of `b`.
    pub fn new(b: &'a [u8]) -> Self {
        Reader { b, pos: 0 }
    }
    // [@ANCHOR: quac_wire_reader_take]
    /// The next `n` bytes.
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.b.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }
    /// One byte.
    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }
    /// A big-endian 16-bit number.
    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|s| u16::from_be_bytes([s[0], s[1]]))
    }
    /// A big-endian 32-bit number.
    pub fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
    // [@ANCHOR: quac_wire_reader_array]
    /// A fixed number of bytes.
    pub fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.take(N)?);
        Some(a)
    }
    /// A one-byte length and that many bytes.
    pub fn short_bytes(&mut self) -> Option<&'a [u8]> {
        let n = usize::from(self.u8()?);
        self.take(n)
    }
    /// A two-byte length and that many bytes.
    pub fn long_bytes(&mut self) -> Option<&'a [u8]> {
        let n = usize::from(self.u16()?);
        self.take(n)
    }
    // [@ANCHOR: quac_wire_reader_varint]
    /// A QUIC variable-length integer (RFC 9000 section 16).
    pub fn varint(&mut self) -> Option<u64> {
        let first = self.u8()?;
        let n = 1usize << (first >> 6);
        let mut v = u64::from(first & 0x3f);
        for _ in 1..n {
            v = (v << 8) | u64::from(self.u8()?);
        }
        Some(v)
    }
    /// Whether every byte has been read.
    pub fn done(&self) -> bool {
        self.pos == self.b.len()
    }
}

// [@ANCHOR: quac_wire_put_varint]
/// Append a QUIC variable-length integer.
pub fn put_varint(out: &mut Vec<u8>, v: u64) {
    match v {
        0..=63 => out.push(v as u8),
        64..=16383 => out.extend_from_slice(&(0x4000 | v as u16).to_be_bytes()),
        16384..=1_073_741_823 => out.extend_from_slice(&(0x8000_0000 | v as u32).to_be_bytes()),
        _ => out.extend_from_slice(&(0xC000_0000_0000_0000 | v).to_be_bytes()),
    }
}

fn put_short(out: &mut Vec<u8>, b: &[u8]) {
    out.push(u8::try_from(b.len()).unwrap_or(u8::MAX));
    out.extend_from_slice(&b[..b.len().min(255)]);
}

fn put_long(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&u16::try_from(b.len()).unwrap_or(u16::MAX).to_be_bytes());
    out.extend_from_slice(&b[..b.len().min(65535)]);
}

fn callsign_ok(b: &[u8]) -> bool {
    !b.is_empty()
        && b.iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'/')
}

fn name_ok(b: &[u8]) -> bool {
    !b.is_empty()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'.' || *c == b'-')
}

// [@ANCHOR: quac_hello_packets]
/// Cut a hello of `body` into hello packets of type `ty` (section 3.1), each of at most [`MAX_PACKET`] bytes. A client hello has an empty
/// destination and the hello identifier as source; a server hello has the identifier as destination and an empty source.
pub fn hello_packets(ty: u8, dst: &[u8], src: &[u8], body: &[u8]) -> Vec<Vec<u8>> {
    let head = 1 + 4 + 1 + dst.len() + 1 + src.len() + 4;
    let room = MAX_PACKET - head;
    let total = u16::try_from(body.len()).unwrap_or(u16::MAX);
    let mut out = Vec::new();
    let mut off = 0usize;
    loop {
        let end = (off + room).min(body.len());
        let mut p = vec![ty];
        p.extend_from_slice(&VERSION.to_be_bytes());
        put_short(&mut p, dst);
        put_short(&mut p, src);
        p.extend_from_slice(&u16::try_from(off).unwrap_or(u16::MAX).to_be_bytes());
        p.extend_from_slice(&total.to_be_bytes());
        p.extend_from_slice(&body[off..end]);
        out.push(p);
        off = end;
        if off >= body.len() {
            return out;
        }
    }
}

// [@ANCHOR: ham_quac_hello_part]
/// A parsed hello packet.
pub struct HelloPart<'a> {
    /// The type byte.
    pub ty: u8,
    /// The destination identifier.
    pub dst: &'a [u8],
    /// The source identifier.
    pub src: &'a [u8],
    /// Where these bytes start in the hello.
    pub offset: usize,
    /// The length of the whole hello.
    pub total: usize,
    /// The bytes of this part.
    pub bytes: &'a [u8],
}

// [@ANCHOR: quac_wire_parse_hello_part]
/// Parse a hello packet; `None` for a wrong version, a part that does not fit its hello, or a hello above [`MAX_HELLO`].
pub fn parse_hello_part(p: &[u8]) -> Option<HelloPart<'_>> {
    let mut r = Reader::new(p);
    let ty = r.u8()?;
    if r.u32()? != VERSION {
        return None;
    }
    let dst = r.short_bytes()?;
    let src = r.short_bytes()?;
    let offset = usize::from(r.u16()?);
    let total = usize::from(r.u16()?);
    let bytes = &p[r.pos..];
    (total <= MAX_HELLO && offset + bytes.len() <= total).then_some(HelloPart {
        ty,
        dst,
        src,
        offset,
        total,
        bytes,
    })
}

// [@ANCHOR: ham_quac_reassembly]
/// The parts of one hello, which may arrive in any order.
#[derive(Default)]
pub struct Reassembly {
    buf: Vec<u8>,
    have: BTreeSet<(usize, usize)>,
}

impl Reassembly {
    // [@ANCHOR: quac_wire_reassembly_add]
    /// Add one part. Returns the whole hello once every byte has arrived.
    pub fn add(&mut self, part: &HelloPart<'_>) -> Option<Vec<u8>> {
        if self.buf.len() != part.total {
            self.buf = vec![0; part.total];
            self.have.clear();
        }
        self.buf[part.offset..part.offset + part.bytes.len()].copy_from_slice(part.bytes);
        self.have
            .insert((part.offset, part.offset + part.bytes.len()));
        let mut at = 0;
        for (s, e) in &self.have {
            if *s > at {
                return None;
            }
            at = at.max(*e);
        }
        (at == part.total).then(|| self.buf.clone())
    }
}

// [@ANCHOR: ham_quac_cert_ref]
/// A certificate in a hello: the chain itself, or only the short fingerprint of its end certificate (section 4.1 field 6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CertRef {
    /// The end certificate first, then the certificates above it that were sent.
    Full(Vec<Vec<u8>>),
    /// The first 8 bytes of the SHA-256 of the end certificate.
    Fp([u8; 8]),
}

// [@ANCHOR: quac_wire_put_cert]
fn put_cert(out: &mut Vec<u8>, c: &CertRef) {
    match c {
        CertRef::Fp(f) => out.extend_from_slice(f),
        CertRef::Full(chain) => {
            let mut it = chain.iter();
            if let Some(end) = it.next() {
                put_long(out, end);
            } else {
                put_long(out, &[]);
            }
            out.push(u8::try_from(chain.len().saturating_sub(1)).unwrap_or(u8::MAX));
            for c in it {
                put_long(out, c);
            }
        }
    }
}

// [@ANCHOR: quac_wire_get_cert]
fn get_cert(r: &mut Reader<'_>, full: bool) -> Option<CertRef> {
    if !full {
        return Some(CertRef::Fp(r.array()?));
    }
    let mut chain = vec![r.long_bytes()?.to_vec()];
    let n = r.u8()?;
    for _ in 0..n {
        chain.push(r.long_bytes()?.to_vec());
    }
    Some(CertRef::Full(chain))
}

// [@ANCHOR: quac_wire_sig_prefix]
/// The text a signature covers first: the label, a zero byte and the version (section 4.1 field 10, 4.2 field 8).
pub fn sig_prefix(label: &str) -> Vec<u8> {
    let mut v = label.as_bytes().to_vec();
    v.push(0);
    v.extend_from_slice(&VERSION.to_be_bytes());
    v
}

// [@ANCHOR: ham_quac_client_hello]
/// The client hello of section 4.1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientHello {
    /// The calling station, upper case.
    pub callsign: String,
    /// Field 6.
    pub cert: CertRef,
    /// Field 3.
    pub key_share: [u8; 33],
    /// Field 4: Unix seconds, or zero.
    pub time: u32,
    /// Field 5.
    pub server_name: String,
    /// Field 7.
    pub server_fp: Option<[u8; 8]>,
    /// Field 8.
    pub manifest_hint: Option<[u8; 4]>,
    /// Field 9.
    pub request: Vec<u8>,
    /// Field 10; zero until signed.
    pub signature: [u8; 64],
}

impl ClientHello {
    // [@ANCHOR: quac_wire_clienthello_signed_bytes]
    /// Every byte before the signature.
    pub fn signed_bytes(&self) -> Vec<u8> {
        let mut o = Vec::new();
        put_short(&mut o, self.callsign.as_bytes());
        let full = matches!(self.cert, CertRef::Full(_));
        o.push(
            u8::from(full)
                | (u8::from(self.server_fp.is_some()) << 1)
                | (u8::from(self.manifest_hint.is_some()) << 2),
        );
        o.extend_from_slice(&self.key_share);
        o.extend_from_slice(&self.time.to_be_bytes());
        put_short(&mut o, self.server_name.as_bytes());
        put_cert(&mut o, &self.cert);
        if let Some(f) = &self.server_fp {
            o.extend_from_slice(f);
        }
        if let Some(h) = &self.manifest_hint {
            o.extend_from_slice(h);
        }
        put_long(&mut o, &self.request);
        o
    }

    // [@ANCHOR: quac_wire_clienthello_signing_text]
    /// The text the signature covers.
    pub fn signing_text(&self) -> Vec<u8> {
        let mut t = sig_prefix("QUAC client");
        t.extend_from_slice(&self.signed_bytes());
        t
    }

    // [@ANCHOR: quac_client_hello_encode]
    /// The whole hello, signature included.
    pub fn encode(&self) -> Vec<u8> {
        let mut o = self.signed_bytes();
        o.extend_from_slice(&self.signature);
        o
    }

    // [@ANCHOR: quac_client_hello_decode]
    /// Parse a hello; `None` for anything malformed, including a flag bit that must be zero.
    pub fn decode(b: &[u8]) -> Option<ClientHello> {
        let mut r = Reader::new(b);
        let callsign = r.short_bytes()?;
        let flags = r.u8()?;
        if flags & !7 != 0 || !callsign_ok(callsign) {
            return None;
        }
        let key_share = r.array()?;
        let time = r.u32()?;
        let name = r.short_bytes()?;
        if !name_ok(name) {
            return None;
        }
        let cert = get_cert(&mut r, flags & 1 != 0)?;
        let server_fp = if flags & 2 != 0 {
            Some(r.array()?)
        } else {
            None
        };
        let manifest_hint = if flags & 4 != 0 {
            Some(r.array()?)
        } else {
            None
        };
        let request = r.long_bytes()?.to_vec();
        let signature = r.array()?;
        r.done().then(|| ClientHello {
            callsign: String::from_utf8_lossy(callsign).into_owned(),
            cert,
            key_share,
            time,
            server_name: String::from_utf8_lossy(name).into_owned(),
            server_fp,
            manifest_hint,
            request,
            signature,
        })
    }
}

// [@ANCHOR: ham_quac_hello_result]
/// The result byte of a server hello (section 4.2 field 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Result_ {
    /// 0: accepted.
    Accepted = 0,
    /// 1: accepted, the request was not acted on.
    NotActed = 1,
    /// 2: certificate wanted.
    CertWanted = 2,
    /// 3: refused.
    Refused = 3,
    /// 4: answered by a cache.
    Cache = 4,
}

// [@ANCHOR: ham_quac_server_hello]
/// The server hello of section 4.2. A result of `CertWanted` ends after the result and is not signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerHello {
    /// The answering station, upper case.
    pub callsign: String,
    /// Field 2.
    pub result: Result_,
    /// Field 4; absent when refused.
    pub key_share: Option<[u8; 33]>,
    /// Field 5.
    pub time: u32,
    /// Field 6.
    pub cert: CertRef,
    /// Field 7, when refused.
    pub reason: String,
    /// Field 8.
    pub signature: [u8; 64],
}

impl ServerHello {
    /// The unsigned "certificate wanted" answer.
    pub fn cert_wanted(callsign: &str) -> ServerHello {
        ServerHello {
            callsign: callsign.into(),
            result: Result_::CertWanted,
            key_share: None,
            time: 0,
            cert: CertRef::Fp([0; 8]),
            reason: String::new(),
            signature: [0; 64],
        }
    }

    // [@ANCHOR: quac_wire_serverhello_signed_bytes]
    /// Every byte before the signature.
    pub fn signed_bytes(&self) -> Vec<u8> {
        let mut o = Vec::new();
        put_short(&mut o, self.callsign.as_bytes());
        o.push(self.result as u8);
        if self.result == Result_::CertWanted {
            return o;
        }
        o.push(u8::from(matches!(self.cert, CertRef::Full(_))));
        if let Some(k) = &self.key_share {
            o.extend_from_slice(k);
        }
        o.extend_from_slice(&self.time.to_be_bytes());
        put_cert(&mut o, &self.cert);
        if self.result == Result_::Refused {
            put_short(&mut o, self.reason.as_bytes());
        }
        o
    }

    // [@ANCHOR: quac_wire_serverhello_signing_text]
    /// The text the signature covers: label, version, the SHA-256 of the whole client hello, and the bytes before the signature.
    pub fn signing_text(&self, client_hello_hash: &[u8; 32]) -> Vec<u8> {
        let mut t = sig_prefix("QUAC server");
        t.extend_from_slice(client_hello_hash);
        t.extend_from_slice(&self.signed_bytes());
        t
    }

    // [@ANCHOR: quac_server_hello_encode]
    /// The whole hello.
    pub fn encode(&self) -> Vec<u8> {
        let mut o = self.signed_bytes();
        if self.result != Result_::CertWanted {
            o.extend_from_slice(&self.signature);
        }
        o
    }

    // [@ANCHOR: quac_server_hello_decode]
    /// Parse a hello; `None` for anything malformed.
    pub fn decode(b: &[u8]) -> Option<ServerHello> {
        let mut r = Reader::new(b);
        let callsign = r.short_bytes()?;
        if !callsign_ok(callsign) {
            return None;
        }
        let callsign = String::from_utf8_lossy(callsign).into_owned();
        let result = match r.u8()? {
            0 => Result_::Accepted,
            1 => Result_::NotActed,
            2 => Result_::CertWanted,
            3 => Result_::Refused,
            4 => Result_::Cache,
            _ => return None,
        };
        if result == Result_::CertWanted {
            return r.done().then(|| ServerHello::cert_wanted(&callsign));
        }
        let flags = r.u8()?;
        if flags & !1 != 0 {
            return None;
        }
        let key_share = if result == Result_::Refused {
            None
        } else {
            Some(r.array()?)
        };
        let time = r.u32()?;
        let cert = get_cert(&mut r, flags & 1 != 0)?;
        let reason = if result == Result_::Refused {
            String::from_utf8_lossy(r.short_bytes()?).into_owned()
        } else {
            String::new()
        };
        let signature = r.array()?;
        r.done().then_some(ServerHello {
            callsign,
            result,
            key_share,
            time,
            cert,
            reason,
            signature,
        })
    }
}

// [@ANCHOR: ham_quac_frame]
/// A frame of a data packet (section 3.3). RESET_STREAM, STOP_SENDING, DATAGRAM and WANT are not built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    /// `0x01`.
    Ping,
    /// `0x02`: the ranges of packet numbers received, `(lowest, highest)`, highest range first (RFC 9000 section 19.3).
    Ack(Vec<(u32, u32)>),
    /// `0x08` to `0x0f`.
    Stream {
        /// The stream number.
        id: u64,
        /// Where in the stream the bytes start.
        offset: u64,
        /// Whether this is the end of the stream.
        fin: bool,
        /// The bytes.
        data: Vec<u8>,
    },
    /// `0x1a`: eight random bytes the other end has to send back (RFC 9000 section 19.17).
    PathChallenge([u8; 8]),
    /// `0x1b`: the bytes of a challenge, sent back (RFC 9000 section 19.18).
    PathResponse([u8; 8]),
    /// `0x20`: 0 "answer me", 1 "I have nothing more to send".
    Turn(u8),
    /// `0x22`: a resumption ticket, its identifier and its lifetime in minutes (section 16.1).
    Ticket {
        /// The 8-byte ticket identifier.
        id: [u8; 8],
        /// The lifetime in minutes.
        minutes: u16,
    },
}

// [@ANCHOR: quac_wire_put_ack]
fn put_ack(out: &mut Vec<u8>, ranges: &[(u32, u32)]) {
    let Some(((lo, hi), rest)) = ranges.split_first() else {
        return;
    };
    out.push(0x02);
    put_varint(out, u64::from(*hi));
    out.push(0); // the delay, sent as zero
    put_varint(out, rest.len() as u64);
    put_varint(out, u64::from(hi - lo));
    let mut low = *lo;
    for (l, h) in rest {
        put_varint(out, u64::from(low - h - 2));
        put_varint(out, u64::from(h - l));
        low = *l;
    }
}

// [@ANCHOR: quac_wire_get_ack]
fn get_ack(r: &mut Reader<'_>) -> Option<Frame> {
    let hi = u32::try_from(r.varint()?).ok()?;
    r.varint()?;
    let count = r.varint()?;
    let lo = hi.checked_sub(u32::try_from(r.varint()?).ok()?)?;
    let mut ranges = vec![(lo, hi)];
    let mut low = lo;
    for _ in 0..count {
        let h = low.checked_sub(u32::try_from(r.varint()?).ok()?.checked_add(2)?)?;
        low = h.checked_sub(u32::try_from(r.varint()?).ok()?)?;
        ranges.push((low, h));
    }
    Some(Frame::Ack(ranges))
}

// [@ANCHOR: quac_wire_put_frame]
fn put_frame(out: &mut Vec<u8>, f: &Frame) {
    match f {
        Frame::Ping => out.push(0x01),
        Frame::Ack(ranges) => put_ack(out, ranges),
        Frame::PathChallenge(d) => {
            out.push(0x1a);
            out.extend_from_slice(d);
        }
        Frame::PathResponse(d) => {
            out.push(0x1b);
            out.extend_from_slice(d);
        }
        Frame::Turn(t) => out.extend_from_slice(&[0x20, *t]),
        Frame::Ticket { id, minutes } => {
            out.push(0x22);
            out.extend_from_slice(id);
            out.extend_from_slice(&minutes.to_be_bytes());
        }
        Frame::Stream {
            id,
            offset,
            fin,
            data,
        } => {
            out.push(0x0e | u8::from(*fin));
            put_varint(out, *id);
            put_varint(out, *offset);
            put_varint(out, data.len() as u64);
            out.extend_from_slice(data);
        }
    }
}

// [@ANCHOR: quac_wire_get_frame]
fn get_frame(r: &mut Reader<'_>) -> Option<Frame> {
    let t = r.u8()?;
    match t {
        0x01 => Some(Frame::Ping),
        0x02 => get_ack(r),
        0x1a => Some(Frame::PathChallenge(r.array()?)),
        0x1b => Some(Frame::PathResponse(r.array()?)),
        0x20 => Some(Frame::Turn(r.u8()?)),
        0x22 => Some(Frame::Ticket {
            id: r.array()?,
            minutes: r.u16()?,
        }),
        0x08..=0x0f => {
            let id = r.varint()?;
            let offset = if t & 4 != 0 { r.varint()? } else { 0 };
            let data = if t & 2 != 0 {
                let n = usize::try_from(r.varint()?).ok()?;
                r.take(n)?.to_vec()
            } else {
                {
                    let n = r.b.len() - r.pos;
                    r.take(n)?.to_vec()
                }
            };
            Some(Frame::Stream {
                id,
                offset,
                fin: t & 1 != 0,
                data,
            })
        }
        _ => None,
    }
}

// [@ANCHOR: ham_quac_packet_drop]
/// Why a data packet was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drop_ {
    /// Wrong tag, an old or repeated number, or too short: dropped without any answer.
    Silent,
    /// A correct tag and an unknown or malformed frame: a fault of the other end, the connection is dropped.
    Fault,
}

// [@ANCHOR: ham_quac_channel]
/// The two MAC keys of one connection, its identifier and the packet numbers of both directions.
pub struct Channel {
    send_key: [u8; 32],
    recv_key: [u8; 32],
    id: [u8; 4],
    to_server: bool,
    next: u32,
    accepted: BTreeSet<u32>,
}

impl Channel {
    fn new(send_key: [u8; 32], recv_key: [u8; 32], id: [u8; 4], to_server: bool) -> Channel {
        Channel {
            send_key,
            recv_key,
            id,
            to_server,
            next: 0,
            accepted: BTreeSet::new(),
        }
    }

    /// The client's end: it sends the identifier `id` in every packet.
    pub fn client(send_key: [u8; 32], recv_key: [u8; 32], id: [u8; 4]) -> Channel {
        Channel::new(send_key, recv_key, id, true)
    }

    /// The server's end: it expects the identifier `id` in every packet.
    pub fn server(send_key: [u8; 32], recv_key: [u8; 32], id: [u8; 4]) -> Channel {
        Channel::new(send_key, recv_key, id, false)
    }

    /// The connection identifier, the same at both ends for the life of the connection.
    pub fn id(&self) -> [u8; 4] {
        self.id
    }

    /// Whether any packet from the other end has been accepted.
    pub fn has_accepted(&self) -> bool {
        !self.accepted.is_empty()
    }

    /// The number the next sealed packet will have.
    pub fn next_number(&self) -> u32 {
        self.next
    }

    // [@ANCHOR: quac_channel_ranges]
    /// The ranges of packet numbers accepted at or above `floor`, highest first; no more than 1024 below the highest.
    pub fn ranges(&self, floor: u32) -> Vec<(u32, u32)> {
        let Some(high) = self.accepted.last() else {
            return Vec::new();
        };
        let floor = floor.max(high.saturating_sub(1024));
        let mut out: Vec<(u32, u32)> = Vec::new();
        for &n in self.accepted.range(floor..).rev() {
            match out.last_mut() {
                Some((lo, _)) if *lo == n + 1 => *lo = n,
                _ => out.push((n, n)),
            }
        }
        out
    }

    // [@ANCHOR: quac_channel_sealed_len]
    /// The length of the packet [`Channel::seal`] would make of these frames.
    pub fn sealed_len(&self, frames: &[Frame]) -> usize {
        let mut p = Vec::new();
        for f in frames {
            put_frame(&mut p, f);
        }
        p.len() + 13 + if self.to_server { 4 } else { 0 }
    }

    // [@ANCHOR: quac_channel_seal]
    /// A data packet with these frames: type, identifier (to the server only), number, frames, tag (section 3.2).
    pub fn seal(&mut self, frames: &[Frame]) -> Vec<u8> {
        let mut p = if self.to_server {
            let mut p = vec![DATA_TO_SERVER];
            p.extend_from_slice(&self.id);
            p
        } else {
            vec![DATA]
        };
        p.extend_from_slice(&self.next.to_be_bytes());
        self.next = self.next.wrapping_add(1);
        for f in frames {
            put_frame(&mut p, f);
        }
        let t = tag8(&self.send_key, &[&p]);
        p.extend_from_slice(&t);
        p
    }

    // [@ANCHOR: quac_channel_open]
    /// Check and read a data packet. A wrong tag, a number already accepted, or one more than 1024 below the highest accepted is dropped
    /// silently; an unknown frame under a correct tag is a fault. The flag is true when the number is the highest yet accepted: only such
    /// a packet may move the path (section 7.6).
    pub fn open(&mut self, p: &[u8]) -> Result<(bool, Vec<Frame>), Drop_> {
        // what arrives at this end has an identifier when this end is the server
        let (ty, head) = if self.to_server {
            (DATA, 1)
        } else {
            (DATA_TO_SERVER, 5)
        };
        if p.len() < head + 12 || p[0] != ty || (head == 5 && p[1..5] != self.id) {
            return Err(Drop_::Silent);
        }
        let (body, tag) = p.split_at(p.len() - 8);
        if !tags_equal(&tag8(&self.recv_key, &[body]), tag) {
            return Err(Drop_::Silent);
        }
        let mut r = Reader::new(body);
        r.pos = head;
        let n = r.u32().ok_or(Drop_::Silent)?;
        let high = self.accepted.last().copied();
        if self.accepted.contains(&n) || high.is_some_and(|h| n.saturating_add(1024) < h) {
            return Err(Drop_::Silent);
        }
        let mut frames = Vec::new();
        while !r.done() {
            frames.push(get_frame(&mut r).ok_or(Drop_::Fault)?);
        }
        self.accepted.insert(n);
        Ok((high.is_none_or(|h| n > h), frames))
    }
}

// [@ANCHOR: ham_quac_resume_hello]
/// The resumed client hello of section 16.3: a ticket and a tag in place of certificates, key share and signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResumeHello {
    /// The calling station, upper case.
    pub callsign: String,
    /// Field 3.
    pub ticket: [u8; 8],
    /// Field 4: Unix seconds, or zero.
    pub time: u32,
    /// Field 5.
    pub manifest_hint: Option<[u8; 4]>,
    /// Field 6: an idempotent request, or empty.
    pub request: Vec<u8>,
    /// Field 7.
    pub tag: [u8; 8],
}

impl ResumeHello {
    // [@ANCHOR: quac_wire_resumehello_signed_bytes]
    /// Every byte before the tag.
    pub fn signed_bytes(&self) -> Vec<u8> {
        let mut o = Vec::new();
        put_short(&mut o, self.callsign.as_bytes());
        o.push(u8::from(self.manifest_hint.is_some()));
        o.extend_from_slice(&self.ticket);
        o.extend_from_slice(&self.time.to_be_bytes());
        if let Some(h) = &self.manifest_hint {
            o.extend_from_slice(h);
        }
        put_long(&mut o, &self.request);
        o
    }

    // [@ANCHOR: quac_wire_resumehello_tag_text]
    /// The text the tag covers: `QUAC resume`, a zero byte, the version and every byte before the tag.
    pub fn tag_text(&self) -> Vec<u8> {
        let mut t = sig_prefix("QUAC resume");
        t.extend_from_slice(&self.signed_bytes());
        t
    }

    // [@ANCHOR: quac_resume_hello_encode]
    /// The whole hello, tag included.
    pub fn encode(&self) -> Vec<u8> {
        let mut o = self.signed_bytes();
        o.extend_from_slice(&self.tag);
        o
    }

    // [@ANCHOR: quac_resume_hello_decode]
    /// Parse a hello; `None` for anything malformed, including a flag bit that must be zero.
    pub fn decode(b: &[u8]) -> Option<ResumeHello> {
        let mut r = Reader::new(b);
        let callsign = r.short_bytes()?;
        let flags = r.u8()?;
        if flags & !1 != 0 || !callsign_ok(callsign) {
            return None;
        }
        let ticket = r.array()?;
        let time = r.u32()?;
        let manifest_hint = if flags & 1 != 0 {
            Some(r.array()?)
        } else {
            None
        };
        let request = r.long_bytes()?.to_vec();
        let tag = r.array()?;
        r.done().then(|| ResumeHello {
            callsign: String::from_utf8_lossy(callsign).into_owned(),
            ticket,
            time,
            manifest_hint,
            request,
            tag,
        })
    }
}

// [@ANCHOR: ham_quac_resume_answer]
/// The answer to a resumed hello (section 16.3). Result 1, "ticket unknown", ends after the result byte and has no tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResumeAnswer {
    /// The answering station, upper case.
    pub callsign: String,
    /// 0 resumed, 1 ticket unknown.
    pub resumed: bool,
    /// The server's nonce, for a resumed answer.
    pub nonce: [u8; 8],
    /// The tag, for a resumed answer.
    pub tag: [u8; 8],
}

impl ResumeAnswer {
    // [@ANCHOR: quac_wire_resumeanswer_signed_bytes]
    /// Every byte before the tag.
    pub fn signed_bytes(&self) -> Vec<u8> {
        let mut o = Vec::new();
        put_short(&mut o, self.callsign.as_bytes());
        o.push(if self.resumed { 0 } else { 1 });
        if self.resumed {
            o.extend_from_slice(&self.nonce);
        }
        o
    }

    // [@ANCHOR: quac_wire_resumeanswer_tag_text]
    /// The text the tag covers: the SHA-256 of the whole client hello and every byte of the answer before the tag.
    pub fn tag_text(&self, client_hello_hash: &[u8; 32]) -> Vec<u8> {
        let mut t = client_hello_hash.to_vec();
        t.extend_from_slice(&self.signed_bytes());
        t
    }

    // [@ANCHOR: quac_resume_answer_encode]
    /// The whole answer.
    pub fn encode(&self) -> Vec<u8> {
        let mut o = self.signed_bytes();
        if self.resumed {
            o.extend_from_slice(&self.tag);
        }
        o
    }

    // [@ANCHOR: quac_resume_answer_decode]
    /// Parse an answer; `None` for anything malformed.
    pub fn decode(b: &[u8]) -> Option<ResumeAnswer> {
        let mut r = Reader::new(b);
        let callsign = r.short_bytes()?;
        if !callsign_ok(callsign) {
            return None;
        }
        let callsign = String::from_utf8_lossy(callsign).into_owned();
        match r.u8()? {
            1 => r.done().then_some(ResumeAnswer {
                callsign,
                resumed: false,
                nonce: [0; 8],
                tag: [0; 8],
            }),
            0 => {
                let nonce = r.array()?;
                let tag = r.array()?;
                r.done().then_some(ResumeAnswer {
                    callsign,
                    resumed: true,
                    nonce,
                    tag,
                })
            }
            _ => None,
        }
    }
}
