// SPDX-License-Identifier: AGPL-3.0-or-later
//! Plain-text (h2c) unary gRPC client over the `h2` crate.

use bytes::{Buf, Bytes};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::timeout;

// [@ANCHOR: starlink_dish_struct_error]
/// Everything that can go wrong talking to the dish.
#[derive(Debug)]
pub enum Error {
    /// TCP connect, HTTP/2 or timeout failure.
    Transport(String),
    /// The server answered with a non-zero grpc-status.
    Status(u32, String),
    /// The reply was not what the protocol promises.
    Protocol(String),
    /// The dish reported an error in its reply, or a safety rule refused the request.
    Refused(String),
}

impl std::fmt::Display for Error {
    // [@ANCHOR: starlink_dish_grpc_error_display]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Transport(m) => write!(f, "transport: {m}"),
            Error::Status(c, m) => write!(f, "grpc status {c}: {m}"),
            Error::Protocol(m) => write!(f, "protocol: {m}"),
            Error::Refused(m) => write!(f, "refused: {m}"),
        }
    }
}

impl std::error::Error for Error {}

fn tr<E: std::fmt::Display>(e: E) -> Error {
    Error::Transport(e.to_string())
}

/// Call `path` on `addr` with one request message; returns every reply message of the stream.
/// `limit` bounds the whole call (connect, request, reply).
// [@ANCHOR: starlink_dish_grpc_call]
pub async fn call(
    addr: &str,
    path: &str,
    request: &[u8],
    limit: Duration,
) -> Result<Vec<Vec<u8>>, Error> {
    timeout(limit, call_inner(addr, path, request))
        .await
        .map_err(|_| Error::Transport(format!("timed out after {limit:?}")))?
}

// [@ANCHOR: starlink_dish_grpc_call_inner]
async fn call_inner(addr: &str, path: &str, request: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let tcp = TcpStream::connect(addr).await.map_err(tr)?;
    let (mut send, conn) = h2::client::handshake(tcp).await.map_err(tr)?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    send = send.ready().await.map_err(tr)?;
    let req = http::Request::builder()
        .method("POST")
        .uri(format!("http://{addr}{path}"))
        .header("content-type", "application/grpc")
        .header("te", "trailers")
        .body(())
        .map_err(tr)?;
    let (resp, mut body) = send.send_request(req, false).map_err(tr)?;
    let mut framed = Vec::with_capacity(request.len() + 5);
    framed.push(0);
    framed.extend_from_slice(&(request.len() as u32).to_be_bytes());
    framed.extend_from_slice(request);
    body.send_data(Bytes::from(framed), true).map_err(tr)?;
    let resp = resp.await.map_err(tr)?;
    let header_status = grpc_status(resp.headers());
    let mut rx = resp.into_body();
    let mut data = Vec::new();
    while let Some(chunk) = rx.data().await {
        let chunk = chunk.map_err(tr)?;
        let _ = rx.flow_control().release_capacity(chunk.len());
        data.extend_from_slice(&chunk);
    }
    let trailer_status = match rx.trailers().await.map_err(tr)? {
        Some(t) => grpc_status(&t),
        None => None,
    };
    if let Some((code, msg)) = trailer_status.or(header_status) {
        if code != 0 {
            return Err(Error::Status(code, msg));
        }
    }
    unframe(&data)
}

// [@ANCHOR: starlink_dish_grpc_status]
fn grpc_status(h: &http::HeaderMap) -> Option<(u32, String)> {
    let code = h.get("grpc-status")?.to_str().ok()?.parse().ok()?;
    let msg = h
        .get("grpc-message")
        .and_then(|m| m.to_str().ok())
        .unwrap_or("")
        .to_string();
    Some((code, msg))
}

/// Split a gRPC body into its messages (5-byte frame headers; compression is refused).
// [@ANCHOR: starlink_dish_grpc_unframe]
fn unframe(data: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let mut b = Bytes::copy_from_slice(data);
    let mut out = Vec::new();
    while b.has_remaining() {
        if b.remaining() < 5 {
            return Err(Error::Protocol("truncated frame header".into()));
        }
        let compressed = b.get_u8();
        let len = b.get_u32() as usize;
        if compressed != 0 {
            return Err(Error::Protocol("compressed reply".into()));
        }
        if b.remaining() < len {
            return Err(Error::Protocol("truncated frame".into()));
        }
        out.push(b.split_to(len).to_vec());
    }
    Ok(out)
}
