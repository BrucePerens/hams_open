//! Host-table store and renderer (design note `docs/design/hams-net-host-tables.md`, sections 3 and 6): the channel versions kept
//! zstd-compressed on persistent storage, the merge of everything held into one hosts file, and the dotfile-then-rename write
//! that lets dnsmasq read it. The caller ranks the entries (`rank`), polls on its own schedule and signals dnsmasq.

use crate::hosts::{merge, parse, Entry};
use crate::rank::Ranker;
use std::fs;
use std::io;
use std::path::Path;

/// The namespace of the aggregate channel `hams.com/hosts`.
const AGGREGATE_NS: &str = "hams.com";
/// zstd level for stored channels.
const LEVEL: i32 = 19;
/// Name of the rendered hosts file inside the output directory.
pub const HOSTS_FILE: &str = "hosts";

// [@ANCHOR: hams_net_store_file_name]
/// The store file name of a channel: `K6BP/hosts` is `K6BP~hosts.zst`.
fn file_name(channel: &str) -> String {
    format!("{}.zst", channel.replace('/', "~"))
}

// [@ANCHOR: hams_net_store_write_atomic]
/// Write `bytes` to `dir/name` through a dotfile in the same directory and a rename (dnsmasq ignores dotfiles).
fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{name}.new"));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, dir.join(name))
}

// [@ANCHOR: hams_net_store_save]
/// Keep one channel's current file, compressed, replacing the stored version.
pub fn save(dir: &Path, channel: &str, file: &[u8]) -> io::Result<()> {
    write_atomic(dir, &file_name(channel), &zstd::encode_all(file, LEVEL)?)
}

// [@ANCHOR: hams_net_store_load]
/// Every stored channel as `(channel, file)`, in channel order. A file that does not decompress is skipped.
pub fn load(dir: &Path) -> io::Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    };
    for ent in rd {
        let ent = ent?;
        let name = ent.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".zst").filter(|_| !name.starts_with('.')) else {
            continue;
        };
        if let Ok(file) = zstd::decode_all(fs::read(ent.path())?.as_slice()) {
            out.push((stem.replacen('~', "/", 1), file));
        }
    }
    out.sort();
    Ok(out)
}

// [@ANCHOR: hams_net_store_merged]
/// The merged table of everything held: owner channels (any channel whose namespace is not `hams.com`) are read as that callsign's
/// and win over the aggregate for that callsign. Returns the entries in canonical order and the number of lines dropped.
pub fn merged(channels: &[(String, Vec<u8>)]) -> (Vec<Entry>, usize) {
    let mut dropped = 0;
    let mut owners: Vec<(String, Vec<Entry>)> = Vec::new();
    let mut aggregate = Vec::new();
    for (channel, file) in channels {
        let ns = channel.split('/').next().unwrap_or("");
        if ns == AGGREGATE_NS {
            let p = parse(file, None);
            dropped += p.dropped;
            aggregate.extend(p.entries);
        } else {
            let p = parse(file, Some(ns));
            dropped += p.dropped;
            match owners.iter_mut().find(|(c, _)| c == ns) {
                Some((_, e)) => e.extend(p.entries),
                None => owners.push((ns.to_string(), p.entries)),
            }
        }
    }
    let refs: Vec<(&str, &[Entry])> = owners
        .iter()
        .map(|(c, e)| (c.as_str(), e.as_slice()))
        .collect();
    (merge(&refs, &aggregate), dropped)
}

// [@ANCHOR: hams_net_store_publish]
/// Write the hosts file `dir/hosts` for these entries (in the order given, which the ranker chose). Returns `false` and writes
/// nothing when the file already holds exactly these bytes, so the caller only signals dnsmasq on a real change.
pub fn publish(dir: &Path, entries: &[Entry]) -> io::Result<bool> {
    let bytes = hosts_bytes(entries);
    if fs::read(dir.join(HOSTS_FILE)).is_ok_and(|old| old == bytes) {
        return Ok(false);
    }
    write_atomic(dir, HOSTS_FILE, &bytes)?;
    Ok(true)
}

// [@ANCHOR: hams_net_store_hosts_bytes]
/// The file text, one `ADDR NAME` line per entry in the given order (not re-sorted: that would undo the ranking).
fn hosts_bytes(entries: &[Entry]) -> Vec<u8> {
    let mut s = String::new();
    for e in entries {
        s.push_str(&format!("{} {}\n", e.addr, e.name));
    }
    s.into_bytes()
}

// [@ANCHOR: hams_net_store_mode]
/// Where the nearest-first costs come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// AREDN `dump-installed-routes` text.
    Babel,
    /// `ip route show` text of both families.
    Kernel,
}

// [@ANCHOR: hams_net_store_pass]
/// One render pass: load the store, merge, rank by `routes_text` (the last route text the source gave; empty keeps canonical
/// order) and publish into `out`. Returns whether the hosts file changed, which is when dnsmasq needs its signal.
pub fn pass(
    store: &Path,
    out: &Path,
    mode: Mode,
    routes_text: &str,
    ranker: &mut Ranker,
) -> io::Result<bool> {
    let (entries, _dropped) = merged(&load(store)?);
    let ranked = match mode {
        Mode::Babel => ranker.rank(&entries, &crate::rank::parse_routes(routes_text)),
        Mode::Kernel => crate::kernel::rank(&entries, &crate::kernel::parse_routes(routes_text)),
    };
    publish(out, &ranked)
}
