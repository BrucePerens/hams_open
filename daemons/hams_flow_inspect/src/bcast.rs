//! What may be on UDP 8444, the Hamlink broadcast port (HAM-0023): a datagram must parse as one of the readable formats sent
//! there. The layouts are those of `hams_net_bcast` (`decode`, `flood::decode_frame`, `crl_sub`), the relay's `SUB` and cookie
//! datagrams, the deprecation-list gossip of `hams_net_core` and `hams_net_probe`. Structure only: signatures are not checked,
//! and files and payloads are opaque bytes by design.

/// Largest message payload (`hams_net_bcast::MAX_PAYLOAD`).
const MAX_PAYLOAD: usize = 64 << 10;
/// Most certificates in a chain, and most bytes of them in a message.
const MAX_CHAIN: usize = 4;
const MAX_CHAIN_BYTES: usize = 4096;
/// Most entries in one list page (`hams_net_bcast::flood::PAGE`).
const PAGE: usize = 45;
/// Most lines in a gossip reply.
const MAX_LINES: usize = 60;
/// The longest sender callsign (`hams_net_bcast::crl_sub::MAX_CALL`).
const MAX_CALL: usize = 16;

// [@ANCHOR: hams_flow_inspect_bcast]
/// True when `d` is a whole datagram of a known readable format.
pub fn datagram(d: &[u8]) -> bool {
    d == b"hams-net-probe-ping"
        || gossip(d)
        || frame(d)
        || sent(d).is_some_and(|body| control(body) || message(body))
}

// [@ANCHOR: hams_flow_inspect_bcast_sent]
/// The body of a `SUB`, cookie or pushed message, after the sender's callsign (HAM-0006 section 11): one byte of length, then
/// the callsign. The length is zero from a sender that is not a radio station (www.ham).
fn sent(d: &[u8]) -> Option<&[u8]> {
    let (&n, rest) = d.split_first()?;
    let (call, body) = rest.split_at_checked(usize::from(n))?;
    (call.len() <= MAX_CALL && call.iter().all(|&c| is_call_char(c))).then_some(body)
}

fn is_call_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'/' || c == b'-'
}

// [@ANCHOR: hams_flow_inspect_bcast_control]
/// `SUB` (tag 1, channel, `seq`, cookie) or cookie (tag 2, channel, cookie).
fn control(d: &[u8]) -> bool {
    matches!((d.first(), d.len()), (Some(1), 33) | (Some(2), 25))
}

// [@ANCHOR: hams_flow_inspect_bcast_gossip]
/// `HAMS-GOSSIP seq [cookie]`, `HAMS-COOKIE hex`, or reply lines `full|delta FROM BODY SIG`.
fn gossip(d: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(d) else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let hex = |s: &str| (1..=12).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_hexdigit());
    let b64 = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c))
    };
    let lines: Vec<&str> = text.lines().take(MAX_LINES + 1).collect();
    let words: Vec<&str> = text.split_ascii_whitespace().take(4).collect();
    match words.first() {
        Some(&"HAMS-GOSSIP") => {
            lines.len() == 1
                && match words[1..] {
                    [n] => digits(n),
                    [n, c] => digits(n) && hex(c),
                    _ => false,
                }
        }
        Some(&"HAMS-COOKIE") => lines.len() == 1 && words.len() == 2 && hex(words[1]),
        _ => !lines.is_empty() && lines.len() <= MAX_LINES && lines.iter().all(|l| {
            let f: Vec<&str> = l.split(' ').take(5).collect();
            matches!(f[..], ["full" | "delta", n, body, sig] if digits(n) && b64(body) && b64(sig))
        }),
    }
}

// [@ANCHOR: hams_flow_inspect_bcast_frame]
/// A link-state frame: callsign length, callsign in the clear, kind 0 to 6, and that kind's body.
fn frame(d: &[u8]) -> bool {
    let Some((&n, rest)) = d.split_first() else {
        return false;
    };
    let Some((call, rest)) = rest.split_at_checked(usize::from(n)) else {
        return false;
    };
    let call_ok = (3..=MAX_CALL).contains(&call.len()) && call.iter().all(|&c| is_call_char(c));
    let Some((&kind, body)) = rest.split_first() else {
        return false;
    };
    call_ok
        && match kind {
            0 => body.len() == 32,
            1 => body.len() % 24 == 0 && body.len() / 24 <= PAGE,
            2 => body.len() == 16,
            3 => message(body),
            4 => body.len() == 24,
            5 => body.len() >= 24,
            6 => certs(body),
            _ => false,
        }
}

// [@ANCHOR: hams_flow_inspect_bcast_certs]
/// At most four length-prefixed certificates and nothing else.
fn certs(mut b: &[u8]) -> bool {
    for _ in 0..=MAX_CHAIN {
        if b.is_empty() {
            return true;
        }
        if sized(&mut b, 2).is_none() {
            return false;
        }
    }
    false
}

// [@ANCHOR: hams_flow_inspect_bcast_sized]
/// Take a field with a big-endian length prefix of `width` bytes.
fn sized<'a>(b: &mut &'a [u8], width: usize) -> Option<&'a [u8]> {
    let (len, rest) = b.split_at_checked(width)?;
    let n = len.iter().fold(0usize, |n, &x| n << 8 | usize::from(x));
    let (field, rest) = rest.split_at_checked(n)?;
    *b = rest;
    Some(field)
}

// [@ANCHOR: hams_flow_inspect_bcast_message]
/// A signed broadcast message, the bytes of `hams_net_bcast::encode`.
fn message(d: &[u8]) -> bool {
    message_fields(d).is_some()
}

// [@ANCHOR: hams_flow_inspect_bcast_message_fields]
fn message_fields(d: &[u8]) -> Option<()> {
    let fixed = |b: &mut &[u8], n: usize| {
        let (_, rest) = b.split_at_checked(n)?;
        *b = rest;
        Some(())
    };
    let text = |b: &mut &[u8]| std::str::from_utf8(sized(b, 2)?).ok().map(|_| ());
    let mut b = d;
    fixed(&mut b, 16)?; // channel
    text(&mut b)?; // namespace
    text(&mut b)?; // name
    fixed(&mut b, 8 + 8)?; // seq, issued_at
    text(&mut b)?; // publisher callsign
    fixed(&mut b, 32 + 1 + 32)?; // file hash, delta format, certificate fingerprint
    sized(&mut b, 2)?; // signature
    if sized(&mut b, 4)?.len() > MAX_PAYLOAD {
        return None;
    }
    if let Some((&count, rest)) = b.split_first() {
        if count == 0 || usize::from(count) > MAX_CHAIN {
            return None;
        }
        b = rest;
        let mut total = 0;
        for _ in 0..count {
            let c = sized(&mut b, 2)?;
            total += c.len();
            if c.is_empty() || total > MAX_CHAIN_BYTES {
                return None;
            }
        }
    }
    b.is_empty().then_some(())
}
