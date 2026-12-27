//! The hub node's own publish endpoint (HAM-0026: a hub with no internet publishes its grant list and its `hamlink-hub-revoked` list itself). It speaks
//! the two requests `hams_hub_grants publish` and `hams_hub_issue` make (`hub_publish`), on a loopback TCP port the operator names in the configuration:
//! `GET /bcast/<channel>/head` answers the held head (404 when the channel is empty) and `POST /bcast/<channel>` with `{"chain_pem", "head", "file"}`
//! hands the head (with the signer's chain attached) and the file to the router as the hub's own message. What the router refuses (signer, chain, channel,
//! `seq`, hash) is answered 422.

use crate::daemon::Daemon;
use crate::lsdb::Installer;
use crate::{decode, encode, ChannelId};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

/// A request is at most this large (a 64 KiB list in base64 and its chain).
const MAX_REQUEST: usize = 256 * 1024;

// [@ANCHOR: hams_net_local_publish_field]
/// The string value of `"name":"..."` in the flat JSON the publish step writes (base64 and PEM with `\n` escapes hold no quote).
pub fn field<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("\"{name}\":\"");
    let at = body.find(&key)? + key.len();
    body[at..].split('"').next()
}

// [@ANCHOR: hams_net_local_publish_chain]
/// The certificates (DER) of a PEM text, in order.
pub fn pem_chain(pem: &str) -> Vec<Vec<u8>> {
    pem.split("-----BEGIN CERTIFICATE-----")
        .skip(1)
        .filter_map(|b| b.split("-----END CERTIFICATE-----").next())
        .filter_map(|b| B64.decode(b.split_whitespace().collect::<String>()).ok())
        .collect()
}

// [@ANCHOR: hams_net_local_publish_channel_of]
/// The channel id of `/bcast/<32 hex digits>...`.
pub fn channel_of(path: &str) -> Option<ChannelId> {
    let hex = path.strip_prefix("/bcast/")?.split('/').next()?;
    if hex.len() != 32 || !hex.is_ascii() {
        return None;
    }
    let mut id = [0u8; 16];
    for (i, b) in id.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(id)
}

// [@ANCHOR: hams_net_local_publish_serve_one]
/// Answer one connection: the status and the body.
fn answer<I: Installer>(c: &mut TcpStream, d: &mut Daemon<I>, now: u64) -> (u16, Vec<u8>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let (head_len, want) = loop {
        let n = match c.read(&mut chunk) {
            Ok(0) | Err(_) => return (400, b"incomplete request\n".to_vec()),
            Ok(n) => n,
        };
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_REQUEST {
            return (413, b"too large\n".to_vec());
        }
        if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let text = String::from_utf8_lossy(&buf[..at]).to_string();
            let len = text
                .lines()
                .find_map(|l| l.strip_prefix("Content-Length: "))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (at + 4, len);
        }
    };
    // `want` is the client's own number: refuse it before adding to it (`head_len` is at most `MAX_REQUEST`).
    if want > MAX_REQUEST - head_len {
        return (413, b"too large\n".to_vec());
    }
    while buf.len() < head_len + want {
        match c.read(&mut chunk) {
            Ok(0) | Err(_) => return (400, b"incomplete request\n".to_vec()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
        if buf.len() > MAX_REQUEST {
            return (413, b"too large\n".to_vec());
        }
    }
    let head = String::from_utf8_lossy(&buf[..head_len]).to_string();
    let mut first = head.lines().next().unwrap_or("").split(' ');
    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    let Some(channel) = channel_of(path) else {
        return (404, b"no such channel\n".to_vec());
    };
    match method {
        "GET" if path.ends_with("/head") => match d.head(&channel) {
            Some(m) => (200, encode(&m)),
            None => (404, b"empty channel\n".to_vec()),
        },
        "POST" => {
            let body = String::from_utf8_lossy(&buf[head_len..head_len + want]).to_string();
            let (Some(chain), Some(head), Some(file)) = (
                field(&body, "chain_pem"),
                field(&body, "head"),
                field(&body, "file"),
            ) else {
                return (400, b"chain_pem, head and file are required\n".to_vec());
            };
            let (Ok(head), Ok(file)) = (B64.decode(head), B64.decode(file)) else {
                return (400, b"head or file is not base64\n".to_vec());
            };
            let Some(mut m) = decode(&head) else {
                return (400, b"the head does not decode\n".to_vec());
            };
            if m.channel != channel {
                return (400, b"the head is for another channel\n".to_vec());
            }
            m.chain = pem_chain(&chain.replace("\\n", "\n"));
            match d.inject(m, file, now) {
                Ok(()) => (201, b"accepted\n".to_vec()),
                Err(e) => (422, format!("{e}\n").into_bytes()),
            }
        }
        _ => (405, b"GET head or POST only\n".to_vec()),
    }
}

// [@ANCHOR: hams_net_local_publish_serve]
/// Answer every connection waiting on `listener` (non-blocking); each gets two seconds to send its request.
pub fn serve<I: Installer>(listener: &TcpListener, d: &mut Daemon<I>, now: u64) {
    while let Ok((mut c, _)) = listener.accept() {
        if c.set_nonblocking(false).is_err()
            || c.set_read_timeout(Some(Duration::from_secs(2))).is_err()
        {
            continue;
        }
        let (status, body) = answer(&mut c, d, now);
        let reason = match status {
            200 => "OK",
            201 => "Created",
            404 => "Not Found",
            _ => "Refused",
        };
        let _ = c.write_all(
            format!(
                "HTTP/1.0 {status} {reason}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )
            .as_bytes(),
        );
        let _ = c.write_all(&body);
    }
}
