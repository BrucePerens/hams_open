//! The two ends of an exchange: the server that answers hellos and the client that sends them (HAM-0029 sections 4 to 6).
//! A packet goes in, the packets to send come out; there is no socket here, so the same code runs on the simulated band and on a real one.

use crate::cache::CertCache;
use crate::crypto::random;
use crate::crypto::{expand, extract, sha256, sign, valid_share, verify, KeyShare};
use crate::trust::{short_fp, Trust, Verified};
use crate::wire::{
    hello_packets, parse_hello_part, CertRef, Channel, ClientHello, Drop_, Frame, Reassembly,
    Result_, ServerHello, CLIENT_HELLO, DATA, SERVER_HELLO,
};
use p256::ecdsa::SigningKey;
use std::collections::{HashMap, HashSet};

/// The time window of section 1, in seconds.
pub const TIME_WINDOW: u64 = 300;
/// A flight sent again to the address that asked for it: at most this many times (section 5 rule 1).
pub const MAX_RESENDS: u8 = 4;
/// Connections one server holds for one address (section 3.2).
pub const MAX_CONNS_PER_ADDR: usize = 4;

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
    at: u64,
    flight: Vec<Vec<u8>>,
    resent: u8,
}

struct ServerConn {
    chan: Channel,
    confirmed: bool,
    streams: HashMap<u64, Vec<u8>>,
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
    conns: HashMap<Addr, Vec<ServerConn>>,
    parts: HashMap<(Addr, Vec<u8>), Reassembly>,
    cache: CertCache,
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
            parts: HashMap::new(),
            cache: CertCache::new(10_000),
        }
    }

    /// How many connections are held for `from`.
    pub fn connections(&self, from: Addr) -> usize {
        self.conns.get(&from).map_or(0, Vec::len)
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
        }
        taken
    }

    // [@ANCHOR: quac_server_handle]
    /// One UDP payload from `from` at the server's time `now`. Returns the packets to send back, which are none for everything dropped.
    pub fn handle(&mut self, from: Addr, packet: &[u8], now: u64) -> Vec<Vec<u8>> {
        match packet.first() {
            Some(&CLIENT_HELLO) => self.on_client_hello(from, packet, now),
            Some(&DATA) => self.on_data(from, packet),
            _ => Vec::new(),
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
        self.client_hello(from, part.src, &bytes, now)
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
                    .get(&from)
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
        let mut conn = ServerConn {
            chan: Channel::new(s2c, c2s),
            confirmed: false,
            streams: HashMap::new(),
        };
        let mut flight = self.reply(hello_id, &sh);
        let mut frames = Vec::new();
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
                at: now,
                flight: flight.clone(),
                resent: 0,
            },
        );
        let v = self.conns.entry(from).or_default();
        if v.len() >= MAX_CONNS_PER_ADDR {
            v.remove(0);
        }
        v.push(conn);
        flight
    }

    // [@ANCHOR: quac_server_on_data]
    fn on_data(&mut self, from: Addr, packet: &[u8]) -> Vec<Vec<u8>> {
        let Some(conns) = self.conns.get_mut(&from) else {
            return Vec::new();
        };
        for i in 0..conns.len() {
            match conns[i].chan.open(packet) {
                Err(Drop_::Silent) => continue,
                Err(Drop_::Fault) => {
                    conns.remove(i);
                    return Vec::new();
                }
                Ok(frames) => {
                    conns[i].confirmed = true;
                    let mut out = Vec::new();
                    for f in frames {
                        if let Frame::Stream { id, fin, data, .. } = f {
                            let buf = conns[i].streams.entry(id).or_default();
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
                    }
                    if out.is_empty() {
                        return Vec::new();
                    }
                    out.push(Frame::Turn(1));
                    return vec![conns[i].chan.seal(&out)];
                }
            }
        }
        Vec::new()
    }
}

/// What a client does with a packet.
pub enum Event {
    /// Dropped, or part of a hello that is not complete: keep waiting.
    Nothing,
    /// Send these packets: a larger hello after "certificate wanted".
    Resend(Vec<Vec<u8>>),
    /// The server hello checked; the connection is open.
    Established(ClientConn),
    /// The server refused, with its reason.
    Refused(String),
}

struct Sent {
    id: [u8; 4],
    bytes: Vec<u8>,
    parts: Reassembly,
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
}

/// The client side of an open connection.
pub struct ClientConn {
    chan: Channel,
    /// The callsign in the server's certificate.
    pub server_callsign: String,
    /// The result of the server hello.
    pub result: Result_,
    next_stream: u64,
    responses: HashMap<u64, Vec<u8>>,
}

impl ClientConn {
    // [@ANCHOR: quac_client_conn_send_request]
    /// A packet that carries `request` on a new stream; returns the stream number and the packet.
    pub fn send_request(&mut self, request: &[u8]) -> (u64, Vec<u8>) {
        let id = self.next_stream;
        self.next_stream += 4;
        let p = self.chan.seal(&[
            Frame::Stream {
                id,
                offset: 0,
                fin: true,
                data: request.to_vec(),
            },
            Frame::Turn(0),
        ]);
        (id, p)
    }

    // [@ANCHOR: quac_client_conn_on_data]
    /// A data packet from the server. A response begins with its class byte, which is not kept; a packet that fails its check is dropped.
    pub fn on_data(&mut self, packet: &[u8]) -> Result<(), Drop_> {
        for f in self.chan.open(packet)? {
            if let Frame::Stream { id, data, .. } = f {
                let r = self.responses.entry(id).or_default();
                r.extend_from_slice(&data);
            }
        }
        Ok(())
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
        }
        taken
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
        };
        let full = !self.holds_mine.contains(server);
        let packets = self.emit(&mut p, full);
        (p, packets)
    }

    // [@ANCHOR: quac_client_on_packet]
    /// One UDP payload from the server at the client's time `now`. A server hello that fails any check is dropped (section 4.2). An
    /// unsigned "certificate wanted" answer to a hello that named this client's certificate by its fingerprint brings the same hello again
    /// with the whole certificate (key share, time and request unchanged, hello identifier new, signed again).
    pub fn on_packet(&mut self, p: &mut Pending, packet: &[u8], now: u64) -> Event {
        let Some(part) = parse_hello_part(packet) else {
            return Event::Nothing;
        };
        if part.ty != SERVER_HELLO {
            return Event::Nothing;
        }
        let Some(i) = p.sent.iter().position(|s| s.id[..] == *part.dst) else {
            return Event::Nothing;
        };
        let Some(bytes) = p.sent[i].parts.add(&part) else {
            return Event::Nothing;
        };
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
        Event::Established(ClientConn {
            chan: Channel::new(c2s, s2c),
            server_callsign: v.callsign,
            result: sh.result,
            next_stream: 4,
            responses: HashMap::new(),
        })
    }
}
