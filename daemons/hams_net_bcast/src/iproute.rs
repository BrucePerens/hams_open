//! The real route install: `ip route replace` for the computed routes of a Hamlink router, as [`Installer`]. The next hop of a route
//! is a neighbour callsign; the configuration says which device and which link-local gateway reach it. Routes carry a protocol number of
//! their own (`proto 201`) and a metric below BGP's, so they win while they exist and are easy to tell apart. An IPv4 prefix goes through
//! the IPv6 gateway (RFC 5549).

use crate::lsdb::{Installer, Route};
use crate::routing::Prefix;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::process::Command;

/// The route protocol number of Hamlink link-state routes.
pub const PROTO: u32 = 201;
/// The default metric: lower than a BGP route's, so a link-state route is preferred.
pub const METRIC: u32 = 50;

// [@ANCHOR: hams_net_struct_runner]
/// Runs one `ip` argument list.
pub type Runner = Box<dyn FnMut(&[String]) -> Result<(), String>>;

// [@ANCHOR: hams_net_iproute_hop]
/// How to reach a neighbour: the device and, when it is not on the device's own link, the gateway.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hop {
    /// Interface name.
    pub dev: String,
    /// The neighbour's link-local address, if the link is not point-to-point.
    pub via: Option<Ipv6Addr>,
}

// [@ANCHOR: hams_net_iproute]
/// Installs routes with the `ip` command, or with the runner a test gives it.
pub struct IpRoute {
    hops: HashMap<String, Hop>,
    metric: u32,
    run: Runner,
}

impl IpRoute {
    // [@ANCHOR: hams_net_iproute_new]
    /// Routes through `hops` (by neighbour callsign), running the system `ip`.
    pub fn new(hops: HashMap<String, Hop>, metric: u32) -> Self {
        Self::with_runner(hops, metric, Box::new(run_ip))
    }

    // [@ANCHOR: hams_net_iproute_with_runner]
    /// Like [`IpRoute::new`] with another way to run the arguments (a test records them).
    pub fn with_runner(hops: HashMap<String, Hop>, metric: u32, run: Runner) -> Self {
        IpRoute { hops, metric, run }
    }
}

// [@ANCHOR: hams_net_iproute_run_ip]
/// Run `ip` with these arguments; the error is its message.
fn run_ip(args: &[String]) -> Result<(), String> {
    let o = Command::new("ip")
        .args(args)
        .output()
        .map_err(|e| format!("ip: {e}"))?;
    o.status
        .success()
        .then_some(())
        .ok_or_else(|| String::from_utf8_lossy(&o.stderr).trim().to_string())
}

// [@ANCHOR: hams_net_iproute_family]
/// `-4` or `-6` for the prefix's family.
fn family(p: &Prefix) -> &'static str {
    match p.addr {
        IpAddr::V4(_) => "-4",
        IpAddr::V6(_) => "-6",
    }
}

impl Installer for IpRoute {
    // [@ANCHOR: hams_net_iproute_install]
    /// `ip route replace PREFIX [via GW] dev DEV metric M proto 201`; an unknown neighbour is an error.
    fn install(&mut self, r: &Route) -> Result<(), String> {
        let hop = self
            .hops
            .get(&r.next_hop)
            .ok_or_else(|| format!("no device configured for neighbour {}", r.next_hop))?;
        let mut a: Vec<String> = vec![
            family(&r.prefix).into(),
            "route".into(),
            "replace".into(),
            r.prefix.to_string(),
        ];
        if let Some(v) = hop.via {
            if r.prefix.addr.is_ipv4() {
                a.push("via".into());
                a.push("inet6".into());
            } else {
                a.push("via".into());
            }
            a.push(v.to_string());
        }
        for w in [
            "dev",
            hop.dev.as_str(),
            "metric",
            &self.metric.to_string(),
            "proto",
            &PROTO.to_string(),
        ] {
            a.push(w.into());
        }
        (self.run)(&a)
    }

    // [@ANCHOR: hams_net_iproute_remove]
    /// `ip route del PREFIX proto 201`.
    fn remove(&mut self, p: &Prefix) -> Result<(), String> {
        let a = [
            family(p),
            "route",
            "del",
            &p.to_string(),
            "proto",
            &PROTO.to_string(),
        ]
        .map(String::from);
        (self.run)(&a)
    }
}
