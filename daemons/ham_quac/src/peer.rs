//! The two ends of an exchange: the server that answers hellos and the client that sends them (HAM-0029 sections 4 to 6).
//! A packet goes in, the packets to send come out; there is no socket here, so the same code runs on the simulated band and on a real one.

use crate::cache::CertCache;
use crate::crypto::{
    expand, extract, random, sha256, sign, tag8, tags_equal, valid_share, verify, KeyShare,
};
use crate::files::{FileService, Upload, FILE_PATH};
use crate::recovery::{backoff_ms, quiet_ms, Flow, Path, DEFAULT_BPS};
pub use crate::recovery::{Addr, PATH_LIMIT};
use crate::session::{
    ClientSession, Grant, Open, Program, Refusal, ServerSession, SessionEvent, SessionHost,
    MAX_SESSIONS, PREFIX,
};
use crate::trust::{short_fp, ChainStatus, Trust, Verified};
use crate::wire::{
    hello_packets, parse_hello_part, CertRef, Channel, ClientHello, Drop_, Frame, Reassembly,
    Result_, ResumeAnswer, ResumeHello, ServerHello, CLIENT_HELLO, DATA_TO_SERVER, MAX_PACKET,
    RESUME_ANSWER, RESUME_HELLO, SERVER_HELLO,
};
use p256::ecdsa::SigningKey;
use std::collections::{BTreeMap, HashMap, HashSet};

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

// [@ANCHOR: ham_quac_handler]
/// What answers a request: the bytes of the request in, the bytes of the response out.
pub type Handler = Box<dyn FnMut(&[u8]) -> Vec<u8>>;

// [@ANCHOR: ham_quac_caller_handler]
type CallerHandler = Box<dyn FnMut(&str, &[u8]) -> Vec<u8>>;

// [@ANCHOR: ham_quac_identity]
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

// [@ANCHOR: ham_quac_seen_hello]
struct Seen {
    addr: Addr,
    /// The identifier of the connection this hello made.
    conn: [u8; 4],
    at: u64,
    flight: Vec<Vec<u8>>,
    resent: u8,
}

// [@ANCHOR: ham_quac_server_conn]
struct ServerConn {
    flow: Flow,
    /// The order of creation, for the limit of connections for one address.
    born: u64,
    confirmed: bool,
    /// The ticket whose resumed hello made this connection.
    ticket: Option<[u8; 8]>,
    /// The verified callsign and certificate status of the client.
    caller: (String, ChainStatus),
    sessions: BTreeMap<u64, ServerSession>,
    uploads: BTreeMap<u64, Upload>,
}

impl ServerConn {
    // [@ANCHOR: quac_server_conn_pump]
    /// Take what the programs have to say when nothing else waits to be sent; true when something new was queued.
    fn pump(&mut self) -> bool {
        if self.flow.pending() {
            return false;
        }
        for (id, s) in &mut self.sessions {
            s.pump(&mut self.flow, *id);
        }
        self.flow.session = self.sessions.values().any(ServerSession::running);
        self.flow.pending()
    }
}

// [@ANCHOR: ham_quac_ticket_record]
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

// [@ANCHOR: quac_start_program]
/// Authorization of section 17: nothing is started that the verified callsign was not granted.
fn start_program(
    grants: Option<&Vec<Grant>>,
    host: &mut Option<Box<dyn SessionHost>>,
    caller: &str,
    running: usize,
    open: &Open,
) -> Result<Box<dyn Program>, (Refusal, String)> {
    if !grants.is_some_and(|g| g.iter().any(|g| g.allows(&open.kind))) {
        return Err((Refusal::NotAuthorized, "not authorized".into()));
    }
    if running >= MAX_SESSIONS {
        return Err((Refusal::Busy, "too many sessions".into()));
    }
    let Some(host) = host else {
        return Err((Refusal::Failed, "no session host".into()));
    };
    host.open(caller, open).map_err(|e| (Refusal::Failed, e))
}

// [@ANCHOR: ham_quac_server]
/// A server of one station.
pub struct Server {
    id: Identity,
    trust: Trust,
    names: Vec<String>,
    handler: CallerHandler,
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
    /// The speed of the link in bits per second, which sets the timers and the flights of section 7.3.
    pub link_bps: u32,
    /// What each callsign may start in a text session; empty, so nothing.
    grants: HashMap<String, Vec<Grant>>,
    host: Option<Box<dyn SessionHost>>,
    files: Option<FileService>,
}

impl Server {
    /// A server that serves `names`, started at `now`, and answers each request with `handler`.
    pub fn new(
        id: Identity,
        trust: Trust,
        names: &[&str],
        now: u64,
        mut handler: impl FnMut(&[u8]) -> Vec<u8> + 'static,
    ) -> Server {
        Server {
            id,
            trust,
            names: names.iter().map(|s| (*s).to_string()).collect(),
            handler: Box::new(move |_, request| handler(request)),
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
            link_bps: DEFAULT_BPS,
            grants: HashMap::new(),
            host: None,
            files: None,
        }
    }

    // [@ANCHOR: quac_server_set_handler]
    /// Answer each request with `handler`, which is also given the verified callsign of the client, in place of the handler of
    /// [`Server::new`].
    pub fn set_handler(&mut self, handler: impl FnMut(&str, &[u8]) -> Vec<u8> + 'static) {
        self.handler = Box::new(handler);
    }

    /// Serve files (section 18) for the callsigns that `files` grants.
    pub fn set_file_service(&mut self, files: FileService) {
        self.files = Some(files);
    }

    /// The bytes held of request streams not yet complete or not yet in order, on all connections.
    pub fn buffered(&self) -> usize {
        self.conns
            .values()
            .flatten()
            .map(|c| c.flow.buffered())
            .sum()
    }

    /// What starts the programs of text sessions.
    pub fn set_session_host(&mut self, host: impl SessionHost + 'static) {
        self.host = Some(Box::new(host));
    }

    /// Let `callsign`, as its certificate has it, start what `grant` names.
    pub fn allow(&mut self, callsign: &str, grant: Grant) {
        self.grants.entry(callsign.into()).or_default().push(grant);
    }

    // [@ANCHOR: quac_server_revoke]
    /// Take every grant from `callsign` and end its sessions and connections.
    pub fn revoke(&mut self, callsign: &str) {
        self.grants.remove(callsign);
        if let Some(f) = self.files.as_mut() {
            f.revoke(callsign);
        }
        self.conns.retain(|_, v| {
            v.retain(|c| c.caller.0 != callsign);
            !v.is_empty()
        });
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
            .filter(|c| c.flow.path.addr == Some(from))
            .count()
    }

    // [@ANCHOR: quac_server_add_conn]
    /// Keep a new connection, dropping the oldest of its address when that address holds [`MAX_CONNS_PER_ADDR`].
    fn add_conn(&mut self, mut conn: ServerConn) {
        let from = conn.flow.path.addr;
        let same = || {
            self.conns
                .values()
                .flatten()
                .filter(|c| c.flow.path.addr == from)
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
        self.conns
            .entry(conn.flow.chan.id())
            .or_default()
            .push(conn);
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
            let trust = &self.trust;
            self.conns.retain(|_, v| {
                v.retain(|c| trust.status_ok(&c.caller.1, now));
                !v.is_empty()
            });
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
        // a session start never rides in a hello, which can be replayed (section 17)
        let acted = !ch.request.is_empty()
            && !ch.request.starts_with(&PREFIX)
            && (is_idempotent(&ch.request) || fresh_clock);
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
        let chan = Channel::server(s2c, c2s, cid);
        let mut flow = Flow::new(chan, Path::at(from), self.link_bps, true);
        if let Some(t) = self.issue_ticket(&ch.callsign, v, &prk, now) {
            flow.push(t);
        }
        let mut turn = Some(0);
        if acted {
            flow.push(self.respond(&ch.callsign, 0, &ch.request));
            turn = None;
        }
        let hello = self.reply(hello_id, &sh);
        let caller = (ch.callsign.clone(), v.status.clone());
        let flight = self.first_flight(flow, hello, None, turn, caller);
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
        let Some((rs, caller)) = self
            .tickets
            .get(&rh.ticket)
            .map(|t| (t.rs, (t.callsign.clone(), t.client.clone())))
        else {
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
        let chan = Channel::server(s2c, c2s, connection_id(&prk));
        let mut flow = Flow::new(chan, Path::at(from), self.link_bps, true);
        let mut turn = Some(0);
        if act && !rh.request.is_empty() {
            flow.push(self.respond(&caller.0, 0, &rh.request));
            turn = None;
        }
        let hello = hello_packets(RESUME_ANSWER, hello_id, &[], &abytes);
        self.first_flight(flow, hello, Some(rh.ticket), turn, caller)
    }

    // [@ANCHOR: quac_server_respond]
    /// The response to `request` on the stream `id`, after its class byte.
    fn respond(&mut self, caller: &str, id: u64, request: &[u8]) -> Frame {
        let mut data = vec![2u8];
        let file = request.split(|b| *b == b' ').nth(1).is_some_and(|p| {
            p.starts_with(FILE_PATH.as_bytes()) && p.get(FILE_PATH.len()) == Some(&b'/')
        });
        match &self.files {
            Some(f) if file => data.extend(f.answer(caller, request)),
            _ => data.extend_from_slice(&(self.handler)(caller, request)),
        }
        Frame::Stream {
            id,
            offset: 0,
            fin: true,
            data,
        }
    }

    // [@ANCHOR: quac_server_first_flight]
    /// The hello packets and, within the same flight limit (section 7.3), the first data of a new connection, which is kept. The
    /// flight always has one data packet, since only a data packet can carry `TURN`.
    fn first_flight(
        &mut self,
        mut flow: Flow,
        mut flight: Vec<Vec<u8>>,
        ticket: Option<[u8; 8]>,
        turn: Option<u8>,
        caller: (String, ChainStatus),
    ) -> Vec<Vec<u8>> {
        flow.callsign = self.id.callsign.clone();
        let used: usize = flight.iter().map(Vec::len).sum();
        let packets = flow.window().saturating_sub(flight.len()).max(1);
        let bytes = (flow.window() * MAX_PACKET).saturating_sub(used);
        flight.extend(flow.build(packets, bytes, turn));
        self.add_conn(ServerConn {
            flow,
            born: 0,
            confirmed: false,
            ticket,
            caller,
            sessions: BTreeMap::new(),
            uploads: BTreeMap::new(),
        });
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
            match conns[i].flow.receive(from, packet) {
                Err(Drop_::Silent) => continue,
                Err(Drop_::Fault) => {
                    conns.remove(i);
                    return none;
                }
                Ok(mut got) => {
                    conns[i].confirmed = true;
                    if let Some(t) = conns[i].ticket.and_then(|id| self.tickets.get_mut(&id)) {
                        t.confirmed = true;
                    }
                    let requests = std::mem::take(&mut got.streams);
                    let caller = conns[i].caller.0.clone();
                    let responses: Vec<Frame> = requests
                        .into_iter()
                        .map(|(id, req)| self.respond(&caller, id, &req))
                        .collect();
                    let Some(conn) = self.conns.get_mut(&cid).and_then(|v| v.get_mut(i)) else {
                        return none;
                    };
                    let turn = got.turn.is_some();
                    for (id, bytes, fin) in std::mem::take(&mut got.live) {
                        if conn.flow.uploads.contains(&id) {
                            let up = conn.uploads.entry(id).or_default();
                            let answer = match &self.files {
                                Some(f) => f.feed(&conn.caller.0, up, &bytes, fin),
                                None => Some(b"HTTP/1.1 404\r\n\r\n".to_vec()),
                            };
                            if let Some(answer) = answer {
                                conn.uploads.remove(&id);
                                conn.flow.close_inbound(id);
                                let mut data = vec![2u8];
                                data.extend(answer);
                                conn.flow.push(Frame::Stream {
                                    id,
                                    offset: 0,
                                    fin: true,
                                    data,
                                });
                            }
                            continue;
                        }
                        let running = conn.sessions.values().filter(|s| s.running()).count();
                        let (grants, host) = (self.grants.get(&conn.caller.0), &mut self.host);
                        let caller = &conn.caller.0;
                        let mut start =
                            |open: &Open| start_program(grants, host, caller, running, open);
                        conn.sessions
                            .entry(id)
                            .or_insert_with(ServerSession::new)
                            .input(&mut conn.flow, id, &bytes, fin, &mut start);
                    }
                    conn.flow.session = conn.sessions.values().any(ServerSession::running);
                    if turn {
                        conn.pump();
                    }
                    for f in responses {
                        conn.flow.push(f);
                    }
                    let to = conn.flow.path.addr.unwrap_or(from);
                    return (to, conn.flow.answer(&got));
                }
            }
        }
        none
    }

    // [@ANCHOR: quac_server_poll]
    /// The timers of section 7.3 for every connection at `now` in milliseconds: the flights to send and where. To be called after the
    /// server's packets have left the air and when [`Server::deadline`] comes. Connections past the idle timeout are dropped.
    pub fn poll(&mut self, now: u64) -> Vec<(Addr, Vec<Vec<u8>>)> {
        let mut out = Vec::new();
        self.conns.retain(|_, v| {
            v.retain_mut(|c| {
                let mut flight = c.flow.poll(now);
                if flight.is_empty() && !c.flow.dead() && c.flow.ready() && c.pump() {
                    flight = c.flow.offer();
                }
                if let (false, Some(to)) = (flight.is_empty(), c.flow.path.addr) {
                    out.push((to, flight));
                }
                !c.flow.dead()
            });
            !v.is_empty()
        });
        out
    }

    // [@ANCHOR: quac_server_carrier]
    /// As [`ClientConn::carrier`], for every connection: a radio's transmissions are all on one channel.
    pub fn carrier(&mut self) {
        for c in self.conns.values_mut().flatten() {
            c.flow.carrier();
        }
    }

    /// When [`Server::poll`] next has something to do, in milliseconds.
    pub fn deadline(&self) -> Option<u64> {
        self.conns
            .values()
            .flatten()
            .filter_map(|c| c.flow.deadline())
            .min()
    }

    // [@ANCHOR: quac_server_moved]
    /// The server's own address has changed: a `PING` for every connection, to send at once (section 7.6). It says "answer me", so
    /// that each client answers and the server's new address carries the connection on.
    pub fn moved(&mut self) -> Vec<(Addr, Vec<Vec<u8>>)> {
        self.conns
            .values_mut()
            .flatten()
            .filter_map(|c| {
                let to = c.flow.path.addr?;
                Some((to, c.flow.moved()))
            })
            .collect()
    }
}

// [@ANCHOR: ham_quac_client_event]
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

// [@ANCHOR: ham_quac_sent_hello]
struct Sent {
    id: [u8; 4],
    bytes: Vec<u8>,
    parts: Reassembly,
    /// The bytes of request this hello carries.
    req_len: usize,
    /// Whether it is a resumed hello.
    resumed: bool,
    /// The packets as sent, to send again when nothing answers.
    packets: Vec<Vec<u8>>,
}

// [@ANCHOR: ham_quac_resume_use]
/// What a resumed hello was made from, kept to check its answer.
struct ResumeUse {
    rs: [u8; 32],
    server_callsign: String,
    server_status: ChainStatus,
}

// [@ANCHOR: ham_quac_client_ticket]
/// What the client keeps for one ticket (section 16.1 point 3).
struct ClientTicket {
    id: [u8; 8],
    rs: [u8; 32],
    server_callsign: String,
    server_status: ChainStatus,
    end: u64,
    last_time: u32,
}

// [@ANCHOR: ham_quac_pending_hello]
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
    bps: u32,
    deadline: Option<u64>,
    resends: u8,
}

impl Pending {
    /// The bytes of request carried by the hello sent last.
    pub fn last_request_len(&self) -> usize {
        self.sent.last().map_or(0, |s| s.req_len)
    }

    // [@ANCHOR: quac_pending_poll]
    /// The hello timer of section 7.3 rule 2 at `now` in milliseconds: the same hello again, whole, after the quiet time, then after
    /// twice as long, at most [`MAX_RESENDS`] times (the server sends its stored flight no more often).
    pub fn poll(&mut self, now: u64) -> Option<Vec<Vec<u8>>> {
        let wait = backoff_ms(quiet_ms(self.bps), u32::from(self.resends), self.bps);
        match self.deadline {
            None => {
                self.deadline = Some(now + wait);
                None
            }
            Some(d) if now >= d && self.resends < MAX_RESENDS => {
                self.resends += 1;
                self.deadline = None;
                self.sent.last().map(|s| s.packets.clone())
            }
            Some(_) => None,
        }
    }

    // [@ANCHOR: quac_pending_carrier]
    /// The link carried a transmission to this end: the hello timer starts again after it (section 7.3).
    pub fn carrier(&mut self) {
        self.deadline = None;
    }

    /// When [`Pending::poll`] next has something to do; none once the hello has been sent the last time.
    pub fn deadline(&self) -> Option<u64> {
        self.deadline.filter(|_| self.resends < MAX_RESENDS)
    }
}

// [@ANCHOR: ham_quac_client_conn]
/// The client side of an open connection.
pub struct ClientConn {
    flow: Flow,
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
    sessions: BTreeMap<u64, ClientSession>,
}

impl ClientConn {
    // [@ANCHOR: quac_client_conn_send_request]
    /// The packets that carry `request` on a new stream; returns the stream number and the flight. When the server's address is new
    /// and not yet proven, what does not fit waits.
    pub fn send_request(&mut self, request: &[u8]) -> (u64, Vec<Vec<u8>>) {
        let id = self.next_stream;
        self.next_stream += 4;
        (id, self.send_stream(id, 0, true, request))
    }

    // [@ANCHOR: quac_client_conn_send_stream]
    /// A flight with a part of the stream `id`; as [`ClientConn::send_request`] otherwise.
    pub fn send_stream(&mut self, id: u64, offset: u64, fin: bool, data: &[u8]) -> Vec<Vec<u8>> {
        self.flow.awaiting.insert(id);
        self.flow.push(Frame::Stream {
            id,
            offset,
            fin,
            data: data.to_vec(),
        });
        self.flow.flight()
    }

    // [@ANCHOR: quac_client_conn_open_session]
    /// Start a text session (section 17) on a new stream; returns the stream number and the flight. The request travels in a
    /// tagged data packet, never in a hello. None when the request is too large to write.
    pub fn open_session(&mut self, open: &Open) -> Option<(u64, Vec<Vec<u8>>)> {
        let id = self.next_stream;
        let session = ClientSession::open(&mut self.flow, id, open)?;
        self.next_stream += 4;
        self.sessions.insert(id, session);
        self.flow.session = true;
        Some((id, self.flow.offer()))
    }

    // [@ANCHOR: quac_client_conn_session]
    fn session(
        &mut self,
        id: u64,
        act: impl FnOnce(&mut ClientSession, &mut Flow, u64),
    ) -> Vec<Vec<u8>> {
        if let Some(s) = self.sessions.get_mut(&id) {
            act(s, &mut self.flow, id);
        }
        self.flow.offer()
    }

    /// Text for the program. The packets to send now; none when it has to wait for the other end's flight, after which it goes.
    pub fn session_input(&mut self, id: u64, text: &str) -> Vec<Vec<u8>> {
        self.session(id, |s, f, id| s.text(f, id, text))
    }

    /// The terminal has a new size.
    pub fn session_resize(&mut self, id: u64, cols: u16, rows: u16) -> Vec<Vec<u8>> {
        self.session(id, |s, f, id| s.resize(f, id, cols, rows))
    }

    /// Interrupt the program.
    pub fn session_interrupt(&mut self, id: u64) -> Vec<Vec<u8>> {
        self.session(id, |s, f, id| s.interrupt(f, id))
    }

    /// No more input.
    pub fn session_end_of_input(&mut self, id: u64) -> Vec<Vec<u8>> {
        self.session(id, |s, f, id| s.end_of_input(f, id))
    }

    /// Close the session; the server ends the program.
    pub fn session_close(&mut self, id: u64) -> Vec<Vec<u8>> {
        self.session(id, |s, f, id| s.close(f, id))
    }

    /// What has happened in the session since the last call.
    pub fn session_events(&mut self, id: u64) -> Vec<SessionEvent> {
        self.sessions
            .get_mut(&id)
            .map_or_else(Vec::new, |s| std::mem::take(&mut s.events))
    }

    // [@ANCHOR: quac_client_conn_ping]
    /// A packet with `PING`, to send at once when this end learns that its own address has changed (section 7.6).
    pub fn ping(&mut self) -> Vec<Vec<u8>> {
        self.flow.moved()
    }

    /// The address the server's newest packet came from, where packets to it go.
    pub fn peer(&self) -> Option<Addr> {
        self.flow.path.addr
    }

    // [@ANCHOR: quac_client_conn_on_data]
    /// A data packet from the server at `from`; returns the flight to send back, if any, to [`ClientConn::peer`]. A response begins
    /// with its class byte, which is not kept; a packet that fails its check is dropped.
    pub fn on_data(&mut self, from: Addr, packet: &[u8]) -> Result<Vec<Vec<u8>>, Drop_> {
        let mut got = self.flow.receive(from, packet)?;
        for (id, bytes) in std::mem::take(&mut got.streams) {
            self.responses.insert(id, bytes);
        }
        for (id, bytes, fin) in std::mem::take(&mut got.live) {
            if let Some(s) = self.sessions.get_mut(&id) {
                s.input(&mut self.flow, id, &bytes, fin);
            }
        }
        self.flow.session = self.sessions.values().any(ClientSession::running);
        if got.ticket.is_some() && self.rs.is_some() {
            self.issued = got.ticket;
        }
        Ok(self.flow.answer(&got))
    }

    // [@ANCHOR: quac_client_conn_poll]
    /// The timers of section 7.3 at `now` in milliseconds: the flight to send, if any. To be called after every packet sent or
    /// received, once it has left the air, and when [`ClientConn::deadline`] comes; never while a transmission is being received.
    pub fn poll(&mut self, now: u64) -> Vec<Vec<u8>> {
        self.flow.poll(now)
    }

    /// When [`ClientConn::poll`] next has something to do, in milliseconds.
    pub fn deadline(&self) -> Option<u64> {
        self.flow.deadline()
    }

    // [@ANCHOR: quac_client_conn_carrier]
    /// The link carried a transmission to this end, readable or not. A driver that can tell (carrier sense, a frame in progress) calls
    /// this before it hands in what was read, and [`ClientConn::poll`] when the transmission has ended.
    pub fn carrier(&mut self) {
        self.flow.carrier();
    }

    /// Whether nothing has arrived for the idle timeout (section 7.5): the connection is over.
    pub fn is_dead(&self) -> bool {
        self.flow.dead()
    }

    // [@ANCHOR: quac_client_conn_partial]
    /// What has arrived in order of the response on `stream`, from byte `at` of the stream (byte 0 is the class byte).
    pub fn partial(&self, stream: u64, at: u64) -> Vec<u8> {
        match self.responses.get(&stream) {
            Some(r) => usize::try_from(at)
                .ok()
                .and_then(|a| r.get(a..))
                .map_or_else(Vec::new, <[u8]>::to_vec),
            None => self.flow.peek(stream, at),
        }
    }

    /// The whole response on `stream`, once it is complete, without its class byte.
    pub fn response(&self, stream: u64) -> Option<&[u8]> {
        self.responses
            .get(&stream)
            .and_then(|r| r.split_first())
            .map(|(_, b)| b)
    }
}

// [@ANCHOR: ham_quac_client]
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
    /// The speed of the link in bits per second, which sets the timers and the flights of section 7.3.
    pub link_bps: u32,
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
            link_bps: DEFAULT_BPS,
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
            packets: Vec::new(),
        };
        let packets = hello_packets(CLIENT_HELLO, &[], &s.id, &s.bytes);
        p.sent.push(Sent {
            packets: packets.clone(),
            ..s
        });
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
            bps: self.link_bps,
            deadline: None,
            resends: 0,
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
            packets: Vec::new(),
        };
        let packets = hello_packets(RESUME_HELLO, &[], &s.id, &s.bytes);
        p.sent.push(Sent {
            packets: packets.clone(),
            ..s
        });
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
        let chan = Channel::client(c2s, s2c, connection_id(&prk));
        let asked = p.sent[i].req_len > 0 && sh.result == Result_::Accepted;
        Event::Established(Box::new(ClientConn {
            flow: self.client_flow(chan, asked),
            server_callsign: v.callsign,
            result: sh.result,
            next_stream: 4,
            responses: HashMap::new(),
            server: p.server.clone(),
            rs: Some(expand(&prk, b"QUAC resumption secret")),
            server_status: v.status,
            issued: None,
            resumed: false,
            sessions: BTreeMap::new(),
        }))
    }

    // [@ANCHOR: quac_client_flow]
    /// The data side of a new connection. The server's first data follows its hello in the same flight, so the flight is not over
    /// until its `TURN` arrives; `asked` when the hello carried a request that is to be answered on stream 0.
    fn client_flow(&self, chan: Channel, asked: bool) -> Flow {
        let mut flow = Flow::new(chan, Path::default(), self.link_bps, false);
        flow.partial = true;
        flow.callsign = self.id.callsign.clone();
        if asked {
            flow.awaiting.insert(0);
        }
        flow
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
        let chan = Channel::client(c2s, s2c, connection_id(&prk));
        Event::Established(Box::new(ClientConn {
            flow: self.client_flow(chan, p.sent[i].req_len > 0),
            server_callsign: u.server_callsign.clone(),
            result: Result_::Accepted,
            next_stream: if p.sent[i].req_len == 0 { 0 } else { 4 },
            responses: HashMap::new(),
            server: p.server.clone(),
            rs: None,
            server_status: u.server_status.clone(),
            issued: None,
            resumed: true,
            sessions: BTreeMap::new(),
        }))
    }
}
