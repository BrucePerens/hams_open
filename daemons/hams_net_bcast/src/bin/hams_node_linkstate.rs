//! `hams_node_linkstate CONFIG`: a hub's link-state router on a node (HAM-0024). Floods routing files and lists with its neighbours
//! over UDP, computes shortest paths and installs the routes with `ip route replace` (protocol 201). Configuration:
//! `hams_net_bcast::linkconf`. Runs until stopped; every file is re-read once a minute.

use hams_net_bcast::certs::CertStore;
use hams_net_bcast::daemon::Daemon;
use hams_net_bcast::delegation_files::{record_signer, Delegations};
use hams_net_bcast::iproute::{Hop, IpRoute};
use hams_net_bcast::linkconf::{interest, issuer_keys, parse, Config};
use hams_net_bcast::local_publish;
use hams_net_bcast::lsdb::Installer;
use hams_net_bcast::own_publish::OwnPublisher;
use hams_net_bcast::router::Router;
use hams_net_bcast::routing::parse_hub_list;
use hams_net_bcast::shadow;
use std::cell::RefCell;
use std::net::UdpSocket;
use std::rc::Rc;
use std::time::{Duration, Instant};

// [@ANCHOR: hams_node_linkstate_read_pem]
/// The bytes of the PEM files named, one after the other. With `optional`, a file that does not exist yet counts as empty.
fn read_pem(paths: &[std::path::PathBuf], optional: bool) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for p in paths {
        match std::fs::read(p) {
            Ok(b) => out.extend(b),
            Err(e) if optional && e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", p.display())),
        }
        out.push(b'\n');
    }
    Ok(out)
}

// [@ANCHOR: hams_node_linkstate_store]
/// Read the certificate files named by the configuration.
fn load_store(c: &Config) -> Result<CertStore, String> {
    let read = |p: &std::path::Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let keys = issuer_keys(&String::from_utf8_lossy(&read(&c.issuer_keys)?))?;
    // a CRL file that does not exist yet is "no list held": nothing is revoked (HAM-0007 rule 15)
    let crls = match std::fs::read(&c.crls) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("{}: {e}", c.crls.display())),
    };
    // the roots are the packaged anchors and must exist; the intermediates are fetched later and may be missing (none held)
    CertStore::new(
        &read_pem(&c.roots, false)?,
        &crls,
        &read_pem(&c.certs, true)?,
        &keys,
    )
}

// [@ANCHOR: hams_node_linkstate_unix_now]
/// The system clock in unix seconds (0 when it is before 1970), for certificate expiry.
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// [@ANCHOR: hams_node_linkstate_shadow_report]
/// Shadow run: read BIRD's routes and print the disagreements with the computed routes, once each time they change.
fn shadow_report<I: Installer>(
    d: &mut Daemon<I>,
    hops: &std::collections::HashMap<String, Hop>,
    last: &mut Option<Vec<shadow::Diff>>,
) {
    let out = match std::process::Command::new("ip")
        .args(["-6", "route", "show", "proto", "bird"])
        .output()
    {
        Ok(o) => o,
        Err(e) => return eprintln!("hams_node_linkstate: shadow: ip: {e}"),
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in shadow::report(d.router().installed(), hops, &text, last) {
        eprintln!("hams_node_linkstate: shadow: {line}");
    }
}

// [@ANCHOR: hams_node_linkstate_main]
fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: hams_node_linkstate CONFIG");
        std::process::exit(2);
    };
    if let Err(e) = run(&path) {
        eprintln!("hams_node_linkstate: {e}");
        std::process::exit(1);
    }
}

// [@ANCHOR: hams_node_linkstate_run]
fn run(path: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let c = parse(&text)?;
    let hubs = std::fs::read(&c.hubs).map_err(|e| format!("{}: {e}", c.hubs.display()))?;
    let list =
        parse_hub_list(&hubs).map_err(|e| format!("hub list line {}: {}", e.line, e.reason))?;
    let store = Rc::new(RefCell::new(load_store(&c)?));
    let (s1, s2) = (store.clone(), store.clone());
    let delegations = Rc::new(RefCell::new(Delegations::default()));
    let d1 = delegations.clone();
    // the anchors of an approval are the pinned issuer keys, re-read below with the certificates
    let anchors = Rc::new(RefCell::new(Vec::new()));
    let a1 = anchors.clone();
    // shadow: the same installer with a runner that changes nothing, so the kernel keeps only BIRD's routes
    let ip = if c.shadow {
        IpRoute::with_runner(c.hops.clone(), c.metric, Box::new(|_| Ok(())))
    } else {
        IpRoute::new(c.hops.clone(), c.metric)
    };
    let router = Router::new(&c.me, list.clone(), ip);
    let sock = UdpSocket::bind(c.bind).map_err(|e| format!("bind {}: {e}", c.bind))?;
    let t0 = Instant::now();
    let mut d = Daemon::new(
        &c.me,
        sock,
        c.neighbours.clone(),
        router,
        Box::new(move |m| {
            match record_signer(m, &a1.borrow(), unix_now()).or_else(|| d1.borrow().signer(m)) {
                Some(signer) => signer,
                None => s1.borrow().signer(m),
            }
        }),
        Box::new(move |fp, chain| s2.borrow().member_key(fp, chain)),
        0,
    )
    .map_err(|e| e.to_string())?;
    // third-party address blocks: a holder without a callsign reaches RF only under a licensed callsign
    for &p in &c.rf {
        d.set_rf(p);
    }
    if let Some(hub) = c.attached.clone() {
        // every neighbour that is not a hub of the list presents a hub-issued router certificate (HAM-0026)
        let gated: Vec<usize> = c
            .neighbours
            .iter()
            .enumerate()
            .filter(|(_, n)| !list.hubs.iter().any(|(h, _)| *h == n.call))
            .map(|(i, _)| i)
            .collect();
        let s3 = store.clone();
        // the router has no wall clock: the hub's time comes from its signed messages
        d.require_admission(
            &gated,
            Box::new(move |r, peer, chain| {
                r.admit_hub_issued(&s3.borrow(), peer, chain, &hub, None)
                    .is_ok()
            }),
        );
    }
    if let Some(p) = &c.present {
        let pem = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
        let chain = openssl::x509::X509::stack_from_pem(&pem)
            .map_err(|e| format!("{}: {e}", p.display()))?
            .iter()
            .map(|x| x.to_der().map_err(|e| e.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        d.present(chain);
    }
    let publish = match c.publish {
        Some(a) => {
            let l = std::net::TcpListener::bind(a).map_err(|e| format!("publish {a}: {e}"))?;
            l.set_nonblocking(true).map_err(|e| e.to_string())?;
            Some(l)
        }
        None => None,
    };
    let mut own = c.own.as_ref().map(|o| OwnPublisher::new(&c.me, o));
    let mut revoked_written: Option<Vec<u8>> = None;
    let mut last_reload = 0u64;
    let mut last_shadow = 0u64;
    let mut last_diffs: Option<Vec<shadow::Diff>> = None;
    loop {
        let now = t0.elapsed().as_secs();
        if now == 0 || now.saturating_sub(last_reload) >= 60 {
            last_reload = now;
            match load_store(&c) {
                Ok(s) => {
                    s.inherit(&store.borrow());
                    *store.borrow_mut() = s;
                }
                Err(e) => eprintln!("hams_node_linkstate: keeping the old certificates: {e}"),
            }
            // the anchors of an approval are the pinned issuer keys (hams.com's, plus any the operator adds)
            match std::fs::read_to_string(&c.issuer_keys)
                .map_err(|e| format!("{}: {e}", c.issuer_keys.display()))
                .and_then(|t| issuer_keys(&t))
            {
                Ok(keys) => {
                    anchors.borrow_mut().clone_from(&keys);
                    let flooded = d.router().node().delegation_files();
                    let mut held = delegations.borrow_mut();
                    let before = held.list();
                    for e in held.reload(&c.delegations, &flooded, &keys, unix_now()) {
                        eprintln!("hams_node_linkstate: delegation: {e}");
                    }
                    let after = held.list();
                    if before != after {
                        d.router().set_delegations(after);
                    }
                }
                Err(e) => eprintln!("hams_node_linkstate: keeping the old delegations: {e}"),
            }
            if let Some(p) = &c.interest {
                match std::fs::read_to_string(p)
                    .map_err(|e| e.to_string())
                    .and_then(|t| interest(&t))
                {
                    Ok(i) => d.router().set_interest(i),
                    Err(e) => eprintln!("hams_node_linkstate: keeping the old interest set: {e}"),
                }
            }
        }
        d.step(now).map_err(|e| e.to_string())?;
        if let Some(l) = &publish {
            local_publish::serve(l, &mut d, now);
        }
        if let Some(o) = &mut own {
            if let Err(e) = o.step(&mut d, now) {
                eprintln!("hams_node_linkstate: own routing file: {e}");
            }
        }
        if let (Some(hub), Some(out)) = (&c.attached, &c.hub_revoked_out) {
            let held = d.router().hub_revoked_file(hub).map(<[u8]>::to_vec);
            if held.is_some() && held != revoked_written {
                match std::fs::write(out, held.as_deref().unwrap_or_default()) {
                    Ok(()) => revoked_written = held,
                    Err(e) => eprintln!("hams_node_linkstate: {}: {e}", out.display()),
                }
            }
        }
        if c.shadow && now.saturating_sub(last_shadow) >= 60 {
            last_shadow = now;
            shadow_report(&mut d, &c.hops, &mut last_diffs);
        }
        for e in d.router().take_errors() {
            eprintln!("hams_node_linkstate: {e}");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}
