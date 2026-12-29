//! Ham-side proxy prototype. The ham side speaks integrity-only TLS (RFC 9150 `TLS_SHA256_SHA256` or `TLS_SHA384_SHA384`, TLS 1.3 only):
//! authenticated and integrity-protected, not encrypted. A loopback-only plain-HTTP listener (`serve_one_loopback`) serves the browser
//! helper on the same machine, which cannot select TLS 1.3 suites. The site side is ordinary verified TLS.
//! Half-duplex request/response relay: one request head (no body) is read from the ham, sent to the site, and the
//! response is streamed back until the site closes. A prototype for measuring, not a finished proxy.

mod body;
pub mod callsign_cert;
pub mod crypto;
pub mod dane;
pub mod indicator;
pub mod lan;
pub mod login;
pub mod member_local;
pub mod policy;
pub mod resolve;
pub mod rf_session;
pub mod session;
pub mod signed_list;

use openssl::error::ErrorStack;
use openssl::pkey::{PKey, Private};
use openssl::ssl::{
    SslAcceptor, SslConnector, SslContextBuilder, SslFiletype, SslMethod, SslStream, SslVerifyMode,
    SslVersion,
};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::Path;

/// Suites a ham-side link may negotiate. Anything else is refused after the handshake.
pub const INTEGRITY_ONLY_SUITES: [&str; 2] = ["TLS_SHA256_SHA256", "TLS_SHA384_SHA384"];
/// The "suite" the station-ID log names for a flow that came in over the loopback plain-HTTP listener (no radio hop).
pub const LOOPBACK_LINK: &str = "LOOPBACK";
const TLS13_SUITES: &str = "TLS_SHA256_SHA256:TLS_SHA384_SHA384";
pub(crate) const MAX_HEAD: usize = 65536;
/// Most connections served at once; the listeners drop the rest (a thread each is the cost).
pub const MAX_CONNECTIONS: usize = 256;
static IDLE_SECS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(60);
static OPEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

// [@ANCHOR: ham_proxy_asn1_unix]
/// An `Asn1Time` for unix time `t`; `None` before 1970 or past the year 9999.
///
/// Not `Asn1Time::from_unix`: it passes `libc::time_t`, which the libc crate makes 32 bits on 32-bit musl, while the musl that
/// OpenWrt builds OpenSSL with has a 64-bit `time_t`. The time crosses as text instead.
pub fn asn1_unix(t: i64) -> Option<openssl::asn1::Asn1Time> {
    let secs = u64::try_from(t).ok().filter(|s| *s <= 253_402_300_799)?;
    // days to year, month, day: Howard Hinnant's civil_from_days, for days from 1970 on
    let z = secs / 86_400 + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    let (h, m, s) = (secs / 3600 % 24, secs / 60 % 60, secs % 60);
    openssl::asn1::Asn1Time::from_str_x509(&format!(
        "{year:04}{month:02}{day:02}{h:02}{m:02}{s:02}Z"
    ))
    .ok()
}

// [@ANCHOR: ham_proxy_set_idle_timeout]
/// Seconds a connection may sit without a byte arriving or leaving before it is dropped (default 60).
pub fn set_idle_timeout(secs: u64) {
    IDLE_SECS.store(
        u32::try_from(secs).unwrap_or(u32::MAX).max(1),
        std::sync::atomic::Ordering::Relaxed,
    );
}

// [@ANCHOR: ham_proxy_limit_idle]
/// Put the idle timeout on both directions of `tcp`, so a client or site that stalls cannot hold a thread forever.
pub(crate) fn limit_idle(tcp: &TcpStream) -> io::Result<()> {
    let d = Some(std::time::Duration::from_secs(u64::from(
        IDLE_SECS.load(std::sync::atomic::Ordering::Relaxed),
    )));
    tcp.set_read_timeout(d)?;
    tcp.set_write_timeout(d)
}

/// One of the [`MAX_CONNECTIONS`] connection slots; given back on drop.
// [@ANCHOR: ham_proxy_slot_struct]
pub struct Slot(());

impl Drop for Slot {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

// [@ANCHOR: ham_proxy_try_slot]
/// A connection slot, or `None` when [`MAX_CONNECTIONS`] connections are already being served.
pub fn try_slot() -> Option<Slot> {
    use std::sync::atomic::Ordering::Relaxed;
    (OPEN.fetch_add(1, Relaxed) < MAX_CONNECTIONS)
        .then_some(())
        .map(|()| Slot(()))
        .or_else(|| {
            OPEN.fetch_sub(1, Relaxed);
            None
        })
}
/// Pass as `site_addr` to serve any site the whitelist permits, taken from each request's `Host` (port 443): the central site gateway.
pub const GATEWAY: &str = "*";

// [@ANCHOR: ham_proxy_error]
/// Error from setting up or running the proxy.
#[derive(Debug)]
pub enum ProxyError {
    /// OpenSSL refused a setting, file or handshake.
    Tls(String),
    /// Socket error.
    Io(io::Error),
    /// The negotiated suite encrypts (or is unknown), so the ham link is refused.
    EncryptedLink(String),
    /// A `.ham` server's certificate is not pinned by any TLSA record (or there are none).
    NotPinned(String),
    /// The request head was too long or ended early.
    BadRequest,
    /// The destination is not on the site-gateway whitelist.
    NotWhitelisted(String),
    /// The loopback plain-HTTP listener was reached from a peer that is not on this machine.
    NotLoopback,
}

impl std::fmt::Display for ProxyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for ProxyError {}

impl From<ErrorStack> for ProxyError {
    fn from(e: ErrorStack) -> Self {
        ProxyError::Tls(e.to_string())
    }
}
impl From<io::Error> for ProxyError {
    fn from(e: io::Error) -> Self {
        ProxyError::Io(e)
    }
}
impl<S: std::fmt::Debug> From<openssl::ssl::HandshakeError<S>> for ProxyError {
    fn from(e: openssl::ssl::HandshakeError<S>) -> Self {
        ProxyError::Tls(format!("{e:?}"))
    }
}

// [@ANCHOR: ham_proxy_null_only]
fn null_only(b: &mut SslContextBuilder) -> Result<(), ErrorStack> {
    // TLS 1.3 only (HAM-0005 rule 1, HAM-0003): the RFC 9150 suites need OpenSSL 3.4 or newer, and an older one fails here.
    b.set_min_proto_version(Some(SslVersion::TLS1_3))?;
    b.set_cipher_list("DEFAULT:@SECLEVEL=0")?;
    b.set_ciphersuites(TLS13_SUITES)
}

// [@ANCHOR: ham_proxy_ham_acceptor]
/// Ham-side acceptor: offers only integrity-only suites.
pub fn ham_acceptor(cert: &Path, key: &Path) -> Result<SslAcceptor, ProxyError> {
    let mut b = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls_server())?;
    null_only(&mut b)?;
    b.set_certificate_chain_file(cert)?;
    b.set_private_key_file(key, SslFiletype::PEM)?;
    b.check_private_key()?;
    Ok(b.build())
}

// [@ANCHOR: ham_proxy_client_builder]
/// Client builder that offers only integrity-only suites.
pub(crate) fn ham_client_builder() -> Result<openssl::ssl::SslConnectorBuilder, ProxyError> {
    let mut b = SslConnector::builder(SslMethod::tls_client())?;
    null_only(&mut b)?;
    Ok(b)
}

// [@ANCHOR: ham_proxy_ham_connector]
/// Client-side connector that offers only integrity-only suites (used by tests and the ham client).
pub fn ham_connector(ca: &Path) -> Result<SslConnector, ProxyError> {
    let mut b = ham_client_builder()?;
    b.set_ca_file(ca)?;
    Ok(b.build())
}

// [@ANCHOR: ham_proxy_site_connector]
/// Site-side connector: ordinary verified TLS 1.2/1.3 with the default encrypting suites.
pub fn site_connector(ca: Option<&Path>) -> Result<SslConnector, ProxyError> {
    let mut b = SslConnector::builder(SslMethod::tls_client())?;
    if let Some(p) = ca {
        b.set_ca_file(p)?;
    }
    b.set_verify(SslVerifyMode::PEER);
    Ok(b.build())
}

// [@ANCHOR: ham_proxy_require_integrity_only]
/// Refuse a link whose negotiated suite encrypts.
pub fn require_integrity_only<S>(s: &SslStream<S>) -> Result<String, ProxyError> {
    let name = s
        .ssl()
        .current_cipher()
        .map(|c| c.name().to_string())
        .unwrap_or_default();
    if INTEGRITY_ONLY_SUITES.contains(&name.as_str()) {
        Ok(name)
    } else {
        Err(ProxyError::EncryptedLink(name))
    }
}

// [@ANCHOR: ham_proxy_unambiguous_head]
/// Whether every party will read `head` the same way: `METHOD /origin-form HTTP/1.x` (no absolute-form or `CONNECT` target), CRLF
/// line ends only, header names that are plain tokens (no `Host : x`, no folded lines) and exactly one `Host`. Anything else could
/// make the site see a different host or path than the whitelist checked.
fn unambiguous_head(head: &str) -> bool {
    let mut lines = head.trim_end_matches("\r\n").split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (first.next(), first.next(), first.next(), first.next())
    else {
        return false;
    };
    if method.is_empty()
        || !method.bytes().all(|c| c.is_ascii_uppercase())
        || !target.starts_with('/')
        || !version.starts_with("HTTP/1.")
    {
        return false;
    }
    let mut hosts = 0;
    for l in lines {
        let Some((name, _)) = l.split_once(':') else {
            return false;
        };
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            return false;
        }
        hosts += usize::from(name.eq_ignore_ascii_case("host"));
    }
    hosts == 1
        && !head
            .trim_end_matches("\r\n")
            .replace("\r\n", "")
            .contains(['\r', '\n'])
}

// [@ANCHOR: ham_proxy_origin_target]
/// The request target of a request head in origin form (path and query): what the integrity record is signed for. An
/// absolute-form target loses its scheme and authority; a head with no target gives "/".
fn origin_target(head: &[u8]) -> String {
    let head = String::from_utf8_lossy(head);
    let t = head
        .lines()
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .unwrap_or("/");
    match t.split_once("://") {
        Some((_, rest)) => rest
            .find('/')
            .map_or("/".to_string(), |i| rest[i..].to_string()),
        None => t.to_string(),
    }
}

// [@ANCHOR: ham_proxy_request_target]
/// (lower-case host without port, port (default 443), path) of a request head; `None` unless the host is a plain DNS name.
fn request_target(head: &str) -> Option<(String, String, String)> {
    if !unambiguous_head(head) {
        return None;
    }
    let path = head.lines().next()?.split(' ').nth(1)?.to_string();
    let auth = indicator::header(head, "host")?.trim().to_lowercase();
    let (host, port) = auth.rsplit_once(':').unwrap_or((auth.as_str(), "443"));
    let port = port.to_string();
    let host = host.trim_end_matches('.').to_string();
    let plain = !host.is_empty()
        && host.len() < 254
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-');
    (plain && port.bytes().all(|c| c.is_ascii_digit()) && !port.is_empty())
        .then_some((host, port, path))
}

#[cfg(test)]
mod fuzz_props;
#[cfg(test)]
mod head_tests;

// [@ANCHOR: ham_proxy_serve_one]
/// Serve one ham connection without signing (see [`serve_one_signed`]).
pub fn serve_one(
    tcp: TcpStream,
    acceptor: &SslAcceptor,
    site: &SslConnector,
    site_addr: &str,
    site_name: &str,
) -> Result<(), ProxyError> {
    serve_one_signed(tcp, acceptor, site, site_addr, site_name, None)
}

const MAX_HTML: usize = 8 * 1024 * 1024;

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// [@ANCHOR: ham_proxy_request_identity]
/// Ask the site for an unencoded body so HTML can be inspected.
fn request_identity(head: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(head);
    let mut lines: Vec<&str> = text
        .trim_end_matches("\r\n")
        .split("\r\n")
        .filter(|l| !l.to_ascii_lowercase().starts_with("accept-encoding:"))
        .collect();
    lines.push("Accept-Encoding: identity");
    let mut out = lines.join("\r\n").into_bytes();
    out.extend_from_slice(b"\r\n\r\n");
    out
}

// [@ANCHOR: ham_proxy_session_head]
/// The request head sent to the site: every client-supplied `X-Ham-*` header removed (so none can be spoofed)
/// and, for a verified session, `X-Ham-Callsign: CALL` added. A site that wants the member trusts only that header.
pub fn session_head(head: &str, who: Option<&str>) -> Vec<u8> {
    let mut lines: Vec<String> = head
        .trim_end_matches("\r\n")
        .split("\r\n")
        .filter(|l| {
            let name = l.split(':').next().unwrap_or("").trim();
            !name.to_ascii_lowercase().starts_with("x-ham-")
        })
        .map(str::to_string)
        .collect();
    if let Some(c) = who {
        lines.push(format!("X-Ham-Callsign: {c}"));
    }
    let mut out = lines.join("\r\n").into_bytes();
    out.extend_from_slice(b"\r\n\r\n");
    out
}

// [@ANCHOR: ham_proxy_http_response]
fn http_response(status: &str, extra: &[(&str, String)], body: &[u8]) -> Vec<u8> {
    let mut h = format!("HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n");
    for (k, v) in extra {
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    h.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    let mut out = h.into_bytes();
    out.extend_from_slice(body);
    out
}

// [@ANCHOR: ham_proxy_transform_html]
/// Turn a buffered HTML response into what the ham gets: banner exactly once, signed header, and a block page
/// if a password field would be sent in clear. `ts` is the unix time to sign.
pub fn transform_html(
    head: &str,
    body: &[u8],
    host: &str,
    target: &str,
    key: Option<&PKey<Private>>,
    ts: u64,
) -> Vec<u8> {
    let bad = || http_response("502 Bad Gateway", &[], indicator::BLOCK_PAGE.as_bytes());
    let chunked = indicator::header(head, "transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let body = if chunked {
        match indicator::dechunk(body) {
            Some(b) => b,
            None => return bad(),
        }
    } else {
        body.to_vec()
    };
    if indicator::header(head, "content-encoding")
        .is_some_and(|v| !v.eq_ignore_ascii_case("identity"))
    {
        return bad();
    }
    let (status, page) = if indicator::has_unhandled_password(&body) {
        (
            "403 Forbidden".to_string(),
            indicator::BLOCK_PAGE.as_bytes().to_vec(),
        )
    } else {
        let line = head.lines().next().unwrap_or("HTTP/1.1 200 OK");
        (
            line.split_once(' ').map_or("200 OK", |x| x.1).to_string(),
            indicator::inject(&body),
        )
    };
    let mut extra = Vec::new();
    if let Some(k) = key {
        if let Ok(v) = indicator::sign_header(k, host, target, ts, &page) {
            extra.push((indicator::HEADER, v));
        }
    }
    http_response(&status, &extra, &page)
}

fn is_html(head: &str) -> bool {
    indicator::header(head, "content-type").is_some_and(|v| {
        let v = v.to_ascii_lowercase();
        v.contains("text/html") || v.contains("application/xhtml+xml")
    })
}

// [@ANCHOR: ham_proxy_serve_one_signed]
/// Serve one ham connection: handshake (integrity-only), read the request head, relay it to `site_addr` over
/// verified TLS for `site_name`, and send the response back. HTML gets the indicator (and a signed header when
/// `key` is set) or a block page; every other response is streamed byte for byte.
pub fn serve_one_signed(
    tcp: TcpStream,
    acceptor: &SslAcceptor,
    site: &SslConnector,
    site_addr: &str,
    site_name: &str,
    key: Option<&PKey<Private>>,
) -> Result<(), ProxyError> {
    serve_one_login(tcp, acceptor, site, site_addr, site_name, key, None)
}

/// A login service for [`serve_one_login`]: the challenges the proxy minted and who verifies the answers.
pub type Login<'a> = (&'a login::Challenges, &'a dyn login::Verifier);

// [@ANCHOR: ham_proxy_serve_one_login]
/// As [`serve_one_signed`], and when `login` is set a request for `/.ham/login` is answered here (see [`login`])
/// instead of being relayed to the site.
pub fn serve_one_login(
    tcp: TcpStream,
    acceptor: &SslAcceptor,
    site: &SslConnector,
    site_addr: &str,
    site_name: &str,
    key: Option<&PKey<Private>>,
    login: Option<Login<'_>>,
) -> Result<(), ProxyError> {
    serve_one_policed(tcp, acceptor, site, site_addr, site_name, key, login, None)
}

// [@ANCHOR: ham_proxy_serve_one_policed]
/// As [`serve_one_login`], and with a `policy`: a `site_name` not on the whitelist is refused before any
/// upstream connection, and each permitted flow is written to the station-ID log with the negotiated suite.
#[allow(clippy::too_many_arguments)]
pub fn serve_one_policed(
    tcp: TcpStream,
    acceptor: &SslAcceptor,
    site: &SslConnector,
    site_addr: &str,
    site_name: &str,
    key: Option<&PKey<Private>>,
    login: Option<Login<'_>>,
    policy: Option<&policy::Policy>,
) -> Result<(), ProxyError> {
    limit_idle(&tcp)?;
    let ham = acceptor.accept(tcp)?;
    let suite = require_integrity_only(&ham)?;
    serve_ham(ham, &suite, site, site_addr, site_name, key, login, policy)
}

// [@ANCHOR: ham_proxy_serve_one_loopback]
/// As [`serve_one_policed`], for the browser helper on this machine: plain HTTP, accepted only from a loopback peer (the helper's
/// Python `ssl` cannot select the RFC 9150 suites). The station-ID log names the link [`LOOPBACK_LINK`].
pub fn serve_one_loopback(
    tcp: TcpStream,
    site: &SslConnector,
    site_addr: &str,
    site_name: &str,
    key: Option<&PKey<Private>>,
    login: Option<Login<'_>>,
    policy: Option<&policy::Policy>,
) -> Result<(), ProxyError> {
    if !tcp.peer_addr()?.ip().is_loopback() {
        return Err(ProxyError::NotLoopback);
    }
    limit_idle(&tcp)?;
    serve_ham(
        tcp,
        LOOPBACK_LINK,
        site,
        site_addr,
        site_name,
        key,
        login,
        policy,
    )
}

/// The ham-side stream's close: a TLS close_notify, or a plain socket shutdown.
trait HamLink: Read + Write {
    fn finish(&mut self);
}
impl HamLink for SslStream<TcpStream> {
    fn finish(&mut self) {
        self.shutdown().ok();
    }
}
impl HamLink for TcpStream {
    fn finish(&mut self) {
        TcpStream::shutdown(self, std::net::Shutdown::Both).ok();
    }
}

// [@ANCHOR: ham_proxy_serve_ham]
/// Everything after the ham-side handshake, for a TLS stream or a loopback plain one.
#[allow(clippy::too_many_arguments)]
fn serve_ham<H: HamLink>(
    mut ham: H,
    suite: &str,
    site: &SslConnector,
    site_addr: &str,
    site_name: &str,
    key: Option<&PKey<Private>>,
    login: Option<Login<'_>>,
    policy: Option<&policy::Policy>,
) -> Result<(), ProxyError> {
    let gateway = site_addr == GATEWAY;
    let mut head = Vec::new();
    let mut start = Vec::new();
    let (mut name, mut addr) = (site_name.to_string(), site_addr.to_string());
    if gateway {
        // Central site gateway: the site is the request's Host; the whitelist (host and path) is checked before any upstream connection.
        (head, start) = body::read_request(&mut ham)?;
        let (host, port, path) =
            request_target(&String::from_utf8_lossy(&head)).ok_or(ProxyError::BadRequest)?;
        // A gateway with no whitelist would be an open proxy: it permits nothing.
        if !policy.is_some_and(|p| p.permits(&host, &path)) {
            return Err(ProxyError::NotWhitelisted(host));
        }
        // Only HTTPS on 443 (a lab with `--allow-private-upstream` may use others): a whitelisted name must not become a
        // way to open arbitrary TCP ports on its host or on any `.ham` server.
        if port != "443" && !resolve::private_upstream_allowed() {
            return Err(ProxyError::NotWhitelisted(format!("{host}:{port}")));
        }
        addr = format!("{host}:{port}");
        name = host;
    } else if let Some(p) = policy {
        if !p.permits(site_name, "/") {
            return Err(ProxyError::NotWhitelisted(site_name.to_string()));
        }
    }
    if let Some(p) = policy {
        p.record(now(), &name, suite)?;
    }
    let (site_name, site_addr) = (name.as_str(), addr.as_str());
    if !gateway {
        (head, start) = body::read_request(&mut ham)?;
    }
    let body = body::read_body(&mut ham, &String::from_utf8_lossy(&head), start)?;
    if let Some((ch, v)) = login {
        let line = String::from_utf8_lossy(&head).to_string();
        let target = line.split(' ').nth(1).unwrap_or("");
        if let Some(out) = login::respond(target, site_name, ch, v, now()) {
            ham.write_all(&out)?;
            ham.finish();
            return Ok(());
        }
        // A verified session also covers the body (its hash is in the MAC), so a body that does not match is refused.
        let checked = ch
            .sessions
            .check(&line, now())
            .ok()
            .filter(|who| who.is_none() || body::matches_mac(&line, body.as_deref()));
        match checked {
            Some(who) => head = session_head(&line, who.as_deref()),
            None => {
                let body = b"{\"error\":\"session proof refused\"}";
                let mut out = format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                out.extend_from_slice(body);
                ham.write_all(&out)?;
                ham.finish();
                return Ok(());
            }
        }
    }
    if login.is_none() {
        // No login service: still no client X-Ham-* header may reach the site, or it could pose as a member.
        head = session_head(&String::from_utf8_lossy(&head), None);
    }
    let up_tcp = resolve::connect_upstream(site_addr)?;
    let mut up = site.connect(site_name, up_tcp)?;
    up.write_all(&body::with_body(&request_identity(&head), body.as_deref()))?;
    relay_response(&mut up, &mut ham, site_name, &origin_target(&head), key)?;
    ham.finish();
    Ok(())
}

// [@ANCHOR: ham_proxy_relay_response]
/// Send the site's response to the ham side: HTML is buffered and passed through [`transform_html`], everything else is streamed byte for byte.
pub(crate) fn relay_response<U: Read, H: Write>(
    up: &mut U,
    ham: &mut H,
    site_name: &str,
    target: &str,
    key: Option<&PKey<Private>>,
) -> Result<(), ProxyError> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break Some(i + 4);
        }
        let n = up.read(&mut tmp)?;
        buf.extend_from_slice(&tmp[..n]);
        if n == 0 || buf.len() > MAX_HEAD {
            break None;
        }
    };
    let head_txt = end.map(|e| String::from_utf8_lossy(&buf[..e - 4]).to_string());
    let Some((end, head_txt)) = end.zip(head_txt).filter(|(_, h)| is_html(h)) else {
        ham.write_all(&buf)?;
        io::copy(up, ham)?;
        return Ok(());
    };
    let mut body = buf[end..].to_vec();
    up.by_ref()
        .take((MAX_HTML + 1) as u64)
        .read_to_end(&mut body)?;
    let out = if body.len() > MAX_HTML {
        http_response("502 Bad Gateway", &[], indicator::BLOCK_PAGE.as_bytes())
    } else {
        transform_html(&head_txt, &body, site_name, target, key, now())
    };
    ham.write_all(&out)?;
    Ok(())
}
