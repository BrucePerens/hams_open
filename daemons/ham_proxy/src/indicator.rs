//! The "signed, not encrypted" indicator for pages relayed over a ham link: banner injection, blocking of
//! password fields that are not handled by the signature login, and a signed integrity header the browser
//! extension verifies. Pure functions over bytes; the relay in `lib.rs` calls them.
//!
//! Wire format of the header (spec for the extension): `X-Ham-Integrity: v1; ts=<unix>; host=<site>;
//! sha256=<hex of the body as delivered>; sig=<hex Ed25519 signature>`, signed over the bytes
//! `"ham-integrity-v1\n{ts}\n{host}\n{target}\n{sha256}\n"`, where `{target}` is the request target in origin form
//! (path and query, as in the request line), so a record cannot be replayed for another page of the same host.

use openssl::hash::{hash, MessageDigest};
use openssl::pkey::{PKey, Private, Public};
use openssl::sign::{Signer, Verifier};

/// Name of the response header carrying the signed integrity record.
pub const HEADER: &str = "X-Ham-Integrity";
/// Marker id of the injected banner; its presence means the page already carries the indicator.
pub const BANNER_ID: &str = "ham-integrity-banner";
/// Attribute a password input carries when the extension/proxy signature login handles it.
pub const LOGIN_ATTR: &str = "data-ham-login";

const BANNER: &str =
    "<div id=\"ham-integrity-banner\" style=\"position:sticky;top:0;z-index:2147483647;\
background:#fc0;color:#000;font:14px sans-serif;padding:4px 8px;text-align:center\">\
Signed, not encrypted: this page crossed a ham radio link. Do not send secrets.</div>";

/// Page shown instead of a page whose password field would cross the air in clear.
pub const BLOCK_PAGE: &str = "<!doctype html><html><body><div id=\"ham-integrity-banner\">Signed, not \
encrypted: do not send secrets.</div><h1>Blocked</h1><p>This page asks for a password on a ham link, which is \
not encrypted. Use the signature login at <a href=\"/.ham/login\">/.ham/login</a>.</p></body></html>";

// [@ANCHOR: ham_proxy_find_ci]
fn find_ci(h: &[u8], needle: &str, from: usize) -> Option<usize> {
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    (from..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

// [@ANCHOR: ham_proxy_inject]
/// Insert the banner after the opening `<body ...>` tag (or at the start), unless it is already there.
pub fn inject(html: &[u8]) -> Vec<u8> {
    if find_ci(html, BANNER_ID, 0).is_some() {
        return html.to_vec();
    }
    let at = find_ci(html, "<body", 0)
        .and_then(|i| html[i..].iter().position(|&b| b == b'>').map(|j| i + j + 1))
        .unwrap_or(0);
    let mut out = Vec::with_capacity(html.len() + BANNER.len());
    out.extend_from_slice(&html[..at]);
    out.extend_from_slice(BANNER.as_bytes());
    out.extend_from_slice(&html[at..]);
    out
}

// [@ANCHOR: ham_proxy_has_unhandled_password]
/// True if some `<input type=password>` is not marked as handled by the signature login.
pub fn has_unhandled_password(html: &[u8]) -> bool {
    let mut pos = 0;
    while let Some(i) = find_ci(html, "<input", pos) {
        let (attrs, end) = parse_attrs(html, i + 6);
        let first = |n: &str| attrs.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
        if first("type").is_some_and(|t| t.trim().eq_ignore_ascii_case("password"))
            && !attrs.iter().any(|(k, _)| k == LOGIN_ATTR)
        {
            return true;
        }
        pos = end.max(i + 1);
    }
    false
}

// [@ANCHOR: ham_proxy_decode_refs]
/// A character reference (`&#119;`, `&#x77;`) decoded; text otherwise unchanged. Enough for attribute values a browser would read as another word.
fn decode_refs(v: &[u8]) -> String {
    let t = String::from_utf8_lossy(v);
    let mut out = String::new();
    let mut rest: &str = &t;
    while let Some(i) = rest.find("&#") {
        out.push_str(&rest[..i]);
        let r = &rest[i + 2..];
        let (digits, radix) = match r.strip_prefix(['x', 'X']) {
            Some(h) => (h, 16),
            None => (r, 10),
        };
        let n = digits.chars().take_while(|c| c.is_digit(radix)).count();
        let ch = u32::from_str_radix(&digits[..n], radix)
            .ok()
            .and_then(char::from_u32);
        match ch {
            Some(c) if n > 0 => {
                out.push(c);
                let used = i + 2 + (r.len() - digits.len()) + n;
                rest = rest[used..].strip_prefix(';').unwrap_or(&rest[used..]);
            }
            _ => {
                out.push_str("&#");
                rest = r;
            }
        }
    }
    out.push_str(rest);
    out
}

// [@ANCHOR: ham_proxy_parse_attrs]
/// The (lower-case name, decoded value) attributes of the tag whose attribute text starts at `from`, and the index of its closing `>`
/// (a `>` inside a quoted value does not close it).
fn parse_attrs(h: &[u8], from: usize) -> (Vec<(String, String)>, usize) {
    let mut out = Vec::new();
    let mut i = from;
    let blank = |c: u8| c.is_ascii_whitespace() || c == b'/';
    while i < h.len() && h[i] != b'>' {
        if blank(h[i]) {
            i += 1;
            continue;
        }
        let s = i;
        while i < h.len() && !blank(h[i]) && h[i] != b'=' && h[i] != b'>' {
            i += 1;
        }
        let name = String::from_utf8_lossy(&h[s..i]).to_ascii_lowercase();
        let mut j = i;
        while j < h.len() && h[j].is_ascii_whitespace() {
            j += 1;
        }
        let mut value = String::new();
        if h.get(j) == Some(&b'=') {
            j += 1;
            while j < h.len() && h[j].is_ascii_whitespace() {
                j += 1;
            }
            match h.get(j) {
                Some(&q) if q == b'"' || q == b'\'' => {
                    let vs = j + 1;
                    let ve = h[vs..]
                        .iter()
                        .position(|&c| c == q)
                        .map_or(h.len(), |p| vs + p);
                    value = decode_refs(&h[vs..ve]);
                    j = (ve + 1).min(h.len());
                }
                _ => {
                    let vs = j;
                    while j < h.len() && !h[j].is_ascii_whitespace() && h[j] != b'>' {
                        j += 1;
                    }
                    value = decode_refs(&h[vs..j]);
                }
            }
            i = j;
        }
        out.push((name, value));
    }
    (out, i)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

// [@ANCHOR: ham_proxy_unhex]
fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

fn message(ts: u64, host: &str, target: &str, sha: &str) -> Vec<u8> {
    format!("ham-integrity-v1\n{ts}\n{host}\n{target}\n{sha}\n").into_bytes()
}

// [@ANCHOR: ham_proxy_sign_header]
/// Build the header value for `body` served for `host` and request `target` (origin form) at unix time `ts`, signed with an Ed25519 key.
pub fn sign_header(
    key: &PKey<Private>,
    host: &str,
    target: &str,
    ts: u64,
    body: &[u8],
) -> Result<String, openssl::error::ErrorStack> {
    let sha = hex(&hash(MessageDigest::sha256(), body)?);
    let sig =
        Signer::new_without_digest(key)?.sign_oneshot_to_vec(&message(ts, host, target, &sha))?;
    Ok(format!(
        "v1; ts={ts}; host={host}; sha256={sha}; sig={}",
        hex(&sig)
    ))
}

// [@ANCHOR: ham_proxy_verify_error]
/// Why a header failed verification.
#[derive(Debug, PartialEq, Eq)]
pub enum VerifyError {
    /// Not a well-formed v1 header.
    Malformed,
    /// The body hash differs: the page was modified.
    BodyChanged,
    /// The record was issued for another host.
    WrongHost,
    /// The timestamp is outside the allowed window (replay of an old page).
    Stale,
    /// The signature does not verify under the proxy key (this includes a record issued for another request target).
    BadSignature,
}

// [@ANCHOR: ham_proxy_verify_header]
/// Verify a header value against the received body, the host and request target (origin form) asked for, the proxy key and the clock.
pub fn verify_header(
    value: &str,
    key: &PKey<Public>,
    host: &str,
    target: &str,
    body: &[u8],
    now: u64,
    max_age: u64,
) -> Result<(), VerifyError> {
    let mut parts = value.split("; ");
    if parts.next() != Some("v1") {
        return Err(VerifyError::Malformed);
    }
    let field = |name: &str, it: &mut std::str::Split<'_, &str>| {
        it.next()
            .and_then(|p| p.strip_prefix(name))
            .map(str::to_string)
    };
    let ts: u64 = field("ts=", &mut parts)
        .and_then(|v| v.parse().ok())
        .ok_or(VerifyError::Malformed)?;
    let h = field("host=", &mut parts).ok_or(VerifyError::Malformed)?;
    let sha = field("sha256=", &mut parts).ok_or(VerifyError::Malformed)?;
    let sig = field("sig=", &mut parts)
        .and_then(|s| unhex(&s))
        .ok_or(VerifyError::Malformed)?;
    let ok = Verifier::new_without_digest(key)
        .and_then(|mut v| v.verify_oneshot(&sig, &message(ts, &h, target, &sha)))
        .map_err(|_| VerifyError::BadSignature)?;
    if !ok {
        return Err(VerifyError::BadSignature);
    }
    let actual = hash(MessageDigest::sha256(), body).map_err(|_| VerifyError::Malformed)?;
    if hex(&actual) != sha {
        return Err(VerifyError::BodyChanged);
    }
    if h != host {
        return Err(VerifyError::WrongHost);
    }
    if now.saturating_sub(ts) > max_age || ts > now + 60 {
        return Err(VerifyError::Stale);
    }
    Ok(())
}

// [@ANCHOR: ham_proxy_dechunk]
/// Decode a chunked body; `None` if malformed.
pub fn dechunk(mut b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let nl = b.windows(2).position(|w| w == b"\r\n")?;
        let size_s = std::str::from_utf8(&b[..nl])
            .ok()?
            .split(';')
            .next()?
            .trim();
        let n = usize::from_str_radix(size_s, 16).ok()?;
        b = &b[nl + 2..];
        if n == 0 {
            return Some(out);
        }
        if n.checked_add(2).is_none_or(|m| b.len() < m) {
            return None;
        }
        out.extend_from_slice(&b[..n]);
        b = &b[n + 2..];
    }
}

/// Header lookup (case-insensitive) in a response head.
pub fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n").skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}
