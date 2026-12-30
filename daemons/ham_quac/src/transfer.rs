//! The client side of HAM-0029 section 18: a connection over any [`Port`] and the five file operations on it. An interrupted
//! transfer is continued by running it again.

use crate::crypto::sha256;
use crate::files::{escape, hex, Message, FILE_PATH};
use crate::peer::{Client, ClientConn, Event};
use crate::recovery::{idle_ms, Addr};
use crate::wire::DATA;

/// How long after a packet a flight is taken to have ended.
const FLIGHT_GAP_MS: u64 = 200;

/// What carries packets: a socket, or the simulated band.
pub trait Port {
    /// Transmit the packets to the server.
    fn send(&mut self, packets: Vec<Vec<u8>>);
    /// The next packet and where it came from; none when `wait_ms` passes first.
    fn recv(&mut self, wait_ms: u64) -> Option<(Addr, Vec<u8>)>;
    /// A clock in milliseconds that never goes back.
    fn now_ms(&self) -> u64;
    /// The time of day, Unix seconds.
    fn unix(&self) -> u64;
}

// [@ANCHOR: ham_quac_remote]
/// One connection to a file server.
pub struct Remote<'a, P: Port> {
    port: &'a mut P,
    conn: Box<ClientConn>,
    /// The stream of the request the hello carried, until its response is taken.
    hello_stream: Option<u64>,
}

// [@ANCHOR: quac_transfer_request]
fn request(method: &str, path: &str, headers: &[(&str, String)]) -> Vec<u8> {
    let mut r = format!("{method} {FILE_PATH}{} HTTP/1.1\r\n", escape(path));
    for (k, v) in headers {
        r.push_str(&format!("{k}: {v}\r\n"));
    }
    r.push_str("\r\n");
    r.into_bytes()
}

// [@ANCHOR: ham_quac_response]
/// A response, taken apart.
#[derive(Debug)]
pub struct Response {
    /// The status code.
    pub status: u16,
    /// The SHA-256 of the file's current version, in hexadecimal.
    pub hash: Option<String>,
    /// The size of the file.
    pub size: Option<u64>,
    /// The bytes held of a partial upload.
    pub held: u64,
    /// The body.
    pub body: Vec<u8>,
}

// [@ANCHOR: quac_transfer_response]
fn response(bytes: &[u8]) -> Result<Response, String> {
    let m = Message::parse(bytes).ok_or("malformed response")?;
    let status = m
        .line
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("malformed status line")?;
    Ok(Response {
        status,
        hash: m.header("ham-sha256").map(str::to_string),
        size: m.number("ham-size"),
        held: m.number("ham-held").unwrap_or(0),
        body: m.body.to_vec(),
    })
}

// [@ANCHOR: quac_transfer_refused]
fn refused(code: u16) -> String {
    let why = match code {
        403 => "not permitted",
        404 => "no such file",
        409 => "the server holds a different part; run again",
        412 => "the file changed on the server",
        413 => "larger than the server takes",
        422 => "the bytes that arrived do not match the SHA-256",
        _ => "refused",
    };
    format!("{why} ({code})")
}

impl<'a, P: Port> Remote<'a, P> {
    // [@ANCHOR: quac_transfer_connect]
    /// Open a connection to `server`, whose certificate must name `callsign`, with a `HEAD` or listing of `path` in the hello; the
    /// hello is a resumed one when `client` holds a ticket. `headers` go with the `HEAD`.
    pub fn connect(
        client: &mut Client,
        port: &'a mut P,
        server: &str,
        callsign: &str,
        path: &str,
        headers: &[(&str, String)],
    ) -> Result<Remote<'a, P>, String> {
        let method = if path.ends_with('/') { "GET" } else { "HEAD" };
        let first = request(method, path, headers);
        let (mut pending, packets) = client.open(server, &first, port.unix());
        port.send(packets);
        loop {
            if let Some(again) = pending.poll(port.now_ms()) {
                port.send(again);
                continue;
            }
            let wait = pending.deadline().map(|d| d.saturating_sub(port.now_ms()));
            let got = port.recv(wait.unwrap_or_else(|| idle_ms(client.link_bps)));
            let Some((_, packet)) = got else {
                if wait.is_none() {
                    return Err("no answer".into());
                }
                continue;
            };
            pending.carrier();
            match client.on_packet(&mut pending, &packet, port.unix()) {
                Event::Established(conn) => {
                    if conn.server_callsign != callsign {
                        return Err(format!(
                            "the server is {}, not {callsign}",
                            conn.server_callsign
                        ));
                    }
                    return Ok(Remote {
                        port,
                        conn,
                        hello_stream: Some(0),
                    });
                }
                Event::Resend(p) => port.send(p),
                Event::Refused(why) => return Err(why),
                Event::Nothing => {}
            }
        }
    }

    /// Keep the ticket of this connection, so that the next one opens with a resumed hello.
    pub fn keep_ticket(&self, client: &mut Client) {
        client.keep_ticket(&self.conn, self.port.unix());
    }

    // [@ANCHOR: quac_transfer_wait]
    /// Run the connection until the response on `stream` is whole. `progress` sees the connection after every packet.
    fn wait(
        &mut self,
        stream: u64,
        progress: &mut dyn FnMut(&ClientConn),
    ) -> Result<Response, String> {
        let mut in_flight = true;
        loop {
            if let Some(r) = self.conn.response(stream) {
                return response(r);
            }
            if self.conn.is_dead() {
                return Err("the connection was lost; run again to continue".into());
            }
            let wait = if in_flight {
                FLIGHT_GAP_MS
            } else {
                let now = self.port.now_ms();
                self.conn
                    .deadline()
                    .map_or(FLIGHT_GAP_MS, |d| d.saturating_sub(now))
            };
            match self.port.recv(wait) {
                Some((from, packet)) => {
                    in_flight = true;
                    self.conn.carrier();
                    if packet.first() == Some(&DATA) {
                        // a packet that fails its check is dropped (section 3.2)
                        let out = self.conn.on_data(from, &packet).unwrap_or_default();
                        self.port.send(out);
                        progress(&self.conn);
                    }
                }
                None => {
                    in_flight = false;
                    let out = self.conn.poll(self.port.now_ms());
                    self.port.send(out);
                }
            }
        }
    }

    // [@ANCHOR: quac_transfer_first]
    /// The response to the `HEAD` or listing that the hello carried (or, when it was not carried, sent now).
    fn first(&mut self, path: &str, headers: &[(&str, String)]) -> Result<Response, String> {
        let stream = match self.hello_stream.take() {
            Some(s) => s,
            None => {
                let method = if path.ends_with('/') { "GET" } else { "HEAD" };
                self.send(&request(method, path, headers))
            }
        };
        self.wait(stream, &mut |_| {})
    }

    // [@ANCHOR: quac_transfer_send_request]
    fn send(&mut self, request: &[u8]) -> u64 {
        let (id, packets) = self.conn.send_request(request);
        self.port.send(packets);
        id
    }

    // [@ANCHOR: quac_transfer_list]
    /// The listing of the directory `path`, which ends in `/`.
    pub fn list(&mut self, path: &str) -> Result<String, String> {
        let r = self.first(path, &[])?;
        if r.status != 200 {
            return Err(refused(r.status));
        }
        String::from_utf8(r.body).map_err(|_| "malformed listing".into())
    }

    // [@ANCHOR: quac_transfer_get]
    /// Fetch `path`. `part(hash)` gives the bytes already held of the version `hash`; `keep(hash, at, bytes)` is called with each
    /// run of new bytes, so that an interrupted fetch can be continued. Returns the whole file, only after its SHA-256 matched.
    pub fn get(
        &mut self,
        path: &str,
        part: &mut dyn FnMut(&str) -> Vec<u8>,
        keep: &mut dyn FnMut(&str, usize, &[u8]),
    ) -> Result<Vec<u8>, String> {
        let head = self.first(path, &[])?;
        let (200, Some(hash), Some(size)) = (head.status, head.hash, head.size) else {
            return Err(refused(head.status));
        };
        let mut data = part(&hash);
        if data.len() as u64 > size {
            data.clear();
        }
        let have = data.len();
        let mut headers = vec![("if-match", hash.clone())];
        if have > 0 {
            headers.push(("ham-offset", have.to_string()));
        }
        let stream = self.send(&request("GET", path, &headers));
        // where the body begins in the stream, once the headers are here, and how much of the stream has been taken
        let (mut head_bytes, mut at, mut body) = (Vec::new(), 0u64, None::<usize>);
        let r = self.wait(stream, &mut |conn| {
            let new = conn.partial(stream, at);
            at += new.len() as u64;
            match body {
                Some(n) => {
                    keep(&hash, have + n, &new);
                    body = Some(n + new.len());
                }
                None => {
                    head_bytes.extend_from_slice(&new);
                    // the first byte of the stream is its class
                    let whole = head_bytes.get(1..).and_then(Message::parse);
                    if let Some(m) = whole {
                        if m.line.ends_with("200") || m.line.ends_with("206") {
                            keep(&hash, have, m.body);
                            body = Some(m.body.len());
                        }
                    }
                }
            }
        })?;
        if !matches!(r.status, 200 | 206) {
            return Err(refused(r.status));
        }
        data.extend_from_slice(&r.body);
        if hex(&sha256(&data)) != hash {
            return Err(refused(422));
        }
        Ok(data)
    }

    // [@ANCHOR: quac_transfer_put]
    /// Store `data` as `path`, replacing the version the server has now (or creating it). Sends only what the server does not
    /// already hold of an interrupted upload of the same bytes.
    pub fn put(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        let hash = hex(&sha256(data));
        let asked = put_headers(data);
        let head = self.first(path, &asked)?;
        if !matches!(head.status, 200 | 404) {
            return Err(refused(head.status));
        }
        if head.hash.as_deref() == Some(hash.as_str()) {
            return Ok(());
        }
        let held = usize::try_from(head.held).ok().filter(|h| *h <= data.len());
        let held = held.unwrap_or(0);
        let mut headers = asked;
        headers.push(match head.hash {
            Some(v) => ("if-match", v),
            None => ("if-none-match", "*".into()),
        });
        headers.push(("ham-offset", held.to_string()));
        let mut put = request("PUT", path, &headers);
        put.extend_from_slice(&data[held..]);
        let stream = self.send(&put);
        let r = self.wait(stream, &mut |_| {})?;
        match r.status {
            201 | 204 => Ok(()),
            code => Err(refused(code)),
        }
    }

    // [@ANCHOR: quac_transfer_delete]
    /// Remove `path`, the version it has now.
    pub fn delete(&mut self, path: &str) -> Result<(), String> {
        let head = self.first(path, &[])?;
        let (200, Some(hash)) = (head.status, head.hash) else {
            return Err(refused(head.status));
        };
        let stream = self.send(&request("DELETE", path, &[("if-match", hash)]));
        match self.wait(stream, &mut |_| {})?.status {
            204 => Ok(()),
            code => Err(refused(code)),
        }
    }
}

// [@ANCHOR: quac_transfer_put_headers]
/// The headers of the `HEAD` before a `PUT`, which [`Remote::connect`] takes so that the hello can carry it: the size, to be
/// refused before any data is sent, and the SHA-256, to learn what is already held.
pub fn put_headers(data: &[u8]) -> Vec<(&'static str, String)> {
    vec![
        ("ham-sha256", hex(&sha256(data))),
        ("ham-size", data.len().to_string()),
    ]
}
