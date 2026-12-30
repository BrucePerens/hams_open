//! What both ends of a connection do with its data packets: streams by position, acknowledgements, sending lost data again, turns,
//! flights and the quiet timers (HAM-0029 section 7), and the path of section 7.6. No socket and no clock: the driver gives the time.

use crate::crypto::random;
use crate::files::PUT_PREFIX;
use crate::session::{ident_record, PREFIX};
use crate::wire::{put_varint, Channel, Drop_, Frame, MAX_PACKET};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// The most a server holds of streams not yet complete or not yet in order, for one connection. An honest sender is never more
/// than a flight ahead of its receiver (at most 16 packets), so only a dishonest one reaches this.
pub const MAX_BUFFERED: usize = 1 << 20;
/// The most incomplete streams one server connection holds.
const MAX_OPEN_STREAMS: usize = 64;
/// A longer stream part is queued in pieces of this size, so that cutting it into packets does not copy the rest each time.
const PIECE: usize = 4096;

// [@ANCHOR: ham_quac_addr]
/// The opaque address and port of the other end.
pub type Addr = u64;

/// Until a new address has answered its challenge, at most this many times the bytes received from it are sent to it (section 7.6).
pub const PATH_LIMIT: usize = 3;
/// Small packets that may go to an unproven address beyond [`PATH_LIMIT`], counted from the last address proven or
/// the last change of this end's own address (section 7.6).
pub const EXEMPT_PACKETS: u8 = 8;
/// The largest such packet in bytes.
pub const EXEMPT_BYTES: usize = 64;
/// The most packets in a flight (section 7.3).
pub const MAX_FLIGHT: usize = 16;
/// The default flight airtime limit in seconds (section 7.3).
pub const FLIGHT_SECONDS: u64 = 30;
/// The link speed assumed until the driver gives one, in bits per second.
pub const DEFAULT_BPS: u32 = 9600;
/// A station with an open text session identifies this often, in milliseconds: nine minutes, inside the ten of 47 CFR 97.119.
pub const ID_MS: u64 = 540_000;

// [@ANCHOR: quac_quiet_ms]
/// The starting quiet time in milliseconds: 5 seconds, or twice the airtime of one full packet if that is longer (section 7.3).
pub fn quiet_ms(bps: u32) -> u64 {
    (2 * MAX_PACKET as u64 * 8 * 1000 / u64::from(bps.max(1))).max(5000)
}

// [@ANCHOR: quac_backoff_ms]
/// `first` doubled once for each failure, up to 60 seconds or 4 times the starting quiet time, whichever is longer (section 7.3).
pub fn backoff_ms(first: u64, failures: u32, bps: u32) -> u64 {
    let cap = (4 * quiet_ms(bps)).max(60_000);
    first.saturating_mul(1 << failures.min(16)).min(cap)
}

// [@ANCHOR: quac_idle_ms]
/// The idle timeout: 120 seconds, or 24 times the starting quiet time if that is longer (section 7.5), which leaves a sender that
/// waits 2, 4, 4, ... quiet times room for six tries.
pub fn idle_ms(bps: u32) -> u64 {
    (24 * quiet_ms(bps)).max(120_000)
}

// [@ANCHOR: quac_flight_packets]
/// The most full packets in a flight at this speed: those that fit the airtime limit, at least one and at most 16 (section 7.3).
pub fn flight_packets(bps: u32) -> usize {
    let fit = FLIGHT_SECONDS * u64::from(bps) / 8 / MAX_PACKET as u64;
    usize::try_from(fit).map_or(MAX_FLIGHT, |n| n.clamp(1, MAX_FLIGHT))
}

// [@ANCHOR: ham_quac_path]
/// Where one end sends the other's packets, and whether that address has been proven (section 7.6).
#[derive(Default)]
pub(crate) struct Path {
    pub(crate) addr: Option<Addr>,
    /// The data of the challenge that the address has not yet answered.
    challenge: Option<[u8; 8]>,
    received: usize,
    sent: usize,
    /// Packets sent beyond the limit since an address was last proven or this end's own last changed.
    exempt: u8,
    /// A challenge of the other end that the next packet answers.
    answer: Option<[u8; 8]>,
}

impl Path {
    pub(crate) fn at(addr: Addr) -> Path {
        Path {
            addr: Some(addr),
            ..Path::default()
        }
    }

    // [@ANCHOR: quac_path_arrived]
    /// A packet of `len` bytes with a good tag and a new number came from `from`. Only the newest packet moves the path, and a move
    /// replaces any challenge still unanswered. The first address a client hears from is taken as it is.
    fn arrived(&mut self, from: Addr, len: usize, newest: bool) {
        if self.addr == Some(from) {
            self.received += len;
        } else if newest {
            if self.addr.is_some() {
                self.challenge = Some(random::<8>());
                self.received = len;
                self.sent = 0;
            }
            self.addr = Some(from);
        }
    }

    // [@ANCHOR: quac_path_frame]
    /// The two path frames. An answer proves the address only when it repeats the challenge now outstanding.
    fn frame(&mut self, f: &Frame) {
        match f {
            Frame::PathChallenge(d) => self.answer = Some(*d),
            Frame::PathResponse(d) if self.challenge == Some(*d) => {
                self.challenge = None;
                self.exempt = 0;
            }
            _ => {}
        }
    }

    // [@ANCHOR: quac_path_seal]
    /// The path frames every packet now carries, and how many more bytes may be sent to an address not yet proven.
    fn frames(&self) -> (Vec<Frame>, usize) {
        let mut f = Vec::new();
        if let Some(d) = self.challenge {
            f.push(Frame::PathChallenge(d));
        }
        if let Some(d) = self.answer {
            f.push(Frame::PathResponse(d));
        }
        let room = if self.challenge.is_some() {
            (PATH_LIMIT * self.received).saturating_sub(self.sent)
        } else {
            usize::MAX
        };
        (f, room)
    }
}

// [@ANCHOR: ham_quac_inbound_stream]
/// The bytes of one stream as they arrive.
#[derive(Default)]
struct Inbound {
    parts: BTreeMap<u64, Vec<u8>>,
    end: Option<u64>,
    /// The bytes already handed on from a stream that is read as it arrives.
    taken: u64,
}

impl Inbound {
    // [@ANCHOR: quac_stream_add]
    /// Take in a part at `offset`. Parts may repeat and overlap.
    fn add(&mut self, offset: u64, fin: bool, data: Vec<u8>) {
        if fin {
            self.end = offset.checked_add(data.len() as u64);
        }
        let held = self.parts.entry(offset).or_default();
        if data.len() > held.len() {
            *held = data;
        }
    }

    // [@ANCHOR: quac_stream_whole]
    /// The whole stream, once every byte up to its end is here.
    fn whole(&mut self) -> Option<Vec<u8>> {
        let end = self.end?;
        let mut at = 0;
        for (o, d) in &self.parts {
            if *o > at {
                return None;
            }
            at = at.max(o + d.len() as u64);
        }
        if at < end {
            return None;
        }
        let mut whole = Vec::new();
        for (o, d) in std::mem::take(&mut self.parts) {
            let skip = (whole.len() as u64).saturating_sub(o) as usize;
            whole.extend_from_slice(d.get(skip..).unwrap_or(&[]));
        }
        whole.truncate(end as usize);
        Some(whole)
    }

    // [@ANCHOR: quac_stream_peek]
    /// A copy of the bytes from `at` that are here without a gap.
    fn peek(&self, at: u64) -> Vec<u8> {
        let mut out = Vec::new();
        for (o, d) in &self.parts {
            let next = at + out.len() as u64;
            if *o > next {
                break;
            }
            let skip = usize::try_from(next - o).unwrap_or(usize::MAX);
            out.extend_from_slice(d.get(skip..).unwrap_or(&[]));
        }
        out
    }

    // [@ANCHOR: quac_stream_drain]
    /// The bytes that follow what was handed on before, as far as they are here without a gap, and whether the end is reached.
    fn drain(&mut self) -> (Vec<u8>, bool) {
        let mut out = Vec::new();
        while let Some(part) = self.parts.first_entry() {
            let at = *part.key();
            if at > self.taken {
                break;
            }
            let data = part.remove();
            let skip = usize::try_from(self.taken - at).unwrap_or(usize::MAX);
            if let Some(new) = data.get(skip..) {
                out.extend_from_slice(new);
                self.taken += new.len() as u64;
            }
        }
        (out, self.end.is_some_and(|end| self.taken >= end))
    }
}

// [@ANCHOR: ham_quac_received]
/// What one accepted packet brought.
#[derive(Default)]
pub(crate) struct Received {
    /// Streams that are now complete.
    pub(crate) streams: Vec<(u64, Vec<u8>)>,
    /// What has newly arrived in order on text session streams, and whether that ends the stream.
    pub(crate) live: Vec<(u64, Vec<u8>, bool)>,
    /// A ticket.
    pub(crate) ticket: Option<([u8; 8], u16)>,
    /// The `TURN` frame, if the packet ended the other end's flight.
    pub(crate) turn: Option<u8>,
}

// [@ANCHOR: ham_quac_flow]
/// One end of the data of a connection.
pub(crate) struct Flow {
    pub(crate) chan: Channel,
    pub(crate) path: Path,
    pub(crate) bps: u32,
    server: bool,
    /// Stream parts and tickets not yet sent, or to be sent again.
    queue: VecDeque<Frame>,
    /// What each sent packet carried that is sent again if it is lost.
    unacked: BTreeMap<u32, Vec<Frame>>,
    /// What packets judged lost carried, in case a later acknowledgement shows that they arrived after all.
    presumed_lost: BTreeMap<u32, Vec<Frame>>,
    /// Our packets that carried an acknowledgement, and the highest number it listed.
    acks_sent: BTreeMap<u32, u32>,
    /// Numbers below this need not be listed again: the other end has an acknowledgement that covered them.
    ack_floor: u32,
    /// The packets in the next flight.
    window: usize,
    recv: HashMap<u64, Inbound>,
    done: HashSet<u64>,
    /// Text session streams, which are read as they arrive and are never "answered".
    pub(crate) live: HashSet<u64>,
    /// Upload streams of the file profile, which are read as they arrive.
    pub(crate) uploads: HashSet<u64>,
    /// How much has been written on each of them, and which this end has closed.
    written: BTreeMap<u64, (u64, bool)>,
    /// This end's callsign, for the identification of a session.
    pub(crate) callsign: String,
    /// A session is open: keep the connection with `PING` and identify.
    pub(crate) session: bool,
    identified: Option<u64>,
    /// The time of the last packet heard before the `PING` sent for that quiet.
    pinged: Option<u64>,
    /// Streams this end has asked on and has no complete answer for (client only).
    pub(crate) awaiting: HashSet<u64>,
    /// Part of a flight has arrived and not its `TURN` frame.
    pub(crate) partial: bool,
    /// This end's last flight said "answer me" and nothing has arrived since.
    asked: bool,
    /// Something was sent or received since the driver last gave the time.
    stir: bool,
    heard: bool,
    deadline: Option<u64>,
    failures: u32,
    last_heard: Option<u64>,
    dead: bool,
}

impl Flow {
    pub(crate) fn new(chan: Channel, path: Path, bps: u32, server: bool) -> Flow {
        Flow {
            chan,
            path,
            bps,
            server,
            queue: VecDeque::new(),
            unacked: BTreeMap::new(),
            presumed_lost: BTreeMap::new(),
            acks_sent: BTreeMap::new(),
            ack_floor: 0,
            window: flight_packets(bps),
            recv: HashMap::new(),
            done: HashSet::new(),
            live: HashSet::new(),
            uploads: HashSet::new(),
            written: BTreeMap::new(),
            callsign: String::new(),
            session: false,
            identified: None,
            pinged: None,
            awaiting: HashSet::new(),
            partial: false,
            asked: false,
            stir: true,
            heard: true,
            deadline: None,
            failures: 0,
            last_heard: None,
            dead: false,
        }
    }

    pub(crate) fn window(&self) -> usize {
        self.window
    }

    pub(crate) fn dead(&self) -> bool {
        self.dead
    }

    // [@ANCHOR: quac_flow_push]
    /// Queue a part of a stream (or a ticket) for the next flight.
    pub(crate) fn push(&mut self, f: Frame) {
        let Frame::Stream {
            id,
            offset,
            fin,
            data,
        } = f
        else {
            self.queue.push_back(f);
            return;
        };
        let pieces = data.len().div_ceil(PIECE).max(1);
        for i in 0..pieces {
            let from = i * PIECE;
            self.queue.push_back(Frame::Stream {
                id,
                offset: offset + from as u64,
                fin: fin && i + 1 == pieces,
                data: data[from..data.len().min(from + PIECE)].to_vec(),
            });
        }
    }

    // [@ANCHOR: quac_flow_partial_stream]
    /// The bytes of the incomplete stream `id` from `at` that are here in order.
    pub(crate) fn peek(&self, id: u64, at: u64) -> Vec<u8> {
        self.recv.get(&id).map_or_else(Vec::new, |r| r.peek(at))
    }

    // [@ANCHOR: quac_flow_close_inbound]
    /// Nothing more of stream `id` is wanted.
    pub(crate) fn close_inbound(&mut self, id: u64) {
        self.recv.remove(&id);
        self.done.insert(id);
    }

    // [@ANCHOR: quac_flow_buffered]
    /// The bytes held of streams not yet complete or not yet in order.
    pub(crate) fn buffered(&self) -> usize {
        self.recv
            .values()
            .flat_map(|r| r.parts.values())
            .map(Vec::len)
            .sum()
    }

    // [@ANCHOR: quac_flow_send_live]
    /// Queue more of a session stream; nothing after its end.
    pub(crate) fn send_live(&mut self, id: u64, data: Vec<u8>, fin: bool) {
        let (at, closed) = self.written.entry(id).or_default();
        if *closed || (data.is_empty() && !fin) {
            return;
        }
        let offset = *at;
        *at += data.len() as u64;
        *closed = fin;
        self.queue.push_back(Frame::Stream {
            id,
            offset,
            fin,
            data,
        });
    }

    /// Whether this end may start a flight: it is not in the middle of hearing one and has no question out.
    pub(crate) fn ready(&self) -> bool {
        !self.partial && !self.asked
    }

    /// Whether anything waits to be sent.
    pub(crate) fn pending(&self) -> bool {
        !self.queue.is_empty()
    }

    // [@ANCHOR: quac_flow_offer]
    /// The flight to start now, if there is something to send and this end may.
    pub(crate) fn offer(&mut self) -> Vec<Vec<u8>> {
        if self.ready() && self.pending() {
            self.flight()
        } else {
            Vec::new()
        }
    }

    /// The first session stream this end can still write on.
    fn open_stream(&self) -> Option<u64> {
        self.written.iter().find(|(_, w)| !w.1).map(|(id, _)| *id)
    }

    // [@ANCHOR: quac_flow_ping_after]
    /// The quiet after which a session sends `PING` (section 7.5): half the idle timeout; the server waits longer, so that the
    /// two ends do not transmit together.
    fn ping_after(&self) -> u64 {
        idle_ms(self.bps) * if self.server { 5 } else { 4 } / 8
    }

    // [@ANCHOR: quac_flow_session_timers]
    /// The timers a text session adds: identification every nine minutes, also on an idle link, and `PING` after half the idle
    /// timeout of quiet. A `PING` names no station, so it does not count as identification.
    fn session_timers(&mut self, now: u64) -> Vec<Vec<u8>> {
        let identified = *self.identified.get_or_insert(now);
        // data a session wrote while this end could not transmit
        if !self.live.is_empty() {
            let flight = self.offer();
            if !flight.is_empty() {
                return flight;
            }
        }
        if !self.session {
            return Vec::new();
        }
        if now.saturating_sub(identified) >= ID_MS && self.ready() {
            if let Some(id) = self.open_stream() {
                self.identified = Some(now);
                self.send_live(id, ident_record(&self.callsign.clone()), false);
                return self.flight();
            }
        }
        if let Some(heard) = self.last_heard {
            if self.ready() && self.pinged != Some(heard) && now >= heard + self.ping_after() {
                self.pinged = Some(heard);
                return self.control(Some(Frame::Ping), true);
            }
        }
        Vec::new()
    }

    // [@ANCHOR: quac_flow_last_words]
    /// The connection of a session has timed out: one last transmission that names this station (47 CFR 97.119(a), the end of a
    /// communication). Nothing waits for an answer to it.
    fn last_words(&mut self) -> Vec<Vec<u8>> {
        let Some(id) = self.open_stream().filter(|_| self.session) else {
            return Vec::new();
        };
        let data = ident_record(&self.callsign);
        let offset = self.written.get(&id).map_or(0, |w| w.0);
        self.control(
            Some(Frame::Stream {
                id,
                offset,
                fin: true,
                data,
            }),
            false,
        )
    }

    // [@ANCHOR: quac_flow_receive]
    /// Check and take in one data packet from `from`: the path, the acknowledgement, what is lost, the streams and the turn.
    pub(crate) fn receive(&mut self, from: Addr, packet: &[u8]) -> Result<Received, Drop_> {
        let (newest, frames) = self.chan.open(packet)?;
        self.path.arrived(from, packet.len(), newest);
        self.stir = true;
        self.heard = true;
        self.asked = false;
        self.failures = 0;
        let mut got = Received::default();
        let mut ack = None;
        let mut data = false;
        for f in frames {
            self.path.frame(&f);
            match f {
                Frame::Turn(t) => got.turn = Some(t),
                Frame::Ack(r) => ack = Some(r),
                Frame::Ticket { id, minutes } => {
                    data = true;
                    got.ticket = Some((id, minutes));
                }
                Frame::Stream {
                    id,
                    offset,
                    fin,
                    data: bytes,
                } => {
                    data = true;
                    // a client's stream that is being answered has arrived
                    self.awaiting_answer(id);
                    if self.done.contains(&id) {
                        continue;
                    }
                    let inbound = self.recv.entry(id).or_default();
                    inbound.add(offset, fin, bytes);
                    // a client opens a session with its first two bytes
                    if self.server
                        && !self.live.contains(&id)
                        && inbound.taken == 0
                        && inbound
                            .parts
                            .get(&0)
                            .is_some_and(|p| p.starts_with(&PREFIX))
                    {
                        self.live.insert(id);
                    }
                    if self.server && inbound.taken == 0 && inbound.peek(0).starts_with(PUT_PREFIX)
                    {
                        self.uploads.insert(id);
                    }
                    if self.live.contains(&id) || self.uploads.contains(&id) {
                        let (new, end) = inbound.drain();
                        if end {
                            self.recv.remove(&id);
                            self.done.insert(id);
                        }
                        if !new.is_empty() || end {
                            got.live.push((id, new, end));
                        }
                    } else if let Some(whole) = inbound.whole() {
                        self.recv.remove(&id);
                        self.done.insert(id);
                        self.awaiting.remove(&id);
                        got.streams.push((id, whole));
                    }
                }
                _ => {}
            }
        }
        if self.server && (self.buffered() > MAX_BUFFERED || self.recv.len() > MAX_OPEN_STREAMS) {
            return Err(Drop_::Fault);
        }
        self.partial = got.turn.is_none() && (data || self.partial);
        // a packet with nothing but TURN "answer me" comes from a sender that heard nothing: all this end sent is lost
        let probe = got.turn == Some(0) && !data && ack.is_none();
        if let Some(ranges) = &ack {
            self.acked(ranges, newest);
        } else if probe && newest {
            self.lost();
        }
        Ok(got)
    }

    // [@ANCHOR: quac_flow_awaiting_answer]
    /// The other end is sending on `id`, so it has had all of this end's stream `id`: those parts are not sent again.
    fn awaiting_answer(&mut self, id: u64) {
        if self.server || !self.awaiting.contains(&id) {
            return;
        }
        let other = |f: &Frame| !matches!(f, Frame::Stream { id: s, .. } if *s == id);
        self.queue.retain(other);
        for frames in self.unacked.values_mut() {
            frames.retain(other);
        }
        self.unacked.retain(|_, f| !f.is_empty());
    }

    // [@ANCHOR: quac_flow_acked]
    /// An acknowledgement: what it lists has arrived. On a half-duplex link whatever else was sent before it was made is lost.
    fn acked(&mut self, ranges: &[(u32, u32)], newest: bool) {
        let has = |n: u32| ranges.iter().any(|(lo, hi)| (*lo..=*hi).contains(&n));
        self.late_arrivals(&has);
        let before = self.unacked.len();
        self.unacked.retain(|n, _| !has(*n));
        let arrived = before - self.unacked.len();
        for (n, largest) in &self.acks_sent {
            if has(*n) {
                self.ack_floor = self.ack_floor.max(*largest);
            }
        }
        self.acks_sent.retain(|n, _| !has(*n));
        if newest && !self.unacked.is_empty() {
            self.lost();
        } else if arrived > 0 {
            self.window = (self.window + 1).min(flight_packets(self.bps));
        }
    }

    // [@ANCHOR: quac_flow_late_arrivals]
    /// A packet judged lost that is acknowledged after all (the two ends transmitted at once, or the packets crossed on a full-duplex
    /// path) has its copies withdrawn. Without this, two exchanges running side by side could send the same data for ever.
    fn late_arrivals(&mut self, has: &impl Fn(u32) -> bool) {
        let mut arrived = Vec::new();
        self.presumed_lost.retain(|n, frames| {
            let got = has(*n);
            if got {
                arrived.append(frames);
            }
            !got
        });
        if arrived.is_empty() {
            return;
        }
        let needed = |f: &Frame| !arrived.iter().any(|a| covers(a, f));
        self.queue.retain(needed);
        for frames in self.unacked.values_mut() {
            frames.retain(needed);
        }
        self.unacked.retain(|_, f| !f.is_empty());
    }

    /// The link carried a transmission to this end, readable or not: the quiet timer starts again after it (section 7.3).
    pub(crate) fn carrier(&mut self) {
        self.stir = true;
    }

    // [@ANCHOR: quac_flow_lost]
    /// Queue everything unacknowledged again, ahead of what has not been sent yet, and halve the flight.
    fn lost(&mut self) {
        if self.unacked.is_empty() {
            return;
        }
        let lost = std::mem::take(&mut self.unacked);
        let again: Vec<Frame> = lost.values().flatten().cloned().collect();
        self.presumed_lost.extend(lost);
        while self.presumed_lost.len() > 1024 {
            self.presumed_lost.pop_first();
        }
        for f in again.into_iter().rev() {
            self.queue.push_front(f);
        }
        self.window = (self.window / 2).max(1);
    }

    // [@ANCHOR: quac_flow_answer]
    /// The flight this end sends for a packet just received: none until the other end's flight has ended; then one when it asked for an
    /// answer, or when there is data to send (the link is at rest and either end may transmit).
    pub(crate) fn answer(&mut self, got: &Received) -> Vec<Vec<u8>> {
        match got.turn {
            Some(t) if t == 0 || !self.queue.is_empty() => self.flight(),
            _ => Vec::new(),
        }
    }

    // [@ANCHOR: quac_flow_ack_frame]
    fn ack_frame(&self) -> Option<Frame> {
        let ranges = self.chan.ranges(self.ack_floor);
        (!ranges.is_empty()).then_some(Frame::Ack(ranges))
    }

    // [@ANCHOR: quac_flow_moved]
    /// This end's own address has changed: the `PING` of section 7.6 rule 5, with a new allowance for an unproven address.
    pub(crate) fn moved(&mut self) -> Vec<Vec<u8>> {
        self.path.exempt = 0;
        self.control(Some(Frame::Ping), true)
    }

    // [@ANCHOR: quac_flow_control]
    /// One small packet that says "answer me": the acknowledgement when `ack` is set, the path frames, `extra` and `TURN`. Queued data
    /// waits. When the limit of an unproven address is spent it is still sent, or an end that changes address meanwhile could never be
    /// heard again; but at most [`EXEMPT_PACKETS`] such packets of at most [`EXEMPT_BYTES`] bytes until an address is proven or this
    /// end's own changes, neither of which a copied packet can bring about, so it cannot turn this end on a stranger. The oldest ranges of the acknowledgement are left out to fit.
    pub(crate) fn control(&mut self, extra: Option<Frame>, ack: bool) -> Vec<Vec<u8>> {
        let mut ranges = if ack {
            self.chan.ranges(self.ack_floor)
        } else {
            Vec::new()
        };
        let (path, room) = self.path.frames();
        let over = loop {
            let mut frames = Vec::new();
            if !ranges.is_empty() {
                frames.push(Frame::Ack(ranges.clone()));
            }
            frames.extend(path.iter().cloned());
            frames.extend(extra.clone());
            frames.push(Frame::Turn(0));
            let len = self.chan.sealed_len(&frames);
            if len <= room {
                return vec![self.seal(frames, true)];
            }
            if len <= EXEMPT_BYTES || ranges.len() <= 1 {
                break frames;
            }
            ranges.pop();
        };
        if self.path.exempt >= EXEMPT_PACKETS || self.chan.sealed_len(&over) > EXEMPT_BYTES {
            return Vec::new();
        }
        self.path.exempt += 1;
        vec![self.seal(over, true)]
    }

    // [@ANCHOR: quac_flow_seal]
    /// Seal one packet and keep what has to be known of it until it is acknowledged.
    fn seal(&mut self, mut frames: Vec<Frame>, asks: bool) -> Vec<u8> {
        self.path.sent += self.chan.sealed_len(&frames);
        let n = self.chan.next_number();
        if let Some(Frame::Ack(r)) = frames.first() {
            if let Some((_, hi)) = r.first() {
                self.acks_sent.insert(n, *hi);
            }
        }
        if frames.iter().any(|f| matches!(f, Frame::PathResponse(_))) {
            self.path.answer = None;
        }
        let p = self.chan.seal(&frames);
        frames.retain(|f| matches!(f, Frame::Stream { .. } | Frame::Ticket { .. }));
        if !frames.is_empty() {
            self.unacked.insert(n, frames);
        }
        self.asked = asks;
        self.stir = true;
        p
    }

    /// One flight of at most the window, from the queue.
    pub(crate) fn flight(&mut self) -> Vec<Vec<u8>> {
        self.build(self.window, usize::MAX, None)
    }

    // [@ANCHOR: quac_flow_build]
    /// Seal a flight of at most `packets` packets and `bytes` bytes (but never fewer than one packet): the acknowledgement first, the
    /// path frames in every packet, `extra`, then as much of the queue as fits, and `TURN` last. `turn` overrides what the turn says.
    pub(crate) fn build(&mut self, packets: usize, bytes: usize, turn: Option<u8>) -> Vec<Vec<u8>> {
        let (path, mut room) = self.path.frames();
        let mut bytes = bytes.min(room);
        let mut plan: Vec<Vec<Frame>> = Vec::new();
        let mut first_head = path.clone();
        if let Some(a) = self.ack_frame() {
            first_head.insert(0, a);
        }
        loop {
            let head = if plan.is_empty() { &first_head } else { &path };
            let mut frames = head.clone();
            // the turn frame's two bytes are counted in every packet, since any may be the last
            frames.push(Frame::Turn(0));
            let base = self.chan.sealed_len(&frames);
            let limit = MAX_PACKET.min(bytes);
            let mut len = base;
            frames.pop();
            let had = frames.len();
            while let Some(f) = self.queue.pop_front() {
                match split(f, limit.saturating_sub(len)) {
                    (Some(fits), rest) => {
                        len += self.chan.sealed_len(std::slice::from_ref(&fits))
                            - self.chan.sealed_len(&[]);
                        frames.push(fits);
                        if let Some(rest) = rest {
                            self.queue.push_front(rest);
                            break;
                        }
                    }
                    (None, rest) => {
                        if let Some(rest) = rest {
                            self.queue.push_front(rest);
                        }
                        break;
                    }
                }
            }
            if frames.len() == had && !plan.is_empty() {
                break;
            }
            plan.push(frames);
            bytes = bytes.saturating_sub(len);
            if self.queue.is_empty() || plan.len() >= packets || bytes == 0 {
                break;
            }
        }
        let session = plan
            .iter()
            .flatten()
            .any(|f| matches!(f, Frame::Stream { id, .. } if self.live.contains(id)));
        let turn = turn.unwrap_or_else(|| {
            let ask = session
                || self.path.challenge.is_some()
                || !self.queue.is_empty()
                || (!self.server && !self.awaiting.is_empty());
            u8::from(!ask)
        });
        let last = plan.len() - 1;
        let mut out = Vec::new();
        for (i, mut frames) in plan.into_iter().enumerate() {
            if i == last {
                frames.push(Frame::Turn(turn));
            }
            // an address not yet proven is sent nothing over its limit
            let len = self.chan.sealed_len(&frames);
            if len > room {
                self.requeue(frames);
                continue;
            }
            room -= len;
            out.push(self.seal(frames, turn == 0));
        }
        out
    }

    // [@ANCHOR: quac_flow_requeue]
    /// Put frames that could not be sent back at the head of the queue.
    fn requeue(&mut self, frames: Vec<Frame>) {
        for f in frames.into_iter().rev() {
            if matches!(f, Frame::Stream { .. } | Frame::Ticket { .. }) {
                self.queue.push_front(f);
            }
        }
    }

    // [@ANCHOR: quac_flow_poll]
    /// The quiet timers of section 7.3 at time `now` in milliseconds. To be called after every packet sent or received, once it has
    /// left the air, and when [`Flow::deadline`] comes; never while a transmission is being received. Returns the flight to send.
    pub(crate) fn poll(&mut self, now: u64) -> Vec<Vec<u8>> {
        if self.dead {
            return Vec::new();
        }
        if self.heard || self.last_heard.is_none() {
            self.heard = false;
            self.last_heard = Some(now);
        }
        if now.saturating_sub(self.last_heard.unwrap_or(now)) >= idle_ms(self.bps) {
            self.dead = true;
            self.deadline = None;
            return self.last_words();
        }
        let due = self.session_timers(now);
        if !due.is_empty() {
            return due;
        }
        let gap = self.partial || self.recv.values().any(|r| !r.parts.is_empty());
        if self.stir {
            self.stir = false;
            // a receiver with a gap waits the quiet time, a sender that asked waits twice that, so they do not transmit together
            let first = quiet_ms(self.bps) * if gap { 1 } else { 2 };
            // a server waiting for the same reason as its client (both have a gap, or both asked) would transmit with it, which the
            // waits of section 7.3 do not prevent: the server waits a quarter of the quiet time longer
            let later = if self.server {
                quiet_ms(self.bps) / 4
            } else {
                0
            };
            // a server sends nothing by itself to an address that has not shown it received the server hello (section 6 rule 3): the
            // client's hello timer covers that case
            let proven = !self.server || self.chan.has_accepted();
            self.deadline = (proven && (gap || self.asked || !self.awaiting.is_empty()))
                .then(|| now + backoff_ms(first, self.failures, self.bps) + later);
            return Vec::new();
        }
        if self.deadline.is_none_or(|d| now < d) {
            return Vec::new();
        }
        self.failures += 1;
        self.deadline = None;
        // a receiver with a gap says what has arrived; a sender that heard nothing sends only TURN "answer me": the data is long and
        // the lost answer was probably short
        let out = self.control(None, gap);
        self.stir = true;
        out
    }

    // [@ANCHOR: quac_flow_deadline]
    /// When [`Flow::poll`] next has something to do, in milliseconds.
    pub(crate) fn deadline(&self) -> Option<u64> {
        let idle = self.last_heard.map(|t| t + idle_ms(self.bps));
        if self.dead {
            return None;
        }
        if !self.session {
            return self.deadline.map(|d| d.min(idle.unwrap_or(d)));
        }
        let ping = self
            .last_heard
            .filter(|h| self.ready() && self.pinged != Some(*h))
            .map(|h| h + self.ping_after());
        let ident = self.identified.filter(|_| self.ready()).map(|t| t + ID_MS);
        [self.deadline, idle, ping, ident]
            .into_iter()
            .flatten()
            .min()
    }
}

// [@ANCHOR: quac_covers]
/// Whether `arrived` delivered everything `f` would.
fn covers(arrived: &Frame, f: &Frame) -> bool {
    match (arrived, f) {
        (
            Frame::Stream {
                id: a,
                offset: ao,
                fin: afin,
                data: ad,
            },
            Frame::Stream {
                id,
                offset,
                fin,
                data,
            },
        ) => {
            a == id
                && offset >= ao
                && offset + data.len() as u64 <= ao + ad.len() as u64
                && (*afin || !*fin)
        }
        _ => arrived == f,
    }
}

// [@ANCHOR: quac_split_stream]
/// Cut a queued frame to `room` bytes: the part that fits (with the same stream position) and the rest.
fn split(f: Frame, room: usize) -> (Option<Frame>, Option<Frame>) {
    match f {
        Frame::Stream {
            id,
            offset,
            fin,
            mut data,
        } => {
            let mut head = Vec::new();
            put_varint(&mut head, id);
            put_varint(&mut head, offset);
            let fixed = 1 + head.len() + 2;
            if fixed + data.len() <= room {
                return (
                    Some(Frame::Stream {
                        id,
                        offset,
                        fin,
                        data,
                    }),
                    None,
                );
            }
            if room <= fixed || data.is_empty() {
                let whole = Frame::Stream {
                    id,
                    offset,
                    fin,
                    data,
                };
                return (None, Some(whole));
            }
            let rest = data.split_off(room - fixed);
            let cut = data.len() as u64;
            (
                Some(Frame::Stream {
                    id,
                    offset,
                    fin: false,
                    data,
                }),
                Some(Frame::Stream {
                    id,
                    offset: offset + cut,
                    fin,
                    data: rest,
                }),
            )
        }
        Frame::Ticket { .. } if room < 11 => (None, Some(f)),
        other => (Some(other), None),
    }
}
