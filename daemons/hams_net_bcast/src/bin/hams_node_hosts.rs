//! `hams_node_hosts run --store DIR --out DIR --mode babel|kernel [--routes-cmd CMD] [--reload-cmd CMD] [--interval SECS] [--once]`
//! Every interval (default 60 s, so dnsmasq is signalled at most once a minute): read the route source, render the stored host
//! tables nearest first into `OUT/hosts`, and run the reload command when the file changed. A failed route source keeps the last
//! routes seen.

use hams_net_bcast::rank::Ranker;
use hams_net_bcast::store::{pass, Mode};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

const BABEL_CMD: &str = "echo dump-installed-routes | socat - UNIX-CONNECT:/var/run/babel.sock";
const KERNEL_CMD: &str = "ip -4 route show; ip -6 route show";
const RELOAD_CMD: &str = "/etc/init.d/dnsmasq reload";

// [@ANCHOR: hams_net_node_hosts_sh]
// [@ANCHOR: hams_net_node_hosts_sh]
fn sh(cmd: &str) -> Option<String> {
    let o = Command::new("sh").arg("-c").arg(cmd).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

// [@ANCHOR: hams_net_node_hosts_main]
// [@ANCHOR: hams_net_node_hosts_main]
fn main() {
    let mut a = std::env::args().skip(1);
    if a.next().as_deref() != Some("run") {
        eprintln!("usage: hams_node_hosts run --store DIR --out DIR --mode babel|kernel [--routes-cmd CMD] [--reload-cmd CMD] [--interval SECS] [--once]");
        std::process::exit(2);
    }
    let (mut store, mut out, mut mode) = (None, None, None);
    let (mut routes_cmd, mut reload_cmd, mut interval, mut once) =
        (None, RELOAD_CMD.to_string(), 60u64, false);
    while let Some(k) = a.next() {
        match k.as_str() {
            "--store" => store = a.next().map(PathBuf::from),
            "--out" => out = a.next().map(PathBuf::from),
            "--mode" => mode = a.next(),
            "--routes-cmd" => routes_cmd = a.next(),
            "--reload-cmd" => reload_cmd = a.next().unwrap_or_default(),
            "--interval" => interval = a.next().and_then(|v| v.parse().ok()).unwrap_or(60),
            "--once" => once = true,
            _ => {}
        }
    }
    let (Some(store), Some(out)) = (store, out) else {
        eprintln!("hams_node_hosts: --store and --out are required");
        std::process::exit(2);
    };
    let (mode, default_cmd) = match mode.as_deref() {
        Some("babel") => (Mode::Babel, BABEL_CMD),
        Some("kernel") => (Mode::Kernel, KERNEL_CMD),
        _ => {
            eprintln!("hams_node_hosts: --mode must be babel or kernel");
            std::process::exit(2);
        }
    };
    let routes_cmd = routes_cmd.unwrap_or_else(|| default_cmd.to_string());
    let (mut ranker, mut routes) = (Ranker::new(), String::new());
    loop {
        if let Some(text) = sh(&routes_cmd) {
            routes = text;
        } else {
            eprintln!("hams_node_hosts: route source failed; keeping the last routes");
        }
        match pass(&store, &out, mode, &routes, &mut ranker) {
            Ok(true) => {
                if !reload_cmd.is_empty() && sh(&reload_cmd).is_none() {
                    eprintln!("hams_node_hosts: reload command failed");
                }
            }
            Ok(false) => {}
            Err(e) => eprintln!("hams_node_hosts: {e}"),
        }
        if once {
            return;
        }
        std::thread::sleep(Duration::from_secs(interval));
    }
}
