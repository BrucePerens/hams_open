//! `hams_hub_grants FILE add --block PREFIX CALL PREFIX60 | remove PREFIX60 | list | publish --call HUB --key KEY.pem --chain CHAIN.pem --server HOST:PORT`
//! A hub operator's grant list: edits the canonical `hamlink-grants` file (created by the first add). Removing a line revokes the grant.
//! `publish` signs FILE with the operator's member certificate key (PKCS#8 PEM) and posts it with the certificate chain (leaf first,
//! then the three CAs) to `POST /bcast/<channel>` of the channel (HUB, "hamlink-grants") on plain HTTP; the seq is the server's
//! current head plus one (1 when the channel is new).

use hams_net_bcast::hub_publish::publish;
use hams_net_bcast::routing::{
    canonical_grant_list, grant_add, grant_remove, parse_grant_list, sign_grant_head, Prefix,
    GRANTS_CHANNEL,
};
use std::collections::BTreeSet;
use std::path::Path;

const USAGE: &str = "usage: hams_hub_grants FILE add --block PREFIX CALL PREFIX60 | remove PREFIX60 | list | publish --call HUB --key KEY.pem --chain CHAIN.pem --server HOST:PORT";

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
            return publish(
                &canonical_grant_list(&g),
                call,
                GRANTS_CHANNEL,
                sign_grant_head,
                key,
                chain,
                server,
            );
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
