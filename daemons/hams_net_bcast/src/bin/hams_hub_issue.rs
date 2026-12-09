//! `hams_hub_issue admit --hub-key KEY.pem --hub-cert CERT.pem (--csr REQ.pem | --pubkey PUB.pem) --call CALL --block PREFIX --grants FILE --out ROUTER.pem [--prefix PREFIX60] [--now UNIX] [PUBLISH]`
//! `hams_hub_issue revoke --revoked FILE --serial HEX [PUBLISH]`
//! The hub operator's tool (HAM-0026), run offline on the hub: `admit` vouches for an operator (any callsign the operator gives, even one never
//! online with hams.com), signs a 90-day router certificate with the hub certificate key, grants the operator a /60 from the hub's own block (an operator who already holds one keeps it: admitting again renews the certificate only)
//! (the next free one unless `--prefix`) in the hub's grant list file, and prints the serial. `revoke` adds a router certificate serial to the
//! hub's `hamlink-hub-revoked` file. PUBLISH is `--hub HUB --key MEMBER_KEY.pem --chain MEMBER_CHAIN.pem --server HOST:PORT`: the list is signed with
//! the hub operator's member certificate key as the next seq of the hub's channel (`hamlink-grants` or `hamlink-hub-revoked`), as `hams_hub_grants publish` does.
//! Nothing needs the internet: with no PUBLISH the files are edited and the operator publishes when a link exists.

use hams_net_bcast::hub_cert::{
    allocate_60, canonical_hub_revoked, parse_hub_revoked, sign_revoked_head, HUB_REVOKED_CHANNEL,
};
use hams_net_bcast::hub_issue::issue_router_cert;
use hams_net_bcast::hub_publish::{publish, SignHead};
use hams_net_bcast::routing::{
    canonical_grant_list, grant_add, parse_grant_list, sign_grant_head, Prefix, GRANTS_CHANNEL,
};
use openssl::pkey::PKey;
use openssl::x509::{X509Req, X509};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const USAGE: &str = "usage: hams_hub_issue admit --hub-key KEY.pem --hub-cert CERT.pem (--csr REQ.pem | --pubkey PUB.pem) --call CALL --block PREFIX --grants FILE --out ROUTER.pem [--prefix PREFIX60] [--now UNIX] [--hub HUB --key KEY.pem --chain CHAIN.pem --server HOST:PORT] | revoke --revoked FILE --serial HEX [--hub HUB --key KEY.pem --chain CHAIN.pem --server HOST:PORT]";

// [@ANCHOR: hams_net_hub_issue_flags]
/// `--name value` pairs; a repeated, unknown or valueless flag is an error.
fn flags<'a>(args: &'a [String], known: &[&str]) -> Result<BTreeMap<&'a str, &'a str>, String> {
    let mut out = BTreeMap::new();
    for pair in args.chunks(2) {
        let [k, v] = pair else {
            return Err(USAGE.into());
        };
        let k = k.as_str();
        if !known.contains(&k) || out.insert(k, v.as_str()).is_some() {
            return Err(USAGE.into());
        }
    }
    Ok(out)
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

// [@ANCHOR: hams_net_hub_issue_publish_step]
/// The optional publish step: all of `--server`, `--key` and `--chain` with the hub callsign, or none of them. The hub is `hub_call`.
fn publish_step(
    f: &BTreeMap<&str, &str>,
    hub_call: Option<&str>,
    list: &[u8],
    channel: &str,
    sign: SignHead,
) -> Result<String, String> {
    match (
        hub_call,
        f.get("--key"),
        f.get("--chain"),
        f.get("--server"),
    ) {
        (None, None, None, None) => Ok(String::new()),
        (Some(hub), Some(key), Some(chain), Some(server)) => {
            publish(list, hub, channel, sign, key, chain, server)
        }
        _ => Err("publishing needs --hub, --key, --chain and --server together".into()),
    }
}

// [@ANCHOR: hams_net_hub_issue_admit]
fn admit(args: &[String]) -> Result<String, String> {
    let f = flags(
        args,
        &[
            "--hub-key",
            "--hub-cert",
            "--csr",
            "--pubkey",
            "--call",
            "--block",
            "--grants",
            "--out",
            "--prefix",
            "--now",
            "--key",
            "--chain",
            "--server",
            "--hub",
        ],
    )?;
    let need = |k: &str| f.get(k).copied().ok_or(format!("{k} is required\n{USAGE}"));
    let (operator, grants, out) = (need("--call")?, need("--grants")?, need("--out")?);
    let block = Prefix::parse(need("--block")?).ok_or("--block: not a prefix")?;
    let hub_cert =
        X509::from_pem(&read(need("--hub-cert")?)?).map_err(|e| format!("--hub-cert: {e}"))?;
    let hub_key = PKey::private_key_from_pem(&read(need("--hub-key")?)?)
        .map_err(|e| format!("--hub-key: {e}"))?;
    let router_key = match (f.get("--csr"), f.get("--pubkey")) {
        (Some(csr), None) => {
            let req = X509Req::from_pem(&read(csr)?).map_err(|e| format!("{csr}: {e}"))?;
            let key = req.public_key().map_err(|e| format!("{csr}: {e}"))?;
            if !req.verify(&key).unwrap_or(false) {
                return Err(format!("{csr}: the request's signature does not verify"));
            }
            key
        }
        (None, Some(p)) => PKey::public_key_from_pem(&read(p)?).map_err(|e| format!("{p}: {e}"))?,
        _ => return Err("exactly one of --csr and --pubkey is required".into()),
    };
    let now = match f.get("--now") {
        Some(t) => t.parse::<u64>().map_err(|_| "--now: not a number")?,
        None => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs(),
    };
    let mut g = match std::fs::read(grants) {
        Ok(b) => {
            parse_grant_list(&b).map_err(|e| format!("{grants}: line {}: {}", e.line, e.reason))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => return Err(format!("{grants}: {e}")),
    };
    // A callsign that already has a /60 in this block keeps it: admitting it again renews the certificate only.
    let held = g
        .iter()
        .find(|(c, p, _)| c == operator && block.covers(p))
        .map(|(_, p, n)| (*p, *n));
    let (member, serial) = match (held, f.get("--prefix")) {
        (Some((p, n)), None) => (p, n),
        (Some((p, n)), Some(want)) if Prefix::parse(want) == Some(p) => (p, n),
        (Some((p, _)), Some(_)) => return Err(format!("{operator} already holds {p}")),
        (None, prefix) => {
            let member = match prefix {
                Some(p) => Prefix::parse(p).ok_or(format!("{p}: not a prefix"))?,
                None => allocate_60(&g, &block).ok_or("no free /60 left in the hub's block")?,
            };
            (member, grant_add(&mut g, &block, operator, &member)?)
        }
    };
    let (cert, cert_serial) = issue_router_cert(&hub_cert, &hub_key, &router_key, operator, now)?;
    let list = canonical_grant_list(&g);
    // both files or neither: the certificate goes first, the grant list second; a failed second write removes the certificate
    std::fs::write(out, cert.to_pem().map_err(|e| e.to_string())?)
        .map_err(|e| format!("{out}: {e}"))?;
    if let Err(e) = std::fs::write(grants, &list) {
        drop(std::fs::remove_file(out));
        return Err(format!("{grants}: {e}"));
    }
    let published = publish_step(
        &f,
        f.get("--hub").copied(),
        &list,
        GRANTS_CHANNEL,
        sign_grant_head,
    )?;
    Ok(format!(
        "signed {operator}'s router certificate serial {cert_serial} (90 days from {now}) into {out}\ngranted {member} to {operator} as serial {serial}\n{published}"
    ))
}

// [@ANCHOR: hams_net_hub_issue_revoke]
fn revoke(args: &[String]) -> Result<String, String> {
    let f = flags(
        args,
        &[
            "--revoked",
            "--serial",
            "--hub",
            "--key",
            "--chain",
            "--server",
        ],
    )?;
    let need = |k: &str| f.get(k).copied().ok_or(format!("{k} is required\n{USAGE}"));
    let (file, serial) = (need("--revoked")?, need("--serial")?.to_string());
    let path = Path::new(file);
    let mut set = match std::fs::read(path) {
        Ok(b) => {
            parse_hub_revoked(&b).map_err(|e| format!("{file}: line {}: {}", e.line, e.reason))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => return Err(format!("{file}: {e}")),
    };
    if !set.insert(serial.clone()) {
        return Err(format!("{serial} is already revoked"));
    }
    let list = canonical_hub_revoked(&set);
    if parse_hub_revoked(&list).is_err() {
        return Err(format!("{serial}: not a lower-case hex serial"));
    }
    std::fs::write(path, &list).map_err(|e| format!("{file}: {e}"))?;
    let published = publish_step(
        &f,
        f.get("--hub").copied(),
        &list,
        HUB_REVOKED_CHANNEL,
        sign_revoked_head,
    )?;
    Ok(format!("revoked {serial}\n{published}"))
}

// [@ANCHOR: hams_net_hub_issue_main]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.split_first() {
        Some((c, rest)) if c == "admit" => admit(rest),
        Some((c, rest)) if c == "revoke" => revoke(rest),
        _ => Err(USAGE.into()),
    };
    match r {
        Ok(out) => print!("{out}"),
        Err(e) => {
            eprintln!("hams_hub_issue: {e}");
            std::process::exit(2);
        }
    }
}
