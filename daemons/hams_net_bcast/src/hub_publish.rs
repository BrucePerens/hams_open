//! The hub operator's publish step shared by `hams_hub_grants` and `hams_hub_issue`: sign a list as the head of one of the hub's own channels
//! with the operator's member certificate key and post it, with the certificate chain, to `POST /bcast/<channel>` on plain HTTP.

use crate::{channel_id, decode, encode, sha256, Message};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use p256::ecdsa::SigningKey;
use p256::pkcs8::DecodePrivateKey;
use std::io::{Read, Write};
use std::net::TcpStream;

// [@ANCHOR: hams_net_hub_grants_http]
/// One HTTP/1.0 request (so the reply is never chunked); the status and the body.
fn http(server: &str, req: &str, body: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let host = server.split(':').next().unwrap_or(server);
    let mut c = TcpStream::connect(server).map_err(|e| format!("{server}: {e}"))?;
    let head = format!(
        "{req} HTTP/1.0\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let mut reply = Vec::new();
    c.write_all(head.as_bytes())
        .and_then(|()| c.write_all(body))
        .and_then(|()| c.read_to_end(&mut reply))
        .map_err(|e| format!("{server}: {e}"))?;
    let at = reply
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or(format!("{server}: no HTTP reply"))?;
    let status = String::from_utf8_lossy(&reply[..at])
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or(format!("{server}: bad HTTP status line"))?;
    Ok((status, reply[at + 4..].to_vec()))
}

// [@ANCHOR: hams_net_struct_sign_head]
/// `fn(key, certificate fingerprint, hub, seq, issued_at, list)`: signs a head of one channel.
pub type SignHead = fn(&SigningKey, [u8; 32], &str, u64, u64, &[u8]) -> Message;

// [@ANCHOR: hams_net_hub_grants_publish]
/// Sign `list` as `call`'s channel `channel` with `sign` and post it; the server's answer is the result.
pub fn publish(
    list: &[u8],
    call: &str,
    channel: &str,
    sign: SignHead,
    key: &str,
    chain: &str,
    server: &str,
) -> Result<String, String> {
    let key_pem = std::fs::read_to_string(key).map_err(|e| format!("{key}: {e}"))?;
    let key = SigningKey::from_pkcs8_pem(&key_pem).map_err(|e| format!("{key}: {e}"))?;
    let chain_pem = std::fs::read_to_string(chain).map_err(|e| format!("{chain}: {e}"))?;
    let leaf = chain_pem
        .split("-----BEGIN CERTIFICATE-----")
        .nth(1)
        .and_then(|b| b.split("-----END CERTIFICATE-----").next())
        .map(|b| b.split_whitespace().collect::<String>())
        .and_then(|b| B64.decode(b).ok())
        .ok_or(format!("{chain}: no certificate"))?;
    let id: String = channel_id(call, channel)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let (status, head) = http(server, &format!("GET /bcast/{id}/head"), b"")?;
    let seq = match status {
        200 => {
            decode(&head)
                .ok_or("the server's head does not decode")?
                .seq
                + 1
        }
        404 => 1,
        s => return Err(format!("GET head: HTTP {s}")),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    let m = sign(&key, sha256(&leaf), call, seq, now, list);
    let body = format!(
        "{{\"chain_pem\":\"{}\",\"head\":\"{}\",\"file\":\"{}\"}}",
        chain_pem.replace('\r', "").replace('\n', "\\n"),
        B64.encode(encode(&m)),
        B64.encode(list)
    );
    let (status, reply) = http(server, &format!("POST /bcast/{id}"), body.as_bytes())?;
    let reply = String::from_utf8_lossy(&reply).trim().to_string();
    if status == 201 {
        Ok(format!("published seq {seq}: {reply}\n"))
    } else {
        Err(format!("HTTP {status}: {reply}"))
    }
}
