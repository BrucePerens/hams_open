//! hams_flow_inspect: answers nftables NFQUEUE for flows toward RF (HAM-0023).
//! Usage: hams_flow_inspect [--queue N] [--counts FILE]
use hams_flow_inspect::flow::{Decision, Inspector};
use hams_flow_inspect::nfq::{parse_queued, Queue};
use std::time::{Duration, Instant};

/// Bit of the packet mark (and then the conntrack mark) that means "this flow passed".
const PASS_BIT: u32 = 0x8000_0000;

// [@ANCHOR: hams_flow_inspect_main]
fn main() {
    let mut queue = 97u16;
    let mut counts_path = String::from("/run/hams-flow-inspect.counts");
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match (a.as_str(), args.next()) {
            ("--queue", Some(v)) => queue = v.parse().unwrap_or_else(|_| usage()),
            ("--counts", Some(v)) => counts_path = v,
            _ => usage(),
        }
    }
    if let Err(e) = run(queue, &counts_path) {
        eprintln!("hams_flow_inspect: {e}");
        std::process::exit(1);
    }
}

fn usage() -> ! {
    eprintln!("usage: hams_flow_inspect [--queue N] [--counts FILE]");
    std::process::exit(2);
}

// [@ANCHOR: hams_flow_inspect_run_loop]
fn run(queue: u16, counts_path: &str) -> std::io::Result<()> {
    let q = Queue::open(queue)?;
    let mut insp = Inspector::new();
    let mut buf = vec![0u8; 70000];
    let mut written = Instant::now();
    let mut dirty = false;
    loop {
        let n = q.recv(&mut buf)?;
        let now = Instant::now();
        for p in parse_queued(&buf[..n]) {
            let d = insp.packet(p.ip, now);
            match d {
                Decision::Accept => q.verdict(p.id, true, None)?,
                Decision::AcceptMark => q.verdict(p.id, true, Some(p.mark | PASS_BIT))?,
                Decision::Drop(kind, cause) => {
                    if cause != "bad flow" {
                        eprintln!(
                            "hams_flow_inspect: dropped {kind} {}: {cause}",
                            Inspector::describe(p.ip)
                        );
                    }
                    q.verdict(p.id, false, None)?;
                    dirty = true;
                }
            }
        }
        insp.sweep(now);
        if (dirty || n == 0) && now.duration_since(written) >= Duration::from_secs(1) {
            write_counts(counts_path, &insp);
            written = now;
            dirty = false;
        }
    }
}

// [@ANCHOR: hams_flow_inspect_write_counts]
fn write_counts(path: &str, insp: &Inspector) {
    let mut lines: Vec<String> = insp
        .counts
        .iter()
        .map(|(k, v)| format!("{k} {v}"))
        .collect();
    lines.push(format!("flows {}", insp.flows()));
    lines.sort();
    let tmp = format!("{path}.tmp");
    if std::fs::write(&tmp, lines.join("\n") + "\n").is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}
