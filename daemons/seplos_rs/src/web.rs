// SPDX-License-Identifier: AGPL-3.0-or-later
//! A tiny read-only web server for the battery history page.
//!
//! It answers only `GET` and `HEAD`, never writes anything, and serves a fixed page plus JSON built
//! from the in-memory history. Bind it to a private address (the default is loopback); it has no
//! authentication of its own.

use crate::history::{Date, History};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PAGE: &str = include_str!("index.html");
const MAX_CONNECTIONS: usize = 32;

// [@ANCHOR: seplos_rs_type_response]
/// A response before it is put on the wire.
#[derive(Debug, PartialEq)]
pub struct Response {
    /// HTTP status code.
    pub status: u16,
    /// `Content-Type` value.
    pub content_type: &'static str,
    /// Body bytes.
    pub body: String,
}

// [@ANCHOR: seplos_rs_web_num]
/// A temperature as a JSON number, or `null` when there is none.
fn temp(t: Option<f32>) -> String {
    match t {
        Some(v) if v.is_finite() => format!("{v:.1}"),
        _ => "null".into(),
    }
}

// [@ANCHOR: seplos_rs_web_finite_num]
fn num(x: f32) -> f32 {
    if x.is_finite() {
        x
    } else {
        0.0
    }
}

// [@ANCHOR: seplos_rs_web_periods_json]
fn periods_json(h: &History, key: impl Fn(&Date) -> String) -> String {
    let mut s = String::from("[");
    for (i, p) in h.periods(key).iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        let _ = write!(
            s,
            "{{\"label\":\"{}\",\"days\":{},\"min_soc\":{:.1},\"avg_min_soc\":{:.1},\"avg_ah_in\":{:.2},\"avg_ah_out\":{:.2},\"emergency_hours\":{:.2}}}",
            p.label, p.days, num(p.min_soc), num(p.avg_min_soc), num(p.avg_ah_in), num(p.avg_ah_out), num(p.emergency_hours)
        );
    }
    s.push(']');
    s
}

// [@ANCHOR: seplos_rs_web_respond]
/// Build the response for a request path. Pure, so it can be tested without a socket.
pub fn respond(path: &str, h: &History) -> Response {
    let json = |body: String| Response {
        status: 200,
        content_type: "application/json",
        body,
    };
    match path.split('?').next().unwrap_or("") {
        "/" | "/index.html" => Response { status: 200, content_type: "text/html; charset=utf-8", body: PAGE.to_string() },
        "/healthz" => Response { status: 200, content_type: "text/plain", body: "ok\n".into() },
        "/api/status" => json(match h.status() {
            Some(st) => format!(
                "{{\"unix\":{},\"soc\":{:.1},\"current\":{:.2},\"voltage\":{:.2},\"temp_min\":{},\"temp_max\":{},\"emergency\":{},\"clock_trusted\":{}}}",
                st.unix, num(st.sample.soc), num(st.sample.current), num(st.sample.voltage), temp(st.sample.temp_min), temp(st.sample.temp_max), st.sample.emergency, st.clock_trusted
            ),
            None => "null".into(),
        }),
        "/api/fault" => json(match h.hook_fault() {
            Some(f) => format!("\"{}\"", f.replace(['\\', '"', '\n'], " ")),
            None => "null".into(),
        }),
        "/api/recent" => {
            let mut s = String::from("[");
            for (i, r) in h.recent().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                let _ = write!(s, "[{},{:.1},{:.2},{:.2},{},{},{}]", r.unix, num(r.soc), num(r.current), num(r.voltage), u8::from(r.emergency), temp(r.temp_min), temp(r.temp_max));
            }
            s.push(']');
            json(s)
        }
        "/api/daily" => {
            let days = h.days();
            let mut s = String::from("[");
            for (i, d) in days.iter().skip(days.len().saturating_sub(90)).enumerate() {
                if i > 0 {
                    s.push(',');
                }
                let _ = write!(
                    s,
                    "{{\"date\":\"{}\",\"min_soc\":{:.1},\"max_soc\":{:.1},\"ah_in\":{:.2},\"ah_out\":{:.2},\"emergency_hours\":{:.2}}}",
                    d.date, num(d.min_soc), num(d.max_soc), num(d.ah_in), num(d.ah_out), d.emergency_secs as f32 / 3600.0
                );
            }
            s.push(']');
            json(s)
        }
        "/api/monthly" => json(periods_json(h, |d| format!("{:04}-{:02}", d.year, d.month))),
        "/api/yearly" => json(periods_json(h, |d| format!("{:04}", d.year))),
        "/api/seasonal" => json(periods_json(h, |d| format!("{:02}", d.month))),
        _ => Response { status: 404, content_type: "text/plain", body: "not found\n".into() },
    }
}

// [@ANCHOR: seplos_rs_web_parse_request_line]
/// Parse `GET /path HTTP/1.1` into (is_head, path). Only GET and HEAD are accepted.
pub fn parse_request_line(buf: &[u8]) -> Result<(bool, String), u16> {
    let end = buf.iter().position(|&b| b == b'\n').ok_or(400u16)?;
    let line = std::str::from_utf8(&buf[..end])
        .map_err(|_| 400u16)?
        .trim_end();
    let mut parts = line.split(' ');
    let method = parts.next().ok_or(400u16)?;
    let path = parts.next().ok_or(400u16)?;
    if !parts.next().is_some_and(|v| v.starts_with("HTTP/1.")) {
        return Err(400);
    }
    if !path.starts_with('/') {
        return Err(400);
    }
    match method {
        "GET" => Ok((false, path.to_string())),
        "HEAD" => Ok((true, path.to_string())),
        _ => Err(405),
    }
}

// [@ANCHOR: seplos_rs_web_status_text]
fn status_text(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Service Unavailable",
    }
}

// [@ANCHOR: seplos_rs_web_write_response]
fn write_response(stream: &mut TcpStream, r: &Response, head_only: bool) {
    let header = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'\r\nConnection: close\r\n\r\n",
        r.status, status_text(r.status), r.content_type, r.body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    if !head_only {
        let _ = stream.write_all(r.body.as_bytes());
    }
}

// [@ANCHOR: seplos_rs_web_handle]
fn handle(mut stream: TcpStream, history: &Mutex<History>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 4096];
    let mut n = 0;
    while n < buf.len() {
        match stream.read(&mut buf[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => {
                n += k;
                if buf[..n].contains(&b'\n') {
                    break;
                }
            }
        }
    }
    let (head_only, response) = match parse_request_line(&buf[..n]) {
        Ok((head, path)) => {
            let h = history
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (head, respond(&path, &h))
        }
        Err(code) => (
            false,
            Response {
                status: code,
                content_type: "text/plain",
                body: format!("{}\n", status_text(code)),
            },
        ),
    };
    write_response(&mut stream, &response, head_only);
}

// [@ANCHOR: seplos_rs_web_serve]
/// Accept connections forever, one short-lived thread each, at most [`MAX_CONNECTIONS`] at a time.
pub fn serve(listener: &TcpListener, history: &Arc<Mutex<History>>) {
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming().flatten() {
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::SeqCst);
            let mut s = stream;
            write_response(
                &mut s,
                &Response {
                    status: 503,
                    content_type: "text/plain",
                    body: "busy\n".into(),
                },
                false,
            );
            continue;
        }
        let history = Arc::clone(history);
        let active = Arc::clone(&active);
        std::thread::spawn(move || {
            handle(stream, &history);
            active.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: seplos_rs_web_parse_request_line]
    #[test]
    fn request_line_parsing() {
        assert_eq!(
            parse_request_line(b"GET /api/daily HTTP/1.1\r\nHost: x\r\n"),
            Ok((false, "/api/daily".into()))
        );
        assert_eq!(
            parse_request_line(b"HEAD / HTTP/1.0\r\n"),
            Ok((true, "/".into()))
        );
        assert_eq!(parse_request_line(b"POST / HTTP/1.1\r\n"), Err(405));
        assert_eq!(
            parse_request_line(b"GET http://evil/ HTTP/1.1\r\n"),
            Err(400)
        );
        assert_eq!(parse_request_line(b"GET /"), Err(400));
        assert_eq!(parse_request_line(b"\xff\xfe\n"), Err(400));
    }

    // Tests [@ANCHOR: seplos_rs_web_finite_num]
    #[test]
    fn num_replaces_what_json_cannot_hold() {
        assert_eq!(num(1.5), 1.5);
        for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(num(x), 0.0);
        }
    }

    // Tests [@ANCHOR: seplos_rs_web_num]
    // Tests [@ANCHOR: seplos_rs_web_periods_json]
    // Tests [@ANCHOR: seplos_rs_web_respond]
    #[test]
    fn routes() {
        let h = History::from_text("D,2026-01-02,20.0,90.0,10.0,12.0,7200,50\n", 0);
        assert_eq!(respond("/healthz", &h).status, 200);
        assert_eq!(respond("/nope", &h).status, 404);
        assert_eq!(respond("/", &h).content_type, "text/html; charset=utf-8");
        assert!(respond("/api/daily", &h)
            .body
            .contains("\"emergency_hours\":2.00"));
        assert!(respond("/api/monthly?x=1", &h)
            .body
            .contains("\"label\":\"2026-01\""));
        assert_eq!(respond("/api/status", &h).body, "null");
        assert_eq!(respond("/api/recent", &h).body, "[]");
    }

    // Tests [@ANCHOR: seplos_rs_web_respond]
    #[test]
    fn temperatures_are_served_with_null_when_unknown() {
        let h = History::from_text(
            "S,100,50.0,1.00,52.00,0,-3.5,-\nS,200,50.0,1.00,52.00,0\n",
            0,
        );
        assert_eq!(
            respond("/api/recent", &h).body,
            "[[100,50.0,1.00,52.00,0,-3.5,null],[200,50.0,1.00,52.00,0,null,null]]"
        );
    }

    // Tests [@ANCHOR: seplos_rs_history_hook_fault]
    // Tests [@ANCHOR: seplos_rs_web_respond]
    #[test]
    fn a_failing_hook_is_served_on_the_fault_endpoint() {
        let mut h = History::new(0);
        assert_eq!(respond("/api/fault", &h).body, "null");
        h.set_hook_fault(Some("emergency_end \"x\" failing".into()));
        assert_eq!(h.hook_fault(), Some("emergency_end \"x\" failing"));
        assert_eq!(
            respond("/api/fault", &h).body,
            "\"emergency_end  x  failing\""
        );
        h.set_hook_fault(None);
        assert_eq!(respond("/api/fault", &h).body, "null");
    }

    // Tests [@ANCHOR: seplos_rs_web_handle]
    // Tests [@ANCHOR: seplos_rs_web_serve]
    // Tests [@ANCHOR: seplos_rs_web_status_text]
    // Tests [@ANCHOR: seplos_rs_web_write_response]
    #[test]
    fn server_answers_requests() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let history = Arc::new(Mutex::new(History::new(0)));
        std::thread::spawn(move || serve(&listener, &history));
        let ask = |req: &str| {
            let mut s = TcpStream::connect(addr).expect("connect");
            s.write_all(req.as_bytes()).expect("write");
            let mut out = String::new();
            s.read_to_string(&mut out).expect("read");
            out
        };
        let ok = ask("GET /healthz HTTP/1.1\r\n\r\n");
        assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(ok.contains("Cache-Control: no-store"));
        let head = ask("HEAD /healthz HTTP/1.1\r\n\r\n");
        assert!(head.ends_with("\r\n\r\n"));
        assert!(ask("POST / HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 405 Method Not Allowed"));
        assert!(ask("GET /nope HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 404 Not Found"));
        assert_eq!(status_text(400), "Bad Request");
    }
}
