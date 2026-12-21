//! The RF link session between two Hamlink stations (design: `docs/design/RF_LINK_CALLSIGN_SESSION.md` of hams_com): mutual
//! integrity-only TLS with callsign certificates on both sides (the handshake of [`crate::callsign_cert`]), then length-prefixed JSON
//! frames. The peer's callsign comes from its certificate, never from a message; a `hello` frame must repeat it; identification frames
//! go out every ten minutes and at close (47 CFR 97.119). Nothing here is encrypted.

use crate::callsign_cert::require_callsign_cert;
use crate::{limit_idle, require_integrity_only, ProxyError};
use openssl::ssl::{SslAcceptor, SslConnector, SslStream};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Largest frame body, bytes.
pub const MAX_FRAME: usize = 64 * 1024;
/// Most RF sessions open at once.
pub const MAX_RF_SESSIONS: usize = 8;
/// Seconds between identification frames.
pub const ID_INTERVAL_SECS: u64 = 600;
/// The protocol name carried in the `hello` frame.
pub const HELLO: &str = "hamlink-rf/1";

static OPEN_RF: AtomicUsize = AtomicUsize::new(0);

/// Object keys that mark a frame as carrying a secret; such a frame is never sent and closes the session when received.
const SECRET_KEYS: [&str; 5] = [
    "password",
    "passphrase",
    "secret",
    "secret_key",
    "private_key",
];

fn bad(why: &str) -> ProxyError {
    ProxyError::Tls(format!("rf session: {why}"))
}

// [@ANCHOR: ham_proxy_rf_carries_secret]
fn carries_secret(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.iter().any(|(k, x)| {
            SECRET_KEYS.contains(&k.to_ascii_lowercase().as_str()) || carries_secret(x)
        }),
        Value::Array(a) => a.iter().any(carries_secret),
        _ => false,
    }
}

// [@ANCHOR: ham_proxy_rf_session]
/// One open RF session with a neighbour whose certificate passed the callsign rule and whose hello matched it.
pub struct RfSession {
    tls: SslStream<TcpStream>,
    peer: String,
    chain_pem: String,
    me: String,
    last_id: Instant,
    log: Vec<String>,
    _slot: RfSlot,
}

// [@ANCHOR: ham_proxy_rf_slot]
/// One of the [`MAX_RF_SESSIONS`] places; given back on drop, also when the handshake fails.
struct RfSlot;

impl Drop for RfSlot {
    fn drop(&mut self) {
        OPEN_RF.fetch_sub(1, Ordering::Relaxed);
    }
}

// [@ANCHOR: ham_proxy_rf_utc]
/// The current UTC time as text, for the identification records.
fn utc_now() -> String {
    openssl::asn1::Asn1Time::days_from_now(0)
        .map(|t| t.to_string())
        .unwrap_or_default()
}

// [@ANCHOR: ham_proxy_rf_accept]
/// Serve the TLS side: complete the handshake on `tcp` with `acceptor` (from `ham_acceptor_mutual`), check the suite, then exchange hellos.
/// `me` is this station's callsign.
pub fn accept(acceptor: &SslAcceptor, tcp: TcpStream, me: &str) -> Result<RfSession, ProxyError> {
    let slot = take_slot()?;
    limit_idle(&tcp)?;
    let tls = acceptor.accept(tcp)?;
    start(tls, me, slot)
}

// [@ANCHOR: ham_proxy_rf_connect]
/// Connect side: handshake with `connector` (from `station_connector`), check the suite, then exchange hellos.
pub fn connect(
    connector: &SslConnector,
    tcp: TcpStream,
    me: &str,
) -> Result<RfSession, ProxyError> {
    let slot = take_slot()?;
    limit_idle(&tcp)?;
    // Station certificates from the relay CA carry no host name (peers on the RF leg are identified by callsign, which the connector's
    // verify callback has already required), so neither the name nor SNI is used.
    let mut cfg = connector.configure()?;
    cfg.set_verify_hostname(false);
    cfg.set_use_server_name_indication(false);
    let tls = cfg.connect("", tcp)?;
    start(tls, me, slot)
}

// [@ANCHOR: ham_proxy_rf_take_slot]
fn take_slot() -> Result<RfSlot, ProxyError> {
    let slot = RfSlot;
    if OPEN_RF.fetch_add(1, Ordering::Relaxed) >= MAX_RF_SESSIONS {
        drop(slot);
        return Err(bad("too many RF sessions"));
    }
    Ok(slot)
}

// [@ANCHOR: ham_proxy_rf_start]
/// Common tail of both sides.
fn start(tls: SslStream<TcpStream>, me: &str, slot: RfSlot) -> Result<RfSession, ProxyError> {
    require_integrity_only(&tls)?;
    let cert = tls
        .ssl()
        .peer_certificate()
        .ok_or_else(|| bad("no peer certificate"))?;
    let peer = require_callsign_cert(&cert)?;
    let chain_pem = presented_chain_pem(&tls, &cert)?;
    let mut s = RfSession {
        tls,
        peer,
        chain_pem,
        me: me.to_ascii_uppercase(),
        last_id: Instant::now(),
        log: Vec::new(),
        _slot: slot,
    };
    s.write_frame(&json!({"hello": HELLO, "callsign": s.me}))?;
    let hello = s.read_frame()?;
    if hello.get("hello").and_then(Value::as_str) != Some(HELLO)
        || hello
            .get("callsign")
            .and_then(Value::as_str)
            .map(str::to_ascii_uppercase)
            .as_deref()
            != Some(s.peer.as_str())
    {
        return Err(bad("hello does not match the certificate"));
    }
    s.log
        .push(format!("{} {} -> {} session open", utc_now(), s.me, s.peer));
    Ok(s)
}

// [@ANCHOR: ham_proxy_rf_presented_chain_pem]
/// The peer's leaf then the certificates it sent after it (a server-side OpenSSL chain omits the leaf, a client-side one holds it), as PEM.
fn presented_chain_pem(
    tls: &SslStream<TcpStream>,
    leaf: &openssl::x509::X509,
) -> Result<String, ProxyError> {
    let leaf_der = leaf.to_der()?;
    let mut out = String::from_utf8_lossy(&leaf.to_pem()?).into_owned();
    if let Some(chain) = tls.ssl().peer_cert_chain() {
        for c in chain {
            if c.to_der()? != leaf_der {
                out.push_str(&String::from_utf8_lossy(&c.to_pem()?));
            }
        }
    }
    Ok(out)
}

impl RfSession {
    // [@ANCHOR: ham_proxy_rf_peer_chain_pem]
    /// The certificates the neighbour presented in the handshake, leaf first, as PEM; the caller checks them against its own roots and lists.
    pub fn peer_chain_pem(&self) -> &str {
        &self.chain_pem
    }

    /// The neighbour's callsign, from its certificate.
    pub fn peer_callsign(&self) -> &str {
        &self.peer
    }

    /// The station identification records so far (`UTC CALLSIGN -> CALLSIGN session open`, `... id sent`, `... id from`).
    pub fn records(&self) -> &[String] {
        &self.log
    }

    // [@ANCHOR: ham_proxy_rf_write_frame]
    fn write_frame(&mut self, v: &Value) -> Result<(), ProxyError> {
        let body = serde_json::to_vec(v).map_err(|e| bad(&e.to_string()))?;
        if body.len() > MAX_FRAME {
            return Err(bad("frame too large"));
        }
        let mut out = u32::try_from(body.len())
            .map_err(|_| bad("frame too large"))?
            .to_be_bytes()
            .to_vec();
        out.extend_from_slice(&body);
        self.tls.write_all(&out)?;
        self.tls.flush()?;
        Ok(())
    }

    // [@ANCHOR: ham_proxy_rf_read_frame]
    fn read_frame(&mut self) -> Result<Value, ProxyError> {
        let mut len = [0u8; 4];
        self.tls.read_exact(&mut len)?;
        let n = u32::from_be_bytes(len) as usize;
        if n > MAX_FRAME {
            return Err(bad("frame too large"));
        }
        let mut body = vec![0u8; n];
        self.tls.read_exact(&mut body)?;
        let v: Value = serde_json::from_slice(&body).map_err(|_| bad("frame is not JSON"))?;
        if !v.is_object() || carries_secret(&v) {
            return Err(bad("frame is not an object, or carries a secret"));
        }
        Ok(v)
    }

    // [@ANCHOR: ham_proxy_rf_send]
    /// Send one relay message (a JSON object). A message that carries a secret is refused locally.
    pub fn send(&mut self, msg: &Value) -> Result<(), ProxyError> {
        if !msg.is_object() || carries_secret(msg) {
            return Err(bad("not an object, or carries a secret"));
        }
        self.write_frame(msg)
    }

    // [@ANCHOR: ham_proxy_rf_recv]
    /// The next relay message. Identification frames are recorded and consumed (one naming another callsign closes the session);
    /// invalid, oversized or secret-bearing frames and an idle timeout are errors, after which the session must be dropped.
    pub fn recv(&mut self) -> Result<Value, ProxyError> {
        loop {
            let v = self.read_frame()?;
            if let Some(id) = v.get("id").and_then(Value::as_str) {
                if !id.eq_ignore_ascii_case(&self.peer) {
                    return Err(bad("identification names another callsign"));
                }
                self.log.push(format!("{} {} id", utc_now(), self.peer));
                continue;
            }
            return Ok(v);
        }
    }

    // [@ANCHOR: ham_proxy_rf_identify]
    /// Send an identification frame if `now` is ten minutes or more after the last one; true when one was sent.
    pub fn identify_if_due(&mut self, now: Instant) -> Result<bool, ProxyError> {
        if now.saturating_duration_since(self.last_id) < Duration::from_secs(ID_INTERVAL_SECS) {
            return Ok(false);
        }
        self.identify()?;
        self.last_id = now;
        Ok(true)
    }

    // [@ANCHOR: ham_proxy_rf_identify_now]
    fn identify(&mut self) -> Result<(), ProxyError> {
        let id = self.me.clone();
        self.write_frame(&json!({"id": id}))?;
        self.log.push(format!("{} {} id sent", utc_now(), self.me));
        Ok(())
    }

    // [@ANCHOR: ham_proxy_rf_close]
    /// End the session: a final identification frame, then the TLS shutdown.
    pub fn close(mut self) -> Result<(), ProxyError> {
        self.identify()?;
        let _ = self.tls.shutdown();
        Ok(())
    }
}
