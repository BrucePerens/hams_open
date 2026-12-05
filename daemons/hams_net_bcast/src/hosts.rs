//! Host-table channel rules (design note `docs/design/hams-net-host-tables.md` in hams_shared, sections 1 and 2): the
//! canonical hosts-file line form, the per-line checks, name ownership and the merge of owner channels with the
//! aggregate. Pure functions over bytes; fetching, signature and certificate checks are the caller's (see `lib.rs`).

use std::net::{IpAddr, Ipv6Addr};

// [@ANCHOR: hams_net_hosts_entry]
/// One host-table line: a lower-case `.ham` name and one address.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    /// Host name, `[a-z0-9-]` labels ending in `.ham`.
    pub name: String,
    /// Address (IPv4 sorts before IPv6, then by value).
    pub addr: IpAddr,
}

// [@ANCHOR: hams_net_hosts_parsed]
/// The result of reading a hosts file: the good lines in canonical order and how many lines were dropped.
#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    /// Kept entries, sorted and de-duplicated.
    pub entries: Vec<Entry>,
    /// Lines that failed a check (the caller counts and logs them).
    pub dropped: usize,
}

// [@ANCHOR: hams_net_hosts_owner_of]
/// The owner label of a host name: the label immediately left of `.ham`.
pub fn owner_of(name: &str) -> Option<&str> {
    let rest = name.strip_suffix(".ham")?;
    Some(rest.rsplit('.').next().unwrap_or(rest))
}

// [@ANCHOR: hams_net_hosts_owner_label]
/// The owner label of a callsign: lower case, a slashed call (`K6BP/M`) uses its base call (decision D2).
pub fn owner_label(callsign: &str) -> String {
    callsign
        .split('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

// [@ANCHOR: hams_net_hosts_valid_name]
/// Name check: `[a-z0-9-]` labels of 1 to 63 bytes, at most 253 bytes, ending in `.ham` with a label before it.
fn valid_name(name: &str) -> bool {
    name.len() <= 253
        && name.ends_with(".ham")
        && name.len() > 4
        && name[..name.len() - 4].split('.').all(|l| {
            (1..=63).contains(&l.len())
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

// [@ANCHOR: hams_net_hosts_valid_addr]
/// Address filter (decision D8): not unspecified, loopback, link-local, multicast or IPv4-mapped.
fn valid_addr(a: &IpAddr) -> bool {
    match a {
        IpAddr::V4(v) => {
            !(v.is_unspecified() || v.is_loopback() || v.is_link_local() || v.is_multicast())
        }
        IpAddr::V6(v) => {
            let ll = (v.segments()[0] & 0xffc0) == 0xfe80;
            let mapped = v.to_ipv4_mapped().is_some() || is_v4_compat(v);
            !(v.is_unspecified() || v.is_loopback() || v.is_multicast() || ll || mapped)
        }
    }
}

/// `::a.b.c.d` (deprecated IPv4-compatible), which a resolver may also treat as an IPv4 address.
fn is_v4_compat(v: &Ipv6Addr) -> bool {
    let s = v.segments();
    s[..6] == [0; 6] && (s[6] != 0 || s[7] > 1)
}

// [@ANCHOR: hams_net_hosts_parse_line]
/// One line: exactly `ADDR NAME` with one space (no aliases, no comments), a valid name and address.
fn parse_line(line: &[u8]) -> Option<Entry> {
    let line = std::str::from_utf8(line).ok()?;
    let (addr, name) = line.split_once(' ')?;
    if name.contains(' ') || !valid_name(name) {
        return None;
    }
    let addr: IpAddr = addr.parse().ok()?;
    valid_addr(&addr).then(|| Entry {
        name: name.to_string(),
        addr,
    })
}

// [@ANCHOR: hams_net_hosts_parse]
/// Read a hosts file. `owner` is `Some(callsign)` for an owner channel (a line whose owner label differs is dropped), and
/// `None` for the aggregate, which may carry any `.ham` name.
pub fn parse(bytes: &[u8], owner: Option<&str>) -> Parsed {
    let want = owner.map(owner_label);
    let mut entries = Vec::new();
    let mut dropped = 0;
    let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    if !bytes.is_empty() {
        for line in body.split(|&b| b == b'\n') {
            match parse_line(line) {
                Some(e) if want.as_deref().is_none_or(|w| owner_of(&e.name) == Some(w)) => {
                    entries.push(e)
                }
                _ => dropped += 1,
            }
        }
    }
    entries.sort();
    entries.dedup();
    Parsed { entries, dropped }
}

// [@ANCHOR: hams_net_hosts_canonical]
/// The canonical file: `ADDR NAME` lines, sorted by name, IPv4 before IPv6, then by address; LF, no comments.
pub fn canonical(entries: &[Entry]) -> Vec<u8> {
    let mut v = entries.to_vec();
    v.sort();
    v.dedup();
    let mut out = String::new();
    for e in v {
        out.push_str(&format!("{} {}\n", e.addr, e.name));
    }
    out.into_bytes()
}

// [@ANCHOR: hams_net_hosts_merge]
/// Merge rule 2: for every owner whose channels the subscriber follows (`owners`: callsign and that channel's entries, already
/// read with [`parse`]), the owner's names come only from those channels; the aggregate's entries for those owners are ignored,
/// so a name the owner removed stays removed. Other aggregate entries are kept. Result in canonical order.
pub fn merge(owners: &[(&str, &[Entry])], aggregate: &[Entry]) -> Vec<Entry> {
    let followed: Vec<String> = owners.iter().map(|(c, _)| owner_label(c)).collect();
    let mut out: Vec<Entry> = owners.iter().flat_map(|(_, e)| e.iter().cloned()).collect();
    out.extend(
        aggregate
            .iter()
            .filter(|e| !owner_of(&e.name).is_some_and(|o| followed.iter().any(|f| f == o)))
            .cloned(),
    );
    out.sort();
    out.dedup();
    out
}
