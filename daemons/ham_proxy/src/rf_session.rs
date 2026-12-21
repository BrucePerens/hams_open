//! The RF link session (docs/design/RF_LINK_CALLSIGN_SESSION.md): two Hamlink stations that are neighbours on a radio link exchange the
//! small signed relay messages inside an integrity-only TLS session in which both sides present a callsign certificate. Nothing is
//! encrypted (HAM-0003). The peer's callsign is the one in its certificate (the rule of [`require_callsign_cert`], checked inside the
//! handshake by [`ham_acceptor_mutual`] and [`station_connector`]); the first frame of each side repeats it and a mismatch closes the
//! session. Frames are a 4-byte big-endian length and one JSON object of at most 64 KiB.

use crate::callsign_cert::require_callsign_cert;
use crate::{require_integrity_only, ProxyError};
use openssl::ssl::{SslAcceptor, SslConnector, SslStream};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The hello frame's protocol name.
pub const HELLO: &str = "hamlink-rf/1";
/// Largest frame body.
pub const MAX_FRAME: usize = 64 * 1024;
/// Most RF sessions open at once.
pub const MAX_RF_SESSIONS: usize = 8;
/// A session with no byte for this long is closed.
pub const IDLE: Duration = Duration::from_secs(60);
/// Identification interval while a session is open (47 CFR 97.119).
pub const ID_INTERVAL: Duration = Duration::from_secs(600);

static OPEN: AtomicUsize = AtomicUsize::new(0);

// [@ANCHOR: ham_proxy_rf_slot]
/// One of the [`MAX_RF_SESSIONS`] places; given back on drop.
struct RfSlot(());
impl RfSlot {
    fn take() -> Option<Self> {
        OPEN.fetch_update(Relaxed, Relaxed, |n| (n < MAX_RF_SESSIONS).then_some(n + 1))
            .ok()
            .map(|_| RfSlot(()))
    }
}
impl Drop for RfSlot {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Relaxed);
    }
}

fn refuse<T>(why: &str) -> Result<T, ProxyError> {
    Err(ProxyError::Tls(format!("rf session refused: {why}")))
}

/// `YYYY-MM-DDTHH:MM:SSZ` for the current time (the station identification record's stamp).
fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Whether a frame carries something the relay never writes: a password, passphrase, secret or private key.
fn carries_secret(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.iter().any(|(k, v)| {
            let k = k.to_ascii_lowercase();
            ["password", "passphrase", "secret", "private_key", "privkey"]
                .iter()
                .any(|bad| k.contains(bad))
                || carries_secret(v)
        }),
        Value::Array(a) => a.iter().any(carries_secret),
        Value::String(s) => s.contains("PRIVATE KEY"),
        _ => false,
    }
}

// [@ANCHOR: ham_proxy_rf_session]
/// An open RF session: the peer's certificate has been checked and the hello frames agree.
pub struct RfSession {
    stream: SslStream<TcpStream>,
    own: String,
    peer: String,
    last_id: Instant,
    log: Vec<String>,
    _slot: RfSlot,
}

impl RfSession {
    // [@ANCHOR: ham_proxy_rf_session_open]
    /// After a completed handshake: refuse an encrypting suite, take the callsign from the peer certificate, exchange the hello frames.
    fn open(mut stream: SslStream<TcpStream>, own: &str, slot: RfSlot) -> Result<Self, ProxyError> {
        require_integrity_only(&stream)?;
        let peer = match stream.ssl().peer_certificate() {
            Some(c) => require_callsign_cert(&c)?,
            None => return refuse("no peer certificate"),
        };
        let tcp = stream.get_ref();
        tcp.set_read_timeout(Some(IDLE))?;
        tcp.set_write_timeout(Some(IDLE))?;
        let own = own.to_ascii_uppercase();
        write_frame(&mut stream, &json!({"hello": HELLO, "callsign": own}))?;
        let hello = read_frame(&mut stream)?;
        if hello["hello"] != HELLO || hello["callsign"].as_str() != Some(peer.as_str()) {
            return refuse("hello does not match the certificate");
        }
        let mut s = RfSession {
            stream,
            log: vec![format!("{} {own} -> {peer} session open", utc_now())],
            own,
            peer,
            last_id: Instant::now(),
            _slot: slot,
        };
        s.log.shrink_to_fit();
        Ok(s)
    }

    // [@ANCHOR: ham_proxy_rf_session_accept]
    /// Accept a neighbour on `tcp` with an acceptor from [`crate::callsign_cert::ham_acceptor_mutual`]; `own` is this station's callsign.
    pub fn accept(acc: &SslAcceptor, tcp: TcpStream, own: &str) -> Result<Self, ProxyError> {
        let Some(slot) = RfSlot::take() else {
            return refuse("too many RF sessions");
        };
        tcp.set_read_timeout(Some(IDLE))?;
        tcp.set_write_timeout(Some(IDLE))?;
        Self::open(acc.accept(tcp)?, own, slot)
    }

    // [@ANCHOR: ham_proxy_rf_session_connect]
    /// Connect to a neighbour on `tcp` with a connector from [`crate::callsign_cert::station_connector`]. The certificate's callsign is the
    /// identity, so no host name is checked.
    pub fn connect(conn: &SslConnector, tcp: TcpStream, own: &str) -> Result<Self, ProxyError> {
        let Some(slot) = RfSlot::take() else {
            return refuse("too many RF sessions");
        };
        tcp.set_read_timeout(Some(IDLE))?;
        tcp.set_write_timeout(Some(IDLE))?;
        let mut cfg = conn.configure()?;
        cfg.set_verify_hostname(false);
        cfg.set_use_server_name_indication(false);
        Self::open(cfg.connect("", tcp)?, own, slot)
    }

    /// The peer's callsign, from its certificate.
    pub fn peer(&self) -> &str {
        &self.peer
    }

    // [@ANCHOR: ham_proxy_rf_session_send]
    /// Send one message (a JSON object).
    pub fn send(&mut self, v: &Value) -> Result<(), ProxyError> {
        if carries_secret(v) {
            return refuse("frame carries a secret");
        }
        write_frame(&mut self.stream, v)
    }

    // [@ANCHOR: ham_proxy_rf_session_recv]
    /// The next message from the peer. Identification frames (`{"id":...}`) are recorded and not returned. An invalid frame, one that
    /// carries a secret, or 60 idle seconds is an error; the caller drops the session.
    pub fn recv(&mut self) -> Result<Value, ProxyError> {
        loop {
            let v = read_frame(&mut self.stream)?;
            if carries_secret(&v) {
                return refuse("frame carries a secret");
            }
            if let Some(id) = v.get("id").and_then(Value::as_str) {
                if id != self.peer {
                    return refuse("identification differs from the certificate");
                }
                self.log
                    .push(format!("{} {} identifies", utc_now(), self.peer));
                continue;
            }
            return Ok(v);
        }
    }

    // [@ANCHOR: ham_proxy_rf_session_identify_due]
    /// Send this station's identification when [`ID_INTERVAL`] has passed since the last one; the caller calls it from its loop.
    pub fn identify_due(&mut self) -> Result<(), ProxyError> {
        if self.last_id.elapsed() >= ID_INTERVAL {
            self.identify()?;
        }
        Ok(())
    }

    fn identify(&mut self) -> Result<(), ProxyError> {
        write_frame(&mut self.stream, &json!({"id": self.own}))?;
        self.last_id = Instant::now();
        self.log
            .push(format!("{} {} identifies", utc_now(), self.own));
        Ok(())
    }

    // [@ANCHOR: ham_proxy_rf_session_close]
    /// Identify, as the end of a contact requires, and shut the session down.
    pub fn close(mut self) -> Vec<String> {
        let _ = self.identify();
        self.log.push(format!(
            "{} {} -> {} session closed",
            utc_now(),
            self.own,
            self.peer
        ));
        let _ = self.stream.shutdown();
        std::mem::take(&mut self.log)
    }

    /// The station identification records made so far (drained).
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }
}

fn write_frame<W: Write>(w: &mut W, v: &Value) -> Result<(), ProxyError> {
    let body = serde_json::to_vec(v).map_err(|e| ProxyError::Tls(e.to_string()))?;
    if body.len() > MAX_FRAME {
        return refuse("frame too long");
    }
    let mut out = u32::try_from(body.len())
        .unwrap_or(0)
        .to_be_bytes()
        .to_vec();
    out.extend_from_slice(&body);
    w.write_all(&out)?;
    w.flush()?;
    Ok(())
}

fn read_frame<R: Read>(r: &mut R) -> Result<Value, ProxyError> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_be_bytes(len) as usize;
    if n > MAX_FRAME {
        return refuse("frame too long");
    }
    let mut body = vec![0u8; n];
    r.read_exact(&mut body)?;
    match serde_json::from_slice::<Value>(&body) {
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => refuse("frame is not a JSON object"),
    }
}

// [@ANCHOR: ham_proxy_rf_session_frames]
/// Frame codec on any stream, for tests and fuzzing: a 4-byte big-endian length, then one JSON object.
#[doc(hidden)]
pub fn frame_roundtrip(v: &Value) -> Result<Value, ProxyError> {
    let mut buf = Vec::new();
    write_frame(&mut buf, v)?;
    read_frame(&mut buf.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_most_eight_sessions_hold_a_place() {
        // Tests [@ANCHOR: ham_proxy_rf_session]
        // Tests [@ANCHOR: ham_proxy_rf_slot]
        let held: Vec<RfSlot> = (0..MAX_RF_SESSIONS)
            .filter_map(|_| RfSlot::take())
            .collect();
        assert_eq!(held.len(), MAX_RF_SESSIONS);
        assert!(RfSlot::take().is_none());
        drop(held);
        assert!(RfSlot::take().is_some());
    }

    #[test]
    fn frames_are_length_prefixed_json_objects_up_to_64_kib() {
        // Tests [@ANCHOR: ham_proxy_rf_session_frames]
        let v = json!({"a": 1});
        assert_eq!(frame_roundtrip(&v).unwrap(), v);
        let mut big = Vec::new();
        assert!(write_frame(&mut big, &json!({"x": "a".repeat(MAX_FRAME)})).is_err());
        assert!(read_frame(&mut [0u8, 1, 0, 1, 0].as_slice()).is_err());
        assert!(read_frame(&mut [0u8, 0, 0, 2, b'[', b']'].as_slice()).is_err());
        assert!(read_frame(&mut [0u8, 0, 0, 3, b'n', b'o', b'!'].as_slice()).is_err());
        assert!(read_frame(&mut [0u8, 0, 0, 9, b'{'].as_slice()).is_err());
    }

    #[test]
    fn the_stamp_is_utc_iso() {
        let s = utc_now();
        assert_eq!(s.len(), 20);
        assert!(s.starts_with("20") && s.ends_with('Z'));
    }
}
