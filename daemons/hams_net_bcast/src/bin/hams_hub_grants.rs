//! `hams_hub_grants FILE add --block PREFIX CALL PREFIX60 | remove PREFIX60 | list | publish --call HUB --key KEY.pem --chain CHAIN.pem --server HOST:PORT`
//! A hub operator's grant list: edits the canonical `hamlink-grants` file (created by the first add). Removing a line revokes the grant.
//! `publish` signs FILE with the operator's member certificate key (PKCS#8 PEM) and posts it with the certificate chain (leaf first,
//! then the three CAs) to `POST /bcast/<channel>` of the channel (HUB, "hamlink-grants") on plain HTTP; the seq is the server's
//! current head plus one (1 when the channel is new).

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use hams_net_bcast::routing::{
    canonical_grant_list, grant_add, grant_remove, parse_grant_list, sign_grant_head, Prefix,
    GRANTS_CHANNEL,
};
use hams_net_bcast::{channel_id, decode, encode, sha256};
use p256::ecdsa::SigningKey;
use p256::pkcs8::DecodePrivateKey;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;

const USAGE: &str = "usage: hams_hub_grants FILE add --block PREFIX CALL PREFIX60 | remove PREFIX60 | list | publish --call HUB --key KEY.pem --chain CHAIN.pem --server HOST:PORT";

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

// [@ANCHOR: hams_net_hub_grants_publish]
/// Sign `list` as `call`'s grant channel and post it; the server's answer is the result.
fn publish(
    list: &[u8],
    call: &str,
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
    let id: String = channel_id(call, GRANTS_CHANNEL)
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
    let m = sign_grant_head(&key, sha256(&leaf), call, seq, now, list);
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

// [@ANCHOR: hams_net_hub_grants_run]
fn run(args: &[String]) -> Result<String, String> {
    let [file, cmd, rest @ ..] = args else {
        return Err(USAGE.into());
    };
    let path = Path::new(file);
    let mut g = match std::fs::read(path) {
        Ok(b) => {
            parse_grant_list(&b).map_err(|e| format!("{file}: line {}: {}", e.line, e.reason))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => return Err(format!("{file}: {e}")),
    };
    let prefix = |s: &String| Prefix::parse(s).ok_or(format!("{s}: not a prefix"));
    let note = match (cmd.as_str(), rest) {
        ("list", []) => {
            return Ok(String::from_utf8_lossy(&canonical_grant_list(&g)).into_owned());
        }
        ("add", [flag, block, call, p60]) if flag == "--block" => {
            let serial = grant_add(&mut g, &prefix(block)?, call, &prefix(p60)?)?;
            format!("granted {p60} to {call} as serial {serial}\n")
        }
        ("remove", [p60]) => {
            if !grant_remove(&mut g, &prefix(p60)?) {
                return Err(format!("{p60} is not granted"));
            }
            format!("revoked {p60}\n")
        }
        ("publish", [a, call, b, key, c, chain, d, server])
            if (a, b, c, d)
                == (
                    &"--call".into(),
                    &"--key".into(),
                    &"--chain".into(),
                    &"--server".into(),
                ) =>
        {
            if !path.exists() {
                return Err(format!("{file}: no such grant list"));
            }
            return publish(&canonical_grant_list(&g), call, key, chain, server);
        }
        _ => return Err(USAGE.into()),
    };
    std::fs::write(path, canonical_grant_list(&g)).map_err(|e| format!("{file}: {e}"))?;
    Ok(note)
}

// [@ANCHOR: hams_net_hub_grants_main]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(out) => print!("{out}"),
        Err(e) => {
            eprintln!("hams_hub_grants: {e}");
            std::process::exit(2);
        }
    }
}
