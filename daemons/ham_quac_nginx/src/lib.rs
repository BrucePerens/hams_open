//! QUAC (HAM-0029) for an nginx site: each QUAC `GET` or `HEAD` is asked of the site over HTTP and the answer is sent back.
//! `ham_quac` does the protocol and the socket; the nginx glue is in `module`.

#[cfg(feature = "module")]
mod module;

use ham_quac::files::{reply, Message};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// The longest HTTP answer relayed, headers included.
pub const MAX_ANSWER: u64 = 4 * 1024 * 1024;

// [@ANCHOR: quac_nginx_answer]
/// The QUAC response bytes for the request bytes `request`, from the HTTP server at `upstream` asked as `host`.
pub fn answer(upstream: SocketAddr, host: &str, request: &[u8]) -> Vec<u8> {
    let Some((method, target)) = Message::parse(request).and_then(|m| {
        let mut words = m.line.split(' ');
        Some((words.next()?, words.next()?))
    }) else {
        return reply(400, &[], b"");
    };
    if method != "GET" && method != "HEAD" {
        return reply(405, &[], b"");
    }
    // nothing that could end the request line or start a header
    if !target.starts_with('/') || !target.bytes().all(|b| b.is_ascii_graphic()) {
        return reply(400, &[], b"");
    }
    fetch(upstream, host, method, target).unwrap_or_else(|| reply(502, &[], b""))
}

// [@ANCHOR: quac_nginx_fetch]
/// HTTP/1.0, so the body is never chunked and ends with the connection.
fn fetch(upstream: SocketAddr, host: &str, method: &str, target: &str) -> Option<Vec<u8>> {
    let wait = Duration::from_secs(5);
    let mut stream = TcpStream::connect_timeout(&upstream, wait).ok()?;
    stream.set_read_timeout(Some(wait)).ok()?;
    stream.set_write_timeout(Some(wait)).ok()?;
    let request = format!("{method} {target} HTTP/1.0\r\nHost: {host}\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut got = Vec::new();
    stream.take(MAX_ANSWER + 1).read_to_end(&mut got).ok()?;
    if got.len() as u64 > MAX_ANSWER {
        return None;
    }
    let end = got.windows(4).position(|w| w == b"\r\n\r\n")?;
    let mut lines = std::str::from_utf8(&got[..end]).ok()?.split("\r\n");
    let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let headers: Vec<(&str, String)> = lines
        .filter_map(|l| l.split_once(": "))
        .filter_map(|(name, value)| {
            ["content-type", "location"]
                .into_iter()
                .find(|k| name.eq_ignore_ascii_case(k))
                .map(|k| (k, value.to_string()))
        })
        .collect();
    Some(reply(status, &headers, &got[end + 4..]))
}
