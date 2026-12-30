//! A simulated half-duplex band: it carries the packets of one client and one server, and records what each cost, so that a test can
//! count bytes, turnarounds and airtime of an exchange (HAM-0029 sections 7 and 16.5).

use crate::peer::{Client, ClientConn, Event, Server};
use crate::wire::{CLIENT_HELLO, DATA};

/// The address the simulated client calls from.
pub const CLIENT_ADDR: u64 = 1;
/// The address of the simulated server.
pub const SERVER_ADDR: u64 = 2;

// [@ANCHOR: ham_quac_band_dir]
/// Which end transmitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// Client to server.
    Up,
    /// Server to client.
    Down,
}

// [@ANCHOR: ham_quac_band_tx]
/// One transmitted packet.
#[derive(Clone, Copy, Debug)]
pub struct Tx {
    /// Who sent it.
    pub dir: Dir,
    /// Its length in bytes.
    pub len: usize,
    /// Whether it is a hello packet (`0xC0` to `0xC7`) and not a data packet.
    pub hello: bool,
}

// [@ANCHOR: ham_quac_band_record]
/// The record of one exchange.
#[derive(Default)]
pub struct Band {
    /// Every packet in order.
    pub log: Vec<Tx>,
    request_in_hello: usize,
}

impl Band {
    /// An empty band.
    pub fn new() -> Band {
        Band::default()
    }

    // [@ANCHOR: quac_band_send]
    /// Record the packets one end sends in one transmission.
    pub fn send(&mut self, dir: Dir, packets: &[Vec<u8>]) {
        for p in packets {
            let ty = p.first().copied().unwrap_or(0);
            self.log.push(Tx {
                dir,
                len: p.len(),
                hello: (CLIENT_HELLO..=0xC7).contains(&ty),
            });
        }
    }

    /// Note that a hello sent carried a request of `n` bytes, which the table of section 16.5 leaves out of the opening.
    pub fn note_request_in_hello(&mut self, n: usize) {
        self.request_in_hello += n;
    }

    // [@ANCHOR: quac_band_opening_bytes]
    /// Bytes of hello packets in one direction, less the request carried in the hellos: the "opening" of section 16.5.
    pub fn opening_bytes(&self, dir: Dir) -> usize {
        let b: usize = self
            .log
            .iter()
            .filter(|t| t.hello && t.dir == dir)
            .map(|t| t.len)
            .sum();
        if dir == Dir::Up {
            b - self.request_in_hello
        } else {
            b
        }
    }

    /// Every byte sent in both directions.
    pub fn total_bytes(&self) -> usize {
        self.log.iter().map(|t| t.len).sum()
    }

    // [@ANCHOR: quac_band_band_turnarounds]
    /// How often the band went from the client to the server and back: the number of turnarounds.
    pub fn turnarounds(&self) -> usize {
        let mut n = 0;
        for w in self.log.windows(2) {
            if w[0].dir == Dir::Up && w[1].dir == Dir::Down {
                n += 1;
            }
        }
        n
    }

    /// Seconds on the air for `bytes` at `bps` bits per second.
    pub fn airtime(bytes: usize, bps: u32) -> f64 {
        bytes as f64 * 8.0 / f64::from(bps)
    }
}

// [@ANCHOR: quac_fetch]
/// One request from `client` to `server` over `band`, with every packet recorded: the opening, the answer, and a second request on the
/// connection when the server did not act on the first. Returns the response, or `None` when the server did not answer or refused.
pub fn fetch(
    band: &mut Band,
    client: &mut Client,
    server: &mut Server,
    server_name: &str,
    request: &[u8],
    now: u64,
) -> Option<Vec<u8>> {
    let mut conn: Option<ClientConn> = None;
    let got = fetch_on(band, client, server, server_name, request, now, &mut conn);
    if let Some(c) = &conn {
        client.keep_ticket(c, now);
    }
    got
}

// [@ANCHOR: quac_band_fetch_on]
fn fetch_on(
    band: &mut Band,
    client: &mut Client,
    server: &mut Server,
    server_name: &str,
    request: &[u8],
    now: u64,
    conn: &mut Option<ClientConn>,
) -> Option<Vec<u8>> {
    let (mut pending, mut packets) = client.open(server_name, request, now);
    band.note_request_in_hello(pending.last_request_len());
    for _ in 0..4 {
        band.send(Dir::Up, &packets);
        let mut replies = Vec::new();
        for p in &packets {
            replies.extend(server.handle(CLIENT_ADDR, p, now));
        }
        band.send(Dir::Down, &replies);
        let mut resend = None;
        for r in &replies {
            if r.first() == Some(&DATA) {
                if let Some(c) = conn.as_mut() {
                    let _ = c.on_data(SERVER_ADDR, r);
                }
            } else {
                match client.on_packet(&mut pending, r, now) {
                    Event::Established(c) => *conn = Some(*c),
                    Event::Resend(p) => resend = Some(p),
                    Event::Refused(_) => return None,
                    Event::Nothing => {}
                }
            }
        }
        if let Some(p) = resend {
            packets = p;
            band.note_request_in_hello(pending.last_request_len());
            continue;
        }
        let c = conn.as_mut()?;
        if let Some(r) = c.response(0) {
            return Some(r.to_vec());
        }
        // the server did not act on the request in the hello: send it again as an ordinary stream (section 5 rule 3)
        let (id, mut up) = c.send_request(request);
        while !up.is_empty() {
            band.send(Dir::Up, &up);
            let mut back = Vec::new();
            for p in &up {
                back.extend(server.handle(CLIENT_ADDR, p, now));
            }
            band.send(Dir::Down, &back);
            up = Vec::new();
            for r in &back {
                up.extend(c.on_data(SERVER_ADDR, r).unwrap_or_default());
            }
        }
        return c.response(id).map(<[u8]>::to_vec);
    }
    None
}
