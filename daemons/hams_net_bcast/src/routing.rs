//! Hamlink routing data (HAM-0024 sections 4 and 7): the routing file of a hub (`hub`, `link` and `attach` lines), the
//! hams.com hub list (`hub` and `gateway` lines), and the rule that decides whether an attached member /60 is covered by a
//! grant. Pure functions over bytes. Signatures, certificate chains and the two grant lists' own files are the caller's;
//! the coverage rule here takes the lists already read into sets of /60s.

use crate::{
    channel_id, receive, sha256, signing_bytes, Action, Held, Message, Reject, SeqTable, Signer,
    FORMAT_WHOLE,
};
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use std::collections::BTreeSet;
use std::fmt;
use std::net::IpAddr;

// [@ANCHOR: hams_net_routing_prefix]
/// An address prefix with its length, host bits zero. A routing line never carries a bare address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Prefix {
    /// Network address.
    pub addr: IpAddr,
    /// Prefix length in bits.
    pub len: u8,
}

impl Prefix {
    // [@ANCHOR: hams_net_routing_prefix_parse]
    /// `addr/len`, the length in range and no host bits set.
    pub fn parse(text: &str) -> Option<Prefix> {
        let (addr, len) = text.split_once('/')?;
        if len.is_empty() || len.len() > 3 || !len.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let addr: IpAddr = addr.parse().ok()?;
        let len: u8 = len.parse().ok()?;
        let bits = match addr {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        };
        let p = Prefix { addr, len };
        (len <= bits && p.network() == addr).then_some(p)
    }

    // [@ANCHOR: hams_net_routing_prefix_network]
    /// The address with every bit past `len` cleared.
    fn network(&self) -> IpAddr {
        match self.addr {
            IpAddr::V4(a) => {
                let m = u32::MAX.checked_shl(32 - u32::from(self.len)).unwrap_or(0);
                IpAddr::V4((u32::from(a) & m).into())
            }
            IpAddr::V6(a) => {
                let m = u128::MAX
                    .checked_shl(128 - u32::from(self.len))
                    .unwrap_or(0);
                IpAddr::V6((u128::from(a) & m).into())
            }
        }
    }

    // [@ANCHOR: hams_net_routing_prefix_covers]
    /// True when `other` is the same prefix or inside this one (same family).
    pub fn covers(&self, other: &Prefix) -> bool {
        self.addr.is_ipv4() == other.addr.is_ipv4()
            && self.len <= other.len
            && Prefix {
                addr: other.addr,
                len: self.len,
            }
            .network()
                == self.addr
    }
}

impl fmt::Display for Prefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.len)
    }
}

// [@ANCHOR: hams_net_routing_error]
/// A file is refused whole: the first bad line (1-based) and why.
#[derive(Debug, PartialEq, Eq)]
pub struct ParseError {
    /// Line number, 0 for a whole-file problem.
    pub line: usize,
    /// What was wrong.
    pub reason: &'static str,
}

/// Callsign token: 3 to 16 of `A-Z`, `0-9` and `/`.
pub(crate) fn valid_call(s: &str) -> bool {
    (3..=16).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'/')
}

/// A member /60: an IPv6 prefix of length 60.
fn member60(s: &str) -> Option<Prefix> {
    Prefix::parse(s).filter(|p| p.addr.is_ipv6() && p.len == 60)
}

// [@ANCHOR: hams_net_routing_lines]
/// Lines of a file: every line ends in LF and is non-empty, so a file has no blank or unterminated line.
pub(crate) fn lines(bytes: &[u8]) -> Result<Vec<(usize, &str)>, ParseError> {
    let err = |line, reason| ParseError { line, reason };
    if bytes.len() > crate::MAX_FILE {
        return Err(err(0, "file above 1 MiB"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| err(0, "not UTF-8"))?;
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let body = text
        .strip_suffix('\n')
        .ok_or(err(0, "last line has no LF"))?;
    Ok(body
        .split('\n')
        .enumerate()
        .map(|(i, l)| (i + 1, l))
        .collect())
}

// [@ANCHOR: hams_net_routing_join_sorted]
/// One sorted, de-duplicated file from its lines.
fn join_sorted(mut v: Vec<String>) -> Vec<u8> {
    v.sort();
    v.dedup();
    v.into_iter()
        .map(|l| l + "\n")
        .collect::<String>()
        .into_bytes()
}

// [@ANCHOR: hams_net_routing_link_kind]
/// How a link is carried; the default cost is 10 for RF and 100 for a tunnel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LinkKind {
    /// Over radio.
    Rf,
    /// Over a WireGuard tunnel.
    Tunnel,
}

// [@ANCHOR: hams_net_routing_attach]
/// An attached member /60. The statement is the member's signed `{/60, hub, gen}`: a counter and the signature in hex, with
/// the fingerprint of the member certificate that signed it; both or neither.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Attach {
    /// The member's /60.
    pub member: Prefix,
    /// `(gen, signature hex, certificate fingerprint hex)`.
    pub statement: Option<(u64, String, String)>,
    /// The member certificate chain (DER, leaf first) the hub presents in-band with the statement; empty when the line has none.
    pub chain: Vec<Vec<u8>>,
}

// [@ANCHOR: hams_net_routing_file]
/// A hub's routing file read into its three kinds of line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoutingFile {
    /// `hub <callsign> <prefix>`: the hub and its /56 or /52, or a prefix a delegation covers.
    pub hubs: BTreeSet<(String, Prefix)>,
    /// `link <neighbour> <rf|tunnel> <cost>`.
    pub links: BTreeSet<(String, LinkKind, u32)>,
    /// `attach <member /60> [<gen>:<signature hex> <fingerprint hex> [<certificate hex>[,<certificate hex>...]]]`.
    pub attaches: BTreeSet<Attach>,
}

fn is_hex(s: &str, len: Option<usize>) -> bool {
    !s.is_empty()
        && len.is_none_or(|l| s.len() == l)
        && s.len().is_multiple_of(2)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// [@ANCHOR: hams_net_routing_parse]
/// Read a routing file. Every line must match one of the three forms exactly (single spaces, nothing else), so an endpoint
/// address, a port or any other text is refused with the whole file (HAM-0024 section 4).
pub fn parse(bytes: &[u8]) -> Result<RoutingFile, ParseError> {
    let mut f = RoutingFile::default();
    for (n, line) in lines(bytes)? {
        let bad = |reason| ParseError { line: n, reason };
        let t: Vec<&str> = line.split(' ').collect();
        match t.as_slice() {
            ["hub", call, prefix] if valid_call(call) => {
                let p = Prefix::parse(prefix).ok_or(bad("bad prefix"))?;
                f.hubs.insert((call.to_string(), p));
            }
            ["link", call, kind, cost] if valid_call(call) => {
                let kind = match *kind {
                    "rf" => LinkKind::Rf,
                    "tunnel" => LinkKind::Tunnel,
                    _ => return Err(bad("link kind is rf or tunnel")),
                };
                let ok =
                    !cost.is_empty() && cost.len() <= 9 && cost.bytes().all(|b| b.is_ascii_digit());
                let cost: u32 = cost.parse().ok().filter(|_| ok).ok_or(bad("bad cost"))?;
                f.links.insert((call.to_string(), kind, cost));
            }
            ["attach", member] => {
                let member = member60(member).ok_or(bad("attach needs a member /60"))?;
                f.attaches.insert(Attach {
                    member,
                    statement: None,
                    chain: Vec::new(),
                });
            }
            ["attach", member, stmt, fp] | ["attach", member, stmt, fp, _] => {
                let member = member60(member).ok_or(bad("attach needs a member /60"))?;
                let (gen, sig) = stmt
                    .split_once(':')
                    .ok_or(bad("statement is <gen>:<hex>"))?;
                let digits =
                    !gen.is_empty() && gen.len() <= 19 && gen.bytes().all(|b| b.is_ascii_digit());
                let gen: u64 = gen.parse().ok().filter(|_| digits).ok_or(bad("bad gen"))?;
                if !is_hex(sig, None) || !is_hex(fp, Some(64)) {
                    return Err(bad("bad statement or fingerprint"));
                }
                let chain = match t.get(4) {
                    None => Vec::new(),
                    Some(c) => {
                        let v: Option<Vec<Vec<u8>>> = c.split(',').map(unhex).collect();
                        v.filter(|v| v.len() <= 4)
                            .ok_or(bad("bad certificate chain"))?
                    }
                };
                f.attaches.insert(Attach {
                    member,
                    statement: Some((gen, sig.to_string(), fp.to_string())),
                    chain,
                });
            }
            _ => return Err(bad("not a hub, link or attach line")),
        }
    }
    Ok(f)
}

// [@ANCHOR: hams_net_routing_canonical]
/// The canonical routing file: one fact per line, sorted, LF.
pub fn canonical(f: &RoutingFile) -> Vec<u8> {
    let mut v = Vec::new();
    for (c, p) in &f.hubs {
        v.push(format!("hub {c} {p}"));
    }
    for (c, k, cost) in &f.links {
        let k = if *k == LinkKind::Rf { "rf" } else { "tunnel" };
        v.push(format!("link {c} {k} {cost}"));
    }
    for a in &f.attaches {
        v.push(match &a.statement {
            None => format!("attach {}", a.member),
            Some((g, s, fp)) if a.chain.is_empty() => format!("attach {} {g}:{s} {fp}", a.member),
            Some((g, s, fp)) => {
                let c: Vec<String> = a.chain.iter().map(|d| hex(d)).collect();
                format!("attach {} {g}:{s} {fp} {}", a.member, c.join(","))
            }
        });
    }
    join_sorted(v)
}

// [@ANCHOR: hams_net_routing_two_way]
/// A link is used only when both ends list each other: `a` lists `b_call` and `b` lists `a_call`.
pub fn two_way(a_call: &str, a: &RoutingFile, b_call: &str, b: &RoutingFile) -> bool {
    a.links.iter().any(|(c, _, _)| c == b_call) && b.links.iter().any(|(c, _, _)| c == a_call)
}

/// The first line of a hub list.
pub const HUB_LIST_HEADER: &str = "hamlink-hubs 1";

// [@ANCHOR: hams_net_routing_hub_list]
/// The `hams.com/hamlink-hubs` file: who may announce which block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HubList {
    /// `hub <callsign> <prefix>`, an IPv6 /56 or /52, or an IPv4 /8 to /32 (a delegated block).
    pub hubs: BTreeSet<(String, Prefix)>,
    /// `gateway <callsign> <prefix /48> [<SIIT /96> ...]`.
    pub gateways: BTreeSet<(String, Prefix, Vec<Prefix>)>,
}

// [@ANCHOR: hams_net_routing_hub_list_parse]
/// Read a hub list; a bad line refuses the whole list (a router keeps the last good one). The first line is the format line
/// [`HUB_LIST_HEADER`], so a list with no hub left is still a file.
pub fn parse_hub_list(bytes: &[u8]) -> Result<HubList, ParseError> {
    let mut l = HubList::default();
    let all = lines(bytes)?;
    if all.first().map(|(_, h)| *h) != Some(HUB_LIST_HEADER) {
        return Err(ParseError {
            line: 1,
            reason: "first line is not the hub list format line",
        });
    }
    for (n, line) in all.into_iter().skip(1) {
        let bad = |reason| ParseError { line: n, reason };
        let t: Vec<&str> = line.split(' ').collect();
        match t.as_slice() {
            ["hub", call, prefix] if valid_call(call) => {
                let p = Prefix::parse(prefix)
                    .filter(|p| match p.addr {
                        IpAddr::V6(_) => p.len == 56 || p.len == 52,
                        IpAddr::V4(_) => (8..=32).contains(&p.len),
                    })
                    .ok_or(bad(
                        "a hub block is an IPv6 /56 or /52 or an IPv4 /8 to /32",
                    ))?;
                l.hubs.insert((call.to_string(), p));
            }
            ["gateway", call, p48, domains @ ..] if valid_call(call) => {
                let p48 = Prefix::parse(p48)
                    .filter(|p| p.addr.is_ipv6() && p.len == 48)
                    .ok_or(bad("a gateway block is an IPv6 /48"))?;
                let mut d = Vec::new();
                for s in domains {
                    d.push(
                        Prefix::parse(s)
                            .filter(|p| p.addr.is_ipv6() && p.len == 96)
                            .ok_or(bad("a SIIT domain is an IPv6 /96"))?,
                    );
                }
                d.sort();
                d.dedup();
                l.gateways.insert((call.to_string(), p48, d));
            }
            _ => return Err(bad("not a hub or gateway line")),
        }
    }
    Ok(l)
}

// [@ANCHOR: hams_net_routing_hub_list_canonical]
/// The canonical hub list: the format line, then the sorted lines, LF.
pub fn canonical_hub_list(l: &HubList) -> Vec<u8> {
    let mut v = Vec::new();
    for (c, p) in &l.hubs {
        v.push(format!("hub {c} {p}"));
    }
    for (c, p, d) in &l.gateways {
        let mut s = format!("gateway {c} {p}");
        for x in d {
            s.push_str(&format!(" {x}"));
        }
        v.push(s);
    }
    let mut out = format!("{HUB_LIST_HEADER}\n").into_bytes();
    out.extend(join_sorted(v));
    out
}

// [@ANCHOR: hams_net_routing_grants]
/// The two kinds of grant list, read into sets of /60s by their own parsers: what hams.com granted, and per hub what that hub
/// granted from its own block.
#[derive(Clone, Debug, Default)]
pub struct Grants {
    /// The `hams.com/hamlink-grants` list.
    pub hams_com: BTreeSet<Prefix>,
    /// Each hub's `hamlink-grants` list, by hub callsign.
    pub hub: std::collections::BTreeMap<String, BTreeSet<Prefix>>,
    /// The callsign each granted /60 went to, from both kinds of list; the member's attachment statement must be signed by a certificate of
    /// that callsign. A /60 with no owner here has no valid statement.
    pub owners: std::collections::BTreeMap<Prefix, String>,
}

/// The first line of a grant list (`hams.com/hamlink-grants` and each hub's `hamlink-grants`).
pub const GRANT_LIST_HEADER: &str = "hamlink-grants 1";

// [@ANCHOR: hams_net_routing_grant_list_parse]
/// Read a grant list: the format line, then `grant <callsign> <member /60> <serial>` lines. A bad line refuses the whole list (a
/// router keeps the last good one). Returns `(callsign, /60, serial)` triples.
pub fn parse_grant_list(bytes: &[u8]) -> Result<BTreeSet<(String, Prefix, u64)>, ParseError> {
    let all = lines(bytes)?;
    if all.first().map(|(_, h)| *h) != Some(GRANT_LIST_HEADER) {
        return Err(ParseError {
            line: 1,
            reason: "first line is not the grant list format line",
        });
    }
    let mut out = BTreeSet::new();
    for (n, line) in all.into_iter().skip(1) {
        let bad = |reason| ParseError { line: n, reason };
        let t: Vec<&str> = line.split(' ').collect();
        match t.as_slice() {
            ["grant", call, p60, serial] if valid_call(call) => {
                let p = member60(p60).ok_or(bad("a granted block is an IPv6 /60"))?;
                let serial = (!serial.starts_with('+')
                    && !(serial.len() > 1 && serial.starts_with('0')))
                .then(|| serial.parse::<u64>().ok())
                .flatten()
                .ok_or(bad("the serial is a plain number"))?;
                out.insert((call.to_string(), p, serial));
            }
            _ => return Err(bad("not a grant line")),
        }
    }
    Ok(out)
}

// [@ANCHOR: hams_net_routing_grant_list_canonical]
/// The canonical grant list: the format line, then the sorted lines, LF.
pub fn canonical_grant_list(g: &BTreeSet<(String, Prefix, u64)>) -> Vec<u8> {
    let mut out = format!("{GRANT_LIST_HEADER}\n").into_bytes();
    out.extend(join_sorted(
        g.iter()
            .map(|(c, p, s)| format!("grant {c} {p} {s}"))
            .collect(),
    ));
    out
}

/// The owner of each /60 of a parsed grant list, for [`Grants::owners`].
pub fn grant_owners(
    g: &BTreeSet<(String, Prefix, u64)>,
) -> impl Iterator<Item = (Prefix, String)> + '_ {
    g.iter().map(|(c, p, _)| (*p, c.clone()))
}

/// The /60s of a parsed grant list, for [`Grants`].
pub fn grant_prefixes(g: &BTreeSet<(String, Prefix, u64)>) -> BTreeSet<Prefix> {
    g.iter().map(|(_, p, _)| *p).collect()
}

// [@ANCHOR: hams_net_routing_grant_add]
/// A hub operator's grant: `member` (a /60 inside the hub's `block`) goes to `call` with the next serial of this list. Refused when
/// the block does not cover it or it is already granted.
pub fn grant_add(
    g: &mut BTreeSet<(String, Prefix, u64)>,
    block: &Prefix,
    call: &str,
    member: &Prefix,
) -> Result<u64, &'static str> {
    if !valid_call(call) {
        return Err("not a callsign");
    }
    if member.len != 60 || !member.addr.is_ipv6() || !block.covers(member) {
        return Err("the grant is a /60 inside the hub's own block");
    }
    if g.iter().any(|(_, p, _)| p == member) {
        return Err("already granted");
    }
    let serial = g
        .iter()
        .map(|(_, _, s)| *s)
        .max()
        .map_or(Some(1), |s| s.checked_add(1))
        .ok_or("the list has no serial left")?;
    g.insert((call.to_string(), *member, serial));
    Ok(serial)
}

// [@ANCHOR: hams_net_routing_grant_remove]
/// Remove a grant, which is revoking it: the next published list no longer holds it. False when it was not granted.
pub fn grant_remove(g: &mut BTreeSet<(String, Prefix, u64)>, member: &Prefix) -> bool {
    let before = g.len();
    g.retain(|(_, p, _)| p != member);
    g.len() != before
}

// [@ANCHOR: hams_net_routing_attach_covered]
/// True when `hub` (named in the hub list `list`) may announce the member /60: hams.com granted it, or the hub's own block
/// covers it and the hub's grant list holds it. Anything else is refused.
pub fn attach_covered(list: &HubList, grants: &Grants, hub: &str, member: &Prefix) -> bool {
    let Some((_, block)) = list.hubs.iter().find(|(c, _)| c == hub) else {
        return false;
    };
    grants.hams_com.contains(member)
        || (block.covers(member) && grants.hub.get(hub).is_some_and(|g| g.contains(member)))
}

// [@ANCHOR: hams_net_routing_statement_bytes]
/// The bytes a member signs to choose a hub: `hams-hub-attach-v1 NUL <member /60> NUL <hub> NUL <gen as 8 bytes BE>`.
pub fn statement_bytes(member: &Prefix, hub: &str, gen: u64) -> Vec<u8> {
    let mut v = b"hams-hub-attach-v1\0".to_vec();
    v.extend(member.to_string().as_bytes());
    v.push(0);
    v.extend(hub.as_bytes());
    v.push(0);
    v.extend(gen.to_be_bytes());
    v
}

// [@ANCHOR: hams_net_routing_statement_ok]
/// True when `sig` (DER hex from the attach line) is the member certificate key's signature over [`statement_bytes`].
pub fn statement_ok(
    key: &VerifyingKey,
    member: &Prefix,
    hub: &str,
    gen: u64,
    sig_hex: &str,
) -> bool {
    let Some(der) = unhex(sig_hex) else {
        return false;
    };
    Signature::from_der(&der)
        .is_ok_and(|s| key.verify(&statement_bytes(member, hub, gen), &s).is_ok())
}

/// Bytes to lower-case hex.
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

// [@ANCHOR: hams_net_routing_unhex]
/// Hex text to bytes, `None` unless it is lower-case hex of even length.
fn unhex(s: &str) -> Option<Vec<u8>> {
    if !is_hex(s, None) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

// [@ANCHOR: hams_net_routing_claim]
/// One hub's claim on a hams.com-granted /60: its hub, the member certificate's `notBefore` and the statement's `gen`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    /// The claiming hub.
    pub hub: String,
    /// `notBefore` of the member certificate that signed the statement (Unix seconds).
    pub not_before: u64,
    /// The statement counter.
    pub gen: u64,
}

// [@ANCHOR: hams_net_routing_winning_claim]
/// Of the verified claims on one /60 the one with the highest `(not_before, gen)`; two equal best claims give `None`, so both
/// hubs are refused.
pub fn winning_claim(claims: &[Claim]) -> Option<&Claim> {
    let best = claims.iter().max_by_key(|c| (c.not_before, c.gen))?;
    let ties = claims
        .iter()
        .filter(|c| (c.not_before, c.gen) == (best.not_before, best.gen))
        .count();
    (ties == 1).then_some(best)
}

/// The channel name of a hub's grant list, under the hub operator's callsign.
pub const GRANTS_CHANNEL: &str = "hamlink-grants";

// [@ANCHOR: hams_net_routing_sign_grant_list]
/// The signed whole-file message that publishes a hub operator's canonical grant list on `(hub call, "hamlink-grants")`: the
/// operator's member certificate key signs it with the ordinary broadcast envelope; `fingerprint` is that certificate's.
pub fn sign_grant_list(
    key: &SigningKey,
    fingerprint: [u8; 32],
    hub: &str,
    seq: u64,
    issued_at: u64,
    list: &[u8],
) -> Message {
    sign_grant(
        GRANTS_CHANNEL,
        key,
        fingerprint,
        hub,
        seq,
        issued_at,
        list,
        list.to_vec(),
    )
}

// [@ANCHOR: hams_net_routing_present_chain]
/// The message with the signer's certificate chain attached (leaf first, then the operating CA and any intermediates), so a receiver
/// that never saw the certificate can check it to its pinned roots. Whole-file and delta messages carry it, heads do not.
pub fn present_chain(mut m: Message, chain: Vec<Vec<u8>>) -> Message {
    if !m.payload.is_empty() {
        m.chain = chain;
    }
    m
}

// [@ANCHOR: hams_net_routing_sign_grant_head]
/// The same message as [`sign_grant_list`] with an empty payload (a head), the form `POST /bcast/<channel>` takes beside the
/// whole file; it is signed over the empty payload, so it is not [`sign_grant_list`]'s message with the payload removed.
pub fn sign_grant_head(
    key: &SigningKey,
    fingerprint: [u8; 32],
    hub: &str,
    seq: u64,
    issued_at: u64,
    list: &[u8],
) -> Message {
    sign_grant(
        GRANTS_CHANNEL,
        key,
        fingerprint,
        hub,
        seq,
        issued_at,
        list,
        vec![],
    )
}

// [@ANCHOR: hams_net_routing_sign_route_head]
/// The head (empty payload, as `POST /bcast/<channel>` takes it) of a hub's routing file on `(hub call, "hamlink-route")`.
pub fn sign_route_head(
    key: &SigningKey,
    fingerprint: [u8; 32],
    hub: &str,
    seq: u64,
    issued_at: u64,
    file: &[u8],
) -> Message {
    sign_grant(
        "hamlink-route",
        key,
        fingerprint,
        hub,
        seq,
        issued_at,
        file,
        vec![],
    )
}

// [@ANCHOR: hams_net_routing_sign_grant]
#[allow(clippy::too_many_arguments)]
fn sign_grant(
    channel: &str,
    key: &SigningKey,
    fingerprint: [u8; 32],
    hub: &str,
    seq: u64,
    issued_at: u64,
    list: &[u8],
    payload: Vec<u8>,
) -> Message {
    let mut m = Message {
        channel: channel_id(hub, channel),
        namespace: hub.into(),
        name: channel.into(),
        seq,
        issued_at,
        pub_call: hub.into(),
        file_sha256: sha256(list),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: fingerprint,
        payload,
        signature: vec![],
        chain: Vec::new(),
    };
    let sig: Signature = key.sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

// [@ANCHOR: hams_net_routing_grant_update]
/// What a router did with a message on a hub's grant channel.
#[derive(Debug, PartialEq, Eq)]
pub enum GrantUpdate {
    /// The hub's grant set was replaced by the verified list.
    Loaded,
    /// Fetch the whole file (a gap, a head or a hash mismatch) and offer it again.
    Fetch,
    /// Not on `(hub call, "hamlink-grants")` for a hub in the hub list, signed by that callsign.
    NotAHubChannel,
    /// Dropped by the envelope or `seq` rule.
    Dropped(Reject),
    /// The file did not parse; the last good list stays.
    BadList,
}

// [@ANCHOR: hams_net_routing_accept_hub_grants]
/// A router's check of a hub grant list message against the hub list: the channel must be the publisher's own callsign and
/// `hamlink-grants`, that callsign must be a hub in `list` and the signing certificate must be that callsign's own, and the envelope, `seq` rule and file hash must hold (`s` is the
/// signing certificate the caller resolved from the fingerprint). Only then is the hub's grant set replaced.
pub fn accept_hub_grants(
    list: &HubList,
    grants: &mut Grants,
    m: &Message,
    s: &Signer,
    now: Option<u64>,
    seqs: &mut SeqTable,
    held: Option<&Held>,
) -> GrantUpdate {
    if m.name != GRANTS_CHANNEL
        || m.namespace != m.pub_call
        || !list.hubs.iter().any(|(c, _)| *c == m.pub_call)
        || s.callsign != m.pub_call
    {
        return GrantUpdate::NotAHubChannel;
    }
    match receive(m, s, now, seqs, held) {
        Action::Drop(r) => GrantUpdate::Dropped(r),
        Action::Fetch => GrantUpdate::Fetch,
        Action::Store(bytes) => match parse_grant_list(&bytes) {
            Ok(g) => {
                grants.hub.insert(m.pub_call.clone(), grant_prefixes(&g));
                GrantUpdate::Loaded
            }
            Err(_) => GrantUpdate::BadList,
        },
    }
}
