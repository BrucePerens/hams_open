//! The two ends of an exchange: the server that answers hellos and the client that sends them (HAM-0029 sections 4 to 6).
//! A packet goes in, the packets to send come out; there is no socket here, so the same code runs on the simulated band and on a real one.

use crate::cache::CertCache;
use crate::crypto::{
    expand, extract, random, sha256, sign, tag8, tags_equal, valid_share, verify, KeyShare,
};
use crate::trust::{short_fp, ChainStatus, Trust, Verified};
use crate::wire::{
    hello_packets, parse_hello_part, CertRef, Channel, ClientHello, Drop_, Frame, Reassembly,
    Result_, ResumeAnswer, ResumeHello, ServerHello, CLIENT_HELLO, DATA_TO_SERVER, RESUME_ANSWER,
    RESUME_HELLO, SERVER_HELLO,
};
use p256::ecdsa::SigningKey;
use std::collections::{HashMap, HashSet};

/// The time window of section 1, in seconds.
pub const TIME_WINDOW: u64 = 300;
/// A flight sent again to the address that asked for it: at most this many times (section 5 rule 1).
pub const MAX_RESENDS: u8 = 4;
/// The longest ticket lifetime in minutes (45 days, section 16.1 point 4).
pub const MAX_TICKET_MINUTES: u16 = 64_800;
/// The default ticket lifetime in minutes (7 days).
pub const DEFAULT_TICKET_MINUTES: u16 = 10_080;
/// Live tickets one server keeps for one client certificate (section 16.1 point 3).
pub const MAX_TICKETS_PER_CLIENT: usize = 4;
/// Connections one server holds for one address (section 3.2).
pub const MAX_CONNS_PER_ADDR: usize = 4;
/// Until a new address has answered its challenge, at most this many times the bytes received from it are sent to it (section 7.6).
pub const PATH_LIMIT: usize = 3;

/// What answers a request: the bytes of the request in, the bytes of the response out.
pub type Handler = Box<dyn FnMut(&[u8]) -> Vec<u8>>;

/// The opaque address and port of the other end.
pub type Addr = u64;

/// A station: its callsign, its certificate chain (end certificate first) and the signing key of the end certificate.
#[derive(Clone)]
pub struct Identity {
    /// Upper-case callsign.
    pub callsign: String,
    /// The end certificate and the certificates above it that the other end cannot be assumed to hold.
    pub chain: Vec<Vec<u8>>,
    /// The key of the end certificate.
    pub key: SigningKey,
}

// [@ANCHOR: quac_is_idempotent]
/// Whether a request of section 8.1 is `GET`, `HEAD` or `OPTIONS` with no body.
pub fn is_idempotent(req: &[u8]) -> bool {
    let Some(end) = req.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let method = req.split(|b| *b == b' ').next().unwrap_or(&[]);
    end + 4 == req.len() && matches!(method, b"GET" | b"HEAD" | b"OPTIONS")
}

fn derive(prk: &[u8; 32], c2s: &[u8], s2c: &[u8]) -> ([u8; 32], [u8; 32]) {
    (expand(prk, c2s), expand(prk, s2c))
}

// [@ANCHOR: quac_peer_connection_id]
/// The 4-byte connection identifier of section 3.2, from the pseudo-random key of the connection (section 4.3 or 16.3).
fn connection_id(prk: &[u8; 32]) -> [u8; 4] {
    let mut id = [0u8; 4];
    id.copy_from_slice(&expand(prk, b"QUAC connection identifier")[..4]);
    id
}

/// Where one end sends the other's packets, and whether that address has been proven (section 7.6).
#[derive(Default)]
struct Path {
    addr: Option<Addr>,
    /// The data of the challenge that the address has not yet answered.
    challenge: Option<[u8; 8]>,
    received: usize,
    sent: usize,
    /// Frames waiting for the address to be proven.
    held: Vec<Frame>,
    /// A challenge of the other end that the next packet answers.
    answer: Option<[u8; 8]>,
}

impl Path {
    fn at(addr: Addr) -> Path {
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
            Frame::PathResponse(d) if self.challenge == Some(*d) => self.challenge = None,
            _ => {}
        }
    }

    /// Whether held frames may go now.
    fn released(&self) -> bool {
        self.challenge.is_none() && !self.held.is_empty()
    }

    // [@ANCHOR: quac_path_seal]
    /// The packet to send now with the held frames, then `frames`, then the turn frame `turn`, the path frames first. When the address
    /// is not yet proven and the whole packet is over the limit, the other frames are held and only the path frames and "answer me" go;
    /// none when even that is over the limit.
    fn seal(&mut self, chan: &mut Channel, frames: Vec<Frame>, turn: u8) -> Option<Vec<u8>> {
        let mut head = Vec::new();
        if let Some(d) = self.challenge {
            head.push(Frame::PathChallenge(d));
        }
        if let Some(d) = self.answer {
            head.push(Frame::PathResponse(d));
        }
        let mut body = std::mem::take(&mut self.held);
        body.extend(frames);
        let mut all = head.clone();
        all.extend(body.iter().cloned());
        all.push(Frame::Turn(turn));
        if self.challenge.is_some() {
            let room = (PATH_LIMIT * self.received).saturating_sub(self.sent);
            if chan.sealed_len(&all) > room {
                self.held = body;
                all = head;
                all.push(Frame::Turn(0));
                if chan.sealed_len(&all) > room {
                    return None;
                }
            }
        }
        self.answer = None;
        let p = chan.seal(&all);
        self.sent += p.len();
        Some(p)
    }
}

fn fit_budget(flight: &[Vec<u8>], budget: usize) -> Vec<Vec<u8>> {
    let mut used = 0;
    flight
        .iter()
        .take_while(|p| {
            used += p.len();
            used <= budget
        })
        .cloned()
        .collect()
}

struct Seen {
    addr: Addr,
    /// The identifier of the connection this hello made.
    conn: [u8; 4],
    at: u64,
    flight: Vec<Vec<u8>>,
    resent: u8,
}

struct ServerConn {
    chan: Channel,
    path: Path,
    /// The order of creation, for the limit of connections for one address.
    born: u64,
    confirmed: bool,
    streams: HashMap<u64, Vec<u8>>,
    /// The ticket whose resumed hello made this connection.
    ticket: Option<[u8; 8]>,
}

/// What the server keeps for one ticket (section 16.1 point 3).
struct TicketRec {
    rs: [u8; 32],
    callsign: String,
    fp: [u8; 8],
    client: ChainStatus,
    server: ChainStatus,
    end: u64,
    last_time: u32,
    addr: Addr,
    flight: Vec<Vec<u8>>,
    resent: u8,
    confirmed: bool,
}

/// A server of one station.
pub struct Server {
    id: Identity,
    trust: Trust,
    names: Vec<String>,
    handler: Handler,
    /// Whether this server has a clock it trusts (section 5 rule 2).
    pub has_clock: bool,
    started: u64,
    seen: HashMap<[u8; 33], Seen>,
    /// Connections by identifier; two may share one by chance, and the tag tells them apart.
    conns: HashMap<[u8; 4], Vec<ServerConn>>,
    made: u64,
    parts: HashMap<(Addr, Vec<u8>), Reassembly>,
    cache: CertCache,
    tickets: HashMap<[u8; 8], TicketRec>,
    per_client: HashMap<(String, [u8; 8]), Vec<[u8; 8]>>,
    /// The lifetime of the tickets this server issues, in minutes; zero refuses resumption (an operator setting, section 12.10).
    pub ticket_minutes: u16,
    /// The most live tickets held in all.
    pub max_tickets: usize,
}

impl Server {
    /// A server that serves `names`, started at `now`, and answers each request with `handler`.
    pub fn new(
        id: Identity,
        trust: Trust,
        names: &[&str],
        now: u64,
        handler: impl FnMut(&[u8]) -> Vec<u8> + 'static,
    ) -> Server {
        Server {
            id,
            trust,
            names: names.iter().map(|s| (*s).to_string()).collect(),
            handler: Box::new(handler),
            has_clock: true,
            started: now,
            seen: HashMap::new(),
            conns: HashMap::new(),
            made: 0,
            parts: HashMap::new(),
            cache: CertCache::new(10_000),
            tickets: HashMap::new(),
            per_client: HashMap::new(),
            ticket_minutes: DEFAULT_TICKET_MINUTES,
            max_tickets: 100_000,
        }
    }

    /// How many live tickets are held.
    pub fn ticket_count(&self) -> usize {
        self.tickets.len()
    }

    /// Forget every ticket, as a server does that has lost its state.
    pub fn forget_tickets(&mut self) {
        self.tickets.clear();
        self.per_client.clear();
    }

    // [@ANCHOR: quac_peer_server_remove_ticket]
    fn remove_ticket(&mut self, id: &[u8; 8]) {
        if let Some(t) = self.tickets.remove(id) {
            if let Some(v) = self.per_client.get_mut(&(t.callsign, t.fp)) {
                v.retain(|x| x != id);
            }
        }
    }

    /// How many connections are held whose path is now `from`.
    pub fn connections(&self, from: Addr) -> usize {
        self.conns
            .values()
            .flatten()
            .filter(|c| c.path.addr == Some(from))
            .count()
    }

    // [@ANCHOR: quac_server_add_conn]
    /// Keep a new connection, dropping the oldest of its address when that address holds [`MAX_CONNS_PER_ADDR`].
    fn add_conn(&mut self, mut conn: ServerConn) {
        let from = conn.path.addr;
        let same = || {
            self.conns
                .values()
                .flatten()
                .filter(|c| c.path.addr == from)
        };
        if same().count() >= MAX_CONNS_PER_ADDR {
            if let Some(oldest) = same().map(|c| c.born).min() {
                self.conns.retain(|_, v| {
                    v.retain(|c| c.born != oldest);
                    !v.is_empty()
                });
            }
        }
        self.made += 1;
        conn.born = self.made;
        self.conns.entry(conn.chan.id()).or_default().push(conn);
    }

    /// The trust store, to add revocation lists.
    pub fn trust_mut(&mut self) -> &mut Trust {
        &mut self.trust
    }

    /// The certificate cache of section 15.
    pub fn cache_mut(&mut self) -> &mut CertCache {
        &mut self.cache
    }

    // [@ANCHOR: quac_server_add_crl]
    /// Take in a revocation list and remove the cache entries it names, at once (section 15 point 3). Returns whether the list was taken.
    pub fn add_crl_pem(&mut self, pem: &[u8], now: u64) -> bool {
        let taken = self.trust.add_crl_pem(pem);
        if taken {
            self.cache.purge(&self.trust, now);
            let trust = &self.trust;
            let dead: Vec<[u8; 8]> = self
                .tickets
                .iter()
                .filter(|(_, t)| {
                    !trust.status_ok(&t.client, now) || !trust.status_ok(&t.server, now)
                })
                .map(|(id, _)| *id)
                .collect();
            for id in dead {
                self.remove_ticket(&id);
            }
        }
        taken
    }

    // [@ANCHOR: quac_server_handle]
    /// One UDP payload from `from` at the server's time `now`. Returns the packets to send back, which are none for everything dropped.
    pub fn handle(&mut self, from: Addr, packet: &[u8], now: u64) -> Vec<Vec<u8>> {
        self.handle_routed(from, packet, now).1
    }

    // [@ANCHOR: quac_server_handle_routed]
    /// As [`Server::handle`], with the address to send the packets to: after a move, or for a late packet from an old address, it is the
    /// connection's current path and not `from`.
    pub fn handle_routed(&mut self, from: Addr, packet: &[u8], now: u64) -> (Addr, Vec<Vec<u8>>) {
        match packet.first() {
            Some(&CLIENT_HELLO | &RESUME_HELLO) => (from, self.on_client_hello(from, packet, now)),
            Some(&DATA_TO_SERVER) => self.on_data(from, packet),
            _ => (from, Vec::new()),
        }
    }

    // [@ANCHOR: quac_peer_server_on_client_hello]
    fn on_client_hello(&mut self, from: Addr, packet: &[u8], now: u64) -> Vec<Vec<u8>> {
        let Some(part) = parse_hello_part(packet) else {
            return Vec::new();
        };
        let key = (from, part.src.to_vec());
        let whole = self.parts.entry(key.clone()).or_default().add(&part);
        let Some(bytes) = whole else {
            return Vec::new();
        };
        self.parts.remove(&key);
        if part.ty == RESUME_HELLO {
            self.resume_hello(from, part.src, &bytes, now)
        } else {
            self.client_hello(from, part.src, &bytes, now)
        }
    }

    // [@ANCHOR: quac_peer_server_own_cert_for]
    /// The server's certificate for a hello: only its short fingerprint when the client named that same certificate (section 4.2 field 6).
    fn own_cert_for(&self, named: Option<[u8; 8]>) -> CertRef {
        let fp = self.id.chain.first().map(|c| short_fp(c));
        match (named, fp) {
            (Some(n), Some(f)) if n == f => CertRef::Fp(f),
            _ => CertRef::Full(self.id.chain.clone()),
        }
    }

    fn reply(&self, hello_id: &[u8], sh: &ServerHello) -> Vec<Vec<u8>> {
        hello_packets(SERVER_HELLO, hello_id, &[], &sh.encode())
    }

    // [@ANCHOR: quac_server_client_hello]
    fn client_hello(
        &mut self,
        from: Addr,
        hello_id: &[u8],
        bytes: &[u8],
        now: u64,
    ) -> Vec<Vec<u8>> {
        self.seen
            .retain(|_, s| now.saturating_sub(s.at) < 2 * TIME_WINDOW);
        let Some(ch) = ClientHello::decode(bytes) else {
            return Vec::new();
        };
        // section 5 rule 1: a key share remembered is a retransmission, and is never acted on again
        if let Some(s) = self.seen.get_mut(&ch.key_share) {
            if s.addr == from {
                let confirmed = self
                    .conns
                    .get(&s.conn)
                    .is_some_and(|v| v.iter().any(|c| c.confirmed));
                if s.resent >= MAX_RESENDS || confirmed {
                    return Vec::new();
                }
                s.resent += 1;
                return s.flight.clone();
            }
            // section 6 rule 2: from another address, at most three times what was received
            return fit_budget(&s.flight, 3 * bytes.len());
        }
        let v = match &ch.cert {
            CertRef::Full(chain) => {
                let Ok(v) = self.trust.verify(chain, now) else {
                    return Vec::new();
                };
                if !verify(&v.key, &ch.signing_text(), &ch.signature) {
                    return Vec::new();
                }
                // stored only after the signature has checked too (section 15 point 2)
                self.cache.store_verified(chain, &v);
                v
            }
            CertRef::Fp(fp) => {
                // an entry that is missing, bad, or whose key does not verify the signature leads only to "certificate wanted" (section 4.2)
                match self.cache.lookup(&self.trust, &ch.callsign, fp, now) {
                    Some(v) if verify(&v.key, &ch.signing_text(), &ch.signature) => v,
                    _ => return self.reply(hello_id, &ServerHello::cert_wanted(&self.id.callsign)),
                }
            }
        };
        self.accept(from, hello_id, bytes, &ch, &v, now)
    }

    // [@ANCHOR: quac_peer_server_accept]
    fn accept(
        &mut self,
        from: Addr,
        hello_id: &[u8],
        bytes: &[u8],
        ch: &ClientHello,
        v: &Verified,
        now: u64,
    ) -> Vec<Vec<u8>> {
        let hash = sha256(bytes);
        let time = if self.has_clock {
            u32::try_from(now).unwrap_or(0)
        } else {
            0
        };
        let refuse = |me: &Server, why: &str| {
            let mut sh = ServerHello {
                callsign: me.id.callsign.clone(),
                result: Result_::Refused,
                key_share: None,
                time,
                cert: CertRef::Full(me.id.chain.clone()),
                reason: why.into(),
                signature: [0; 64],
            };
            sh.signature = sign(&me.id.key, &sh.signing_text(&hash));
            me.reply(hello_id, &sh)
        };
        if v.callsign != ch.callsign {
            return refuse(self, "callsign");
        }
        if !self.names.contains(&ch.server_name) {
            return refuse(self, "server name");
        }
        if !valid_share(&ch.key_share) {
            return Vec::new();
        }
        // section 5: when a request in a hello may be acted on
        let fresh_clock = self.has_clock
            && ch.time != 0
            && u64::from(ch.time).abs_diff(now) <= TIME_WINDOW
            && now.saturating_sub(self.started) >= 2 * TIME_WINDOW;
        let acted = !ch.request.is_empty() && (is_idempotent(&ch.request) || fresh_clock);
        let ks = KeyShare::new();
        let Some(secret) = ks.shared(&ch.key_share) else {
            return Vec::new();
        };
        let mut sh = ServerHello {
            callsign: self.id.callsign.clone(),
            result: if ch.request.is_empty() || acted {
                Result_::Accepted
            } else {
                Result_::NotActed
            },
            key_share: Some(ks.public),
            time,
            cert: self.own_cert_for(ch.server_fp),
            reason: String::new(),
            signature: [0; 64],
        };
        sh.signature = sign(&self.id.key, &sh.signing_text(&hash));
        let shello = sh.encode();
        let mut salt_in = bytes.to_vec();
        salt_in.extend_from_slice(&shello);
        let prk = extract(&sha256(&salt_in), &secret);
        let (c2s, s2c) = derive(&prk, b"QUAC client to server", b"QUAC server to client");
        let cid = connection_id(&prk);
        let mut conn = ServerConn {
            chan: Channel::server(s2c, c2s, cid),
            path: Path::at(from),
            born: 0,
            confirmed: false,
            streams: HashMap::new(),
            ticket: None,
        };
        let mut flight = self.reply(hello_id, &sh);
        let mut frames = Vec::new();
        if let Some(t) = self.issue_ticket(&ch.callsign, v, &prk, now) {
            frames.push(t);
        }
        if acted {
            let mut resp = vec![2u8];
            resp.extend_from_slice(&(self.handler)(&ch.request));
            frames.push(Frame::Stream {
                id: 0,
                offset: 0,
                fin: true,
                data: resp,
            });
            frames.push(Frame::Turn(1));
        } else {
            frames.push(Frame::Turn(0));
        }
        flight.push(conn.chan.seal(&frames));
        self.seen.insert(
            ch.key_share,
            Seen {
                addr: from,
                conn: cid,
                at: now,
                flight: flight.clone(),
                resent: 0,
            },
        );
        self.add_conn(conn);
        flight
    }

    // [@ANCHOR: quac_server_issue_ticket]
    /// After a full handshake with result 0 or 1: the ticket frame, and the state kept for it (section 16.1). None when this server
    /// refuses resumption or its own chain does not verify. The ticket ends at the earliest of its lifetime and the expiry of either chain.
    fn issue_ticket(
        &mut self,
        callsign: &str,
        v: &Verified,
        prk: &[u8; 32],
        now: u64,
    ) -> Option<Frame> {
        if self.ticket_minutes == 0 || self.max_tickets == 0 {
            return None;
        }
        let mine = self.trust.verify(&self.id.chain, now).ok()?;
        let left = v
            .status
            .not_after
            .min(mine.status.not_after)
            .saturating_sub(now)
            / 60;
        let minutes =
            u16::try_from(left.min(u64::from(self.ticket_minutes.min(MAX_TICKET_MINUTES)))).ok()?;
        if minutes == 0 {
            return None;
        }
        self.tickets.retain(|_, t| t.end > now);
        if self.tickets.len() >= self.max_tickets {
            return None;
        }
        let id = random::<8>();
        let key = (callsign.to_string(), v.fp);
        let mine_list = self.per_client.entry(key.clone()).or_default();
        mine_list.retain(|x| self.tickets.contains_key(x));
        let drop_old = (mine_list.len() >= MAX_TICKETS_PER_CLIENT).then(|| mine_list.remove(0));
        mine_list.push(id);
        if let Some(old) = drop_old {
            self.tickets.remove(&old);
        }
        self.tickets.insert(
            id,
            TicketRec {
                rs: expand(prk, b"QUAC resumption secret"),
                callsign: callsign.to_string(),
                fp: v.fp,
                client: v.status.clone(),
                server: mine.status,
                end: now + u64::from(minutes) * 60,
                last_time: 0,
                addr: 0,
                flight: Vec::new(),
                resent: 0,
                confirmed: false,
            },
        );
        Some(Frame::Ticket { id, minutes })
    }

    // [@ANCHOR: quac_server_resume_hello]
    /// A resumed hello (section 16.3). Unknown ticket: result 1. Wrong tag, another callsign, an ended ticket or a chain no longer good:
    /// dropped, and the ticket removed when a chain is the reason. A request that is not idempotent is not accepted. A hello with a time
    /// inside the window and above the last one accepted is new and acted on; the same time from the same address brings the stored flight
    /// (at most 4 times, none once a packet with a correct tag arrived); anything else is answered with at most three times its size and
    /// never acted on.
    fn resume_hello(
        &mut self,
        from: Addr,
        hello_id: &[u8],
        bytes: &[u8],
        now: u64,
    ) -> Vec<Vec<u8>> {
        let Some(rh) = ResumeHello::decode(bytes) else {
            return Vec::new();
        };
        let Some(t) = self.tickets.get(&rh.ticket) else {
            let a = ResumeAnswer {
                callsign: self.id.callsign.clone(),
                resumed: false,
                nonce: [0; 8],
                tag: [0; 8],
            };
            return hello_packets(RESUME_ANSWER, hello_id, &[], &a.encode());
        };
        if t.callsign != rh.callsign {
            return Vec::new();
        }
        if now >= t.end
            || !self.trust.status_ok(&t.client, now)
            || !self.trust.status_ok(&t.server, now)
        {
            self.remove_ticket(&rh.ticket);
            return Vec::new();
        }
        let key = expand(&t.rs, b"QUAC resume hello");
        if !tags_equal(&tag8(&key, &[&rh.tag_text()]), &rh.tag) {
            return Vec::new();
        }
        if !rh.request.is_empty() && !is_idempotent(&rh.request) {
            return Vec::new();
        }
        let fresh = self.has_clock
            && rh.time != 0
            && u64::from(rh.time).abs_diff(now) <= TIME_WINDOW
            && rh.time > t.last_time;
        if !fresh {
            if rh.time != 0 && rh.time == t.last_time && from == t.addr {
                let Some(t) = self.tickets.get_mut(&rh.ticket) else {
                    return Vec::new();
                };
                if t.confirmed || t.resent >= MAX_RESENDS {
                    return Vec::new();
                }
                t.resent += 1;
                return t.flight.clone();
            }
            let flight = self.resumed_flight(from, hello_id, bytes, &rh, false);
            return fit_budget(&flight, 3 * bytes.len());
        }
        let flight = self.resumed_flight(from, hello_id, bytes, &rh, true);
        if let Some(t) = self.tickets.get_mut(&rh.ticket) {
            t.last_time = rh.time;
            t.addr = from;
            t.flight = flight.clone();
            t.resent = 0;
            t.confirmed = false;
        }
        flight
    }

    // [@ANCHOR: quac_peer_server_resumed_flight]
    /// The answer, the keys of the resumed connection (section 16.3) and, when `act` is set, the response to the request in the hello.
    fn resumed_flight(
        &mut self,
        from: Addr,
        hello_id: &[u8],
        bytes: &[u8],
        rh: &ResumeHello,
        act: bool,
    ) -> Vec<Vec<u8>> {
        let Some(rs) = self.tickets.get(&rh.ticket).map(|t| t.rs) else {
            return Vec::new();
        };
        let mut ans = ResumeAnswer {
            callsign: self.id.callsign.clone(),
            resumed: true,
            nonce: random::<8>(),
            tag: [0; 8],
        };
        ans.tag = tag8(
            &expand(&rs, b"QUAC resume answer"),
            &[&ans.tag_text(&sha256(bytes))],
        );
        let abytes = ans.encode();
        let mut salt_in = bytes.to_vec();
        salt_in.extend_from_slice(&abytes);
        let prk = extract(&sha256(&salt_in), &rs);
        let (c2s, s2c) = derive(
            &prk,
            b"QUAC resume client to server",
            b"QUAC resume server to client",
        );
        let mut conn = ServerConn {
            chan: Channel::server(s2c, c2s, connection_id(&prk)),
            path: Path::at(from),
            born: 0,
            confirmed: false,
            streams: HashMap::new(),
            ticket: Some(rh.ticket),
        };
        let mut flight = hello_packets(RESUME_ANSWER, hello_id, &[], &abytes);
        let frames = if act && !rh.request.is_empty() {
            let mut resp = vec![2u8];
            resp.extend_from_slice(&(self.handler)(&rh.request));
            vec![
                Frame::Stream {
                    id: 0,
                    offset: 0,
                    fin: true,
                    data: resp,
                },
                Frame::Turn(1),
            ]
        } else {
            vec![Frame::Turn(0)]
        };
        flight.push(conn.chan.seal(&frames));
        self.add_conn(conn);
        flight
    }

    // [@ANCHOR: quac_server_on_data]
    fn on_data(&mut self, from: Addr, packet: &[u8]) -> (Addr, Vec<Vec<u8>>) {
        let none = (from, Vec::new());
        let Some(cid) = packet.get(1..5).and_then(|b| <[u8; 4]>::try_from(b).ok()) else {
            return none;
        };
        let Some(conns) = self.conns.get_mut(&cid) else {
            return none;
        };
        for i in 0..conns.len() {
            match conns[i].chan.open(packet) {
                Err(Drop_::Silent) => continue,
                Err(Drop_::Fault) => {
                    conns.remove(i);
                    return none;
                }
                Ok((newest, frames)) => {
                    let conn = &mut conns[i];
                    conn.confirmed = true;
                    if let Some(t) = conn.ticket.and_then(|id| self.tickets.get_mut(&id)) {
                        t.confirmed = true;
                    }
                    conn.path.arrived(from, packet.len(), newest);
                    let mut out = Vec::new();
                    let mut asked = false;
                    for f in frames {
                        conn.path.frame(&f);
                        match f {
                            Frame::Turn(0) => asked = true,
                            Frame::Stream { id, fin, data, .. } => {
                                let buf = conn.streams.entry(id).or_default();
                                buf.extend_from_slice(&data);
                                if fin {
                                    let req = std::mem::take(buf);
                                    let mut resp = vec![2u8];
                                    resp.extend_from_slice(&(self.handler)(&req));
                                    out.push(Frame::Stream {
                                        id,
                                        offset: 0,
                                        fin: true,
                                        data: resp,
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                    let to = conn.path.addr.unwrap_or(from);
                    // the path frames travel with what there is to say; alone only when the client asked for an answer
                    if out.is_empty()
                        && conn.path.held.is_empty()
                        && !(asked && conn.path.answer.is_some())
                    {
                        return (to, Vec::new());
                    }
                    let p = conn.path.seal(&mut conn.chan, out, 1);
                    return (to, p.into_iter().collect());
                }
            }
        }
        none
    }
}

/// What a client does with a packet.
pub enum Event {
    /// Dropped, or part of a hello that is not complete: keep waiting.
    Nothing,
    /// Send these packets: a larger hello after "certificate wanted", or the hello of section 4.1 after "ticket unknown".
    Resend(Vec<Vec<u8>>),
    /// The server hello checked; the connection is open.
    Established(Box<ClientConn>),
    /// The server refused, with its reason.
    Refused(String),
}

struct Sent {
    id: [u8; 4],
    bytes: Vec<u8>,
    parts: Reassembly,
    /// The bytes of request this hello carries.
    req_len: usize,
    /// Whether it is a resumed hello.
    resumed: bool,
}

/// What a resumed hello was made from, kept to check its answer.
struct ResumeUse {
    rs: [u8; 32],
    server_callsign: String,
    server_status: ChainStatus,
}

/// What the client keeps for one ticket (section 16.1 point 3).
struct ClientTicket {
    id: [u8; 8],
    rs: [u8; 32],
    server_callsign: String,
    server_status: ChainStatus,
    end: u64,
    last_time: u32,
}

/// A hello sent and not yet answered. It keeps every hello sent for the one request, so the answer to either is taken
/// (section 4.2: the client keeps the state of its first hello until one of the two is answered).
pub struct Pending {
    key: KeyShare,
    time: u32,
    server: String,
    request: Vec<u8>,
    server_fp: Option<[u8; 8]>,
    own_fp_form: bool,
    sent: Vec<Sent>,
    resume: Option<ResumeUse>,
}

impl Pending {
    /// The bytes of request carried by the hello sent last.
    pub fn last_request_len(&self) -> usize {
        self.sent.last().map_or(0, |s| s.req_len)
    }
}

/// The client side of an open connection.
pub struct ClientConn {
    chan: Channel,
    path: Path,
    /// The callsign in the server's certificate.
    pub server_callsign: String,
    /// The result of the server hello.
    pub result: Result_,
    next_stream: u64,
    responses: HashMap<u64, Vec<u8>>,
    server: String,
    /// The resumption secret of a full handshake; none on a resumed connection, which issues no ticket.
    rs: Option<[u8; 32]>,
    server_status: ChainStatus,
    issued: Option<([u8; 8], u16)>,
    /// Whether this connection was opened by a resumed hello.
    pub resumed: bool,
}

impl ClientConn {
    // [@ANCHOR: quac_client_conn_send_request]
    /// A packet that carries `request` on a new stream; returns the stream number and the packet. The packet is empty when the server's
    /// address is new and not yet proven and not even a challenge may be sent; the request then waits.
    pub fn send_request(&mut self, request: &[u8]) -> (u64, Vec<u8>) {
        let id = self.next_stream;
        self.next_stream += 4;
        (id, self.send_stream(id, 0, true, request))
    }

    // [@ANCHOR: quac_client_conn_send_stream]
    /// A packet with a part of the stream `id`, for a request larger than one packet; as [`ClientConn::send_request`] otherwise.
    pub fn send_stream(&mut self, id: u64, offset: u64, fin: bool, data: &[u8]) -> Vec<u8> {
        let f = Frame::Stream {
            id,
            offset,
            fin,
            data: data.to_vec(),
        };
        self.path
            .seal(&mut self.chan, vec![f], 0)
            .unwrap_or_default()
    }

    // [@ANCHOR: quac_client_conn_ping]
    /// A packet with nothing but `PING`, to send at once when this end learns that its own address has changed (section 7.6).
    pub fn ping(&mut self) -> Vec<u8> {
        self.path
            .seal(&mut self.chan, vec![Frame::Ping], 0)
            .unwrap_or_default()
    }

    /// The address the server's newest packet came from, where packets to it go.
    pub fn peer(&self) -> Option<Addr> {
        self.path.addr
    }

    // [@ANCHOR: quac_client_conn_on_data]
    /// A data packet from the server at `from`; returns the packet to send back, if any, to [`ClientConn::peer`]. A response begins with
    /// its class byte, which is not kept; a packet that fails its check is dropped.
    pub fn on_data(&mut self, from: Addr, packet: &[u8]) -> Result<Option<Vec<u8>>, Drop_> {
        let (newest, frames) = self.chan.open(packet)?;
        self.path.arrived(from, packet.len(), newest);
        let mut asked = false;
        for f in frames {
            self.path.frame(&f);
            match f {
                Frame::Turn(0) => asked = true,
                Frame::Stream { id, data, .. } => self
                    .responses
                    .entry(id)
                    .or_default()
                    .extend_from_slice(&data),
                Frame::Ticket { id, minutes } if self.rs.is_some() => {
                    self.issued = Some((id, minutes))
                }
                _ => {}
            }
        }
        if (asked && self.path.answer.is_some()) || self.path.released() {
            let turn = u8::from(self.path.held.is_empty());
            return Ok(self.path.seal(&mut self.chan, Vec::new(), turn));
        }
        Ok(None)
    }

    /// The response on `stream` without its class byte.
    pub fn response(&self, stream: u64) -> Option<&[u8]> {
        self.responses
            .get(&stream)
            .and_then(|r| r.split_first())
            .map(|(_, b)| b)
    }
}

/// A client of one station.
pub struct Client {
    id: Identity,
    trust: Trust,
    /// Whether this client has a clock it trusts; without one its hello carries time zero.
    pub has_clock: bool,
    cache: CertCache,
    /// Server name to the callsign and short fingerprint of the certificate it answered with.
    servers: HashMap<String, (String, [u8; 8])>,
    /// Servers that have held this client's certificate since a verified connection.
    holds_mine: HashSet<String>,
    /// Server name to the ticket of its last full handshake.
    tickets: HashMap<String, ClientTicket>,
}

impl Client {
    /// A client of the station `id`.
    pub fn new(id: Identity, trust: Trust) -> Client {
        Client {
            id,
            trust,
            has_clock: true,
            cache: CertCache::new(10_000),
            servers: HashMap::new(),
            holds_mine: HashSet::new(),
            tickets: HashMap::new(),
        }
    }

    /// The certificate cache of section 15.
    pub fn cache_mut(&mut self) -> &mut CertCache {
        &mut self.cache
    }

    /// The trust store, to add revocation lists.
    pub fn trust_mut(&mut self) -> &mut Trust {
        &mut self.trust
    }

    // [@ANCHOR: quac_client_add_crl]
    /// Take in a revocation list and remove the cache entries it names, at once (section 15 point 3). Returns whether the list was taken.
    pub fn add_crl_pem(&mut self, pem: &[u8], now: u64) -> bool {
        let taken = self.trust.add_crl_pem(pem);
        if taken {
            self.cache.purge(&self.trust, now);
            let trust = &self.trust;
            self.tickets
                .retain(|_, t| trust.status_ok(&t.server_status, now));
        }
        taken
    }

    /// How many tickets are held.
    pub fn ticket_count(&self) -> usize {
        self.tickets.len()
    }

    /// When the ticket for `server` ends (Unix seconds), if one is held.
    pub fn ticket_end(&self, server: &str) -> Option<u64> {
        self.tickets.get(server).map(|t| t.end)
    }

    // [@ANCHOR: quac_peer_client_resume_hello_for_test]
    /// A resumed hello for `server` with any callsign, time and request, correctly tagged. Only for tests of the server's rules: it
    /// stands for a hello that this client never sends itself (a non-idempotent request, a time that does not rise); production code
    /// never calls it.
    #[doc(hidden)]
    pub fn resume_hello_for_test(
        &self,
        server: &str,
        callsign: &str,
        time: u32,
        request: &[u8],
    ) -> Option<Vec<Vec<u8>>> {
        let t = self.tickets.get(server)?;
        let mut rh = ResumeHello {
            callsign: callsign.into(),
            ticket: t.id,
            time,
            manifest_hint: None,
            request: request.to_vec(),
            tag: [0; 8],
        };
        rh.tag = tag8(&expand(&t.rs, b"QUAC resume hello"), &[&rh.tag_text()]);
        Some(hello_packets(
            RESUME_HELLO,
            &[],
            &random::<4>(),
            &rh.encode(),
        ))
    }

    // [@ANCHOR: quac_client_keep_ticket]
    /// Keep the ticket a full handshake issued (section 16.1): it ends at the earliest of its lifetime and the expiry of either chain.
    /// A resumed connection issued none.
    pub fn keep_ticket(&mut self, conn: &ClientConn, now: u64) {
        let (Some(rs), Some((id, minutes))) = (conn.rs, conn.issued) else {
            return;
        };
        let Ok(mine) = self.trust.verify(&self.id.chain, now) else {
            return;
        };
        let end = (now + u64::from(minutes) * 60)
            .min(mine.status.not_after)
            .min(conn.server_status.not_after);
        self.tickets.insert(
            conn.server.clone(),
            ClientTicket {
                id,
                rs,
                server_callsign: conn.server_callsign.clone(),
                server_status: conn.server_status.clone(),
                end,
                last_time: 0,
            },
        );
    }

    // [@ANCHOR: quac_peer_client_emit]
    /// Sign and cut one hello for `p`, in the large form when `full` is set, and remember it.
    fn emit(&self, p: &mut Pending, full: bool) -> Vec<Vec<u8>> {
        let my_fp = self.id.chain.first().map(|c| short_fp(c)).unwrap_or([0; 8]);
        let mut hello = ClientHello {
            callsign: self.id.callsign.clone(),
            cert: if full {
                CertRef::Full(self.id.chain.clone())
            } else {
                CertRef::Fp(my_fp)
            },
            key_share: p.key.public,
            time: p.time,
            server_name: p.server.clone(),
            server_fp: p.server_fp,
            manifest_hint: None,
            request: p.request.clone(),
            signature: [0; 64],
        };
        hello.signature = sign(&self.id.key, &hello.signing_text());
        p.own_fp_form = !full;
        let s = Sent {
            id: random::<4>(),
            bytes: hello.encode(),
            parts: Reassembly::default(),
            req_len: hello.request.len(),
            resumed: false,
        };
        let packets = hello_packets(CLIENT_HELLO, &[], &s.id, &s.bytes);
        p.sent.push(s);
        packets
    }

    // [@ANCHOR: quac_client_open]
    /// The first hello to `server` carrying `request`, and the packets to send. The key share is new for this hello. The hello names this
    /// client's certificate by its fingerprint when the server has held it since a verified connection, and names the server's certificate
    /// when it is cached and still good (section 15 point 7); otherwise it carries the whole certificate.
    pub fn open(&mut self, server: &str, request: &[u8], now: u64) -> (Pending, Vec<Vec<u8>>) {
        let known = self.servers.get(server).cloned();
        let server_fp = known
            .and_then(|(call, fp)| self.cache.lookup(&self.trust, &call, &fp, now).map(|_| fp));
        let mut p = Pending {
            key: KeyShare::new(),
            time: if self.has_clock {
                u32::try_from(now).unwrap_or(0)
            } else {
                0
            },
            server: server.into(),
            request: request.to_vec(),
            server_fp,
            own_fp_form: false,
            sent: Vec::new(),
            resume: None,
        };
        if let Some(packets) = self.emit_resume(&mut p, now) {
            return (p, packets);
        }
        let full = !self.holds_mine.contains(server);
        let packets = self.emit(&mut p, full);
        (p, packets)
    }

    // [@ANCHOR: quac_client_emit_resume]
    /// The resumed hello for `p` when a ticket for its server is held and still good at `now`: not past its end, and the server's chain
    /// not expired or revoked at the client's time (section 16.2). A request that is not idempotent stays out of the hello. The time is
    /// larger than that of the last hello for the ticket, or zero without a clock.
    fn emit_resume(&mut self, p: &mut Pending, now: u64) -> Option<Vec<Vec<u8>>> {
        let t = self.tickets.get_mut(&p.server)?;
        if now >= t.end || !self.trust.status_ok(&t.server_status, now) {
            self.tickets.remove(&p.server);
            return None;
        }
        let now32 = u32::try_from(now).unwrap_or(0);
        let time = if self.has_clock && now32 > t.last_time {
            now32
        } else {
            0
        };
        if time != 0 {
            t.last_time = time;
        }
        let mut rh = ResumeHello {
            callsign: self.id.callsign.clone(),
            ticket: t.id,
            time,
            manifest_hint: None,
            request: if is_idempotent(&p.request) {
                p.request.clone()
            } else {
                Vec::new()
            },
            tag: [0; 8],
        };
        rh.tag = tag8(&expand(&t.rs, b"QUAC resume hello"), &[&rh.tag_text()]);
        p.resume = Some(ResumeUse {
            rs: t.rs,
            server_callsign: t.server_callsign.clone(),
            server_status: t.server_status.clone(),
        });
        let s = Sent {
            id: random::<4>(),
            bytes: rh.encode(),
            parts: Reassembly::default(),
            req_len: rh.request.len(),
            resumed: true,
        };
        let packets = hello_packets(RESUME_HELLO, &[], &s.id, &s.bytes);
        p.sent.push(s);
        Some(packets)
    }

    // [@ANCHOR: quac_client_on_packet]
    /// One UDP payload from the server at the client's time `now`. A server hello that fails any check is dropped (section 4.2). An
    /// unsigned "certificate wanted" answer to a hello that named this client's certificate by its fingerprint brings the same hello again
    /// with the whole certificate (key share, time and request unchanged, hello identifier new, signed again).
    pub fn on_packet(&mut self, p: &mut Pending, packet: &[u8], now: u64) -> Event {
        let Some(part) = parse_hello_part(packet) else {
            return Event::Nothing;
        };
        if part.ty != SERVER_HELLO && part.ty != RESUME_ANSWER {
            return Event::Nothing;
        }
        let Some(i) = p
            .sent
            .iter()
            .position(|s| s.id[..] == *part.dst && s.resumed == (part.ty == RESUME_ANSWER))
        else {
            return Event::Nothing;
        };
        let Some(bytes) = p.sent[i].parts.add(&part) else {
            return Event::Nothing;
        };
        if part.ty == RESUME_ANSWER {
            return self.on_resume_answer(p, i, &bytes, now);
        }
        let Some(sh) = ServerHello::decode(&bytes) else {
            return Event::Nothing;
        };
        if sh.result == Result_::CertWanted {
            if !p.own_fp_form {
                return Event::Nothing;
            }
            self.holds_mine.remove(&p.server);
            return Event::Resend(self.emit(p, true));
        }
        let v = match &sh.cert {
            CertRef::Full(chain) => match self.trust.verify(chain, now) {
                Ok(v) => v,
                Err(_) => return Event::Nothing,
            },
            // the server answers with a fingerprint only when this client named it
            CertRef::Fp(fp) if p.server_fp == Some(*fp) => {
                match self.cache.lookup(&self.trust, &sh.callsign, fp, now) {
                    Some(v) => v,
                    None => return Event::Nothing,
                }
            }
            CertRef::Fp(_) => return Event::Nothing,
        };
        if v.callsign != sh.callsign
            || !verify(
                &v.key,
                &sh.signing_text(&sha256(&p.sent[i].bytes)),
                &sh.signature,
            )
        {
            return Event::Nothing;
        }
        if let CertRef::Full(chain) = &sh.cert {
            self.cache.store_verified(chain, &v);
        }
        if sh.result == Result_::Refused {
            return Event::Refused(sh.reason);
        }
        let Some(share) = sh.key_share.filter(valid_share) else {
            return Event::Nothing;
        };
        let Some(secret) = p.key.shared(&share) else {
            return Event::Nothing;
        };
        let mut salt_in = p.sent[i].bytes.clone();
        salt_in.extend_from_slice(&bytes);
        let prk = extract(&sha256(&salt_in), &secret);
        let (c2s, s2c) = derive(&prk, b"QUAC client to server", b"QUAC server to client");
        self.servers
            .insert(p.server.clone(), (v.callsign.clone(), v.fp));
        self.holds_mine.insert(p.server.clone());
        Event::Established(Box::new(ClientConn {
            chan: Channel::client(c2s, s2c, connection_id(&prk)),
            path: Path::default(),
            server_callsign: v.callsign,
            result: sh.result,
            next_stream: 4,
            responses: HashMap::new(),
            server: p.server.clone(),
            rs: Some(expand(&prk, b"QUAC resumption secret")),
            server_status: v.status,
            issued: None,
            resumed: false,
        }))
    }

    // [@ANCHOR: quac_client_on_resume_answer]
    /// The answer to a resumed hello. Result 1 (unsigned, so it may be forged) brings the hello of section 4.1 at once, in the cache form
    /// when the certificates are cached. Result 0 is taken only with a correct tag from the holder of the resumption secret, naming the
    /// ticket's server, with the server's chain still good at the client's time.
    fn on_resume_answer(&mut self, p: &mut Pending, i: usize, bytes: &[u8], now: u64) -> Event {
        let Some(ans) = ResumeAnswer::decode(bytes) else {
            return Event::Nothing;
        };
        if !ans.resumed {
            return Event::Resend(self.emit(p, !self.holds_mine.contains(&p.server)));
        }
        let Some(u) = p.resume.as_ref() else {
            return Event::Nothing;
        };
        let want = tag8(
            &expand(&u.rs, b"QUAC resume answer"),
            &[&ans.tag_text(&sha256(&p.sent[i].bytes))],
        );
        if !tags_equal(&want, &ans.tag)
            || ans.callsign != u.server_callsign
            || !self.trust.status_ok(&u.server_status, now)
        {
            return Event::Nothing;
        }
        let mut salt_in = p.sent[i].bytes.clone();
        salt_in.extend_from_slice(bytes);
        let prk = extract(&sha256(&salt_in), &u.rs);
        let (c2s, s2c) = derive(
            &prk,
            b"QUAC resume client to server",
            b"QUAC resume server to client",
        );
        Event::Established(Box::new(ClientConn {
            chan: Channel::client(c2s, s2c, connection_id(&prk)),
            path: Path::default(),
            server_callsign: u.server_callsign.clone(),
            result: Result_::Accepted,
            next_stream: if p.sent[i].req_len == 0 { 0 } else { 4 },
            responses: HashMap::new(),
            server: p.server.clone(),
            rs: None,
            server_status: u.server_status.clone(),
            issued: None,
            resumed: true,
        }))
    }
}
