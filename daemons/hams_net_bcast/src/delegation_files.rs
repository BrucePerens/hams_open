//! The delegation records a node is configured with (`delegation FILE`), verified and kept: the router gets the delegations,
//! and each issuer's key signs that issuer's two list channels (HAM-0024 section 8).

use crate::delegation::Delegation;
use crate::delegation_proof::{verify, Verified, MAX_RECORD, RIR_TALS};
use crate::flood::{
    delegation_channel, issuer_grants_channel, issuer_list_channel, DELEGATION_NAME,
};
use crate::{Message, Signer, FORMAT_WHOLE};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;

/// The line that, after a record, withdraws it (only on its delegation channel, so only the delegation's key can say it).
pub const WITHDRAWN: &str = "withdrawn\n";

// [@ANCHOR: hams_net_delegation_files_flooded]
/// A file of a delegation channel: its record, and whether it is withdrawn. The proof is verified either way.
fn flooded(file: &[u8], anchors: &[[u8; 65]], now: u64) -> Option<(Verified, bool)> {
    let (record, gone) = match file.strip_suffix(WITHDRAWN.as_bytes()) {
        Some(r) => (r, true),
        None => (file, false),
    };
    Some((verify(record, &RIR_TALS, anchors, now).ok()?, gone))
}

// [@ANCHOR: hams_net_delegation_files_record_signer]
/// `None` when the message is not on a delegation channel. On one, `Some(Some(_))` only when the message carries the whole
/// file, the record verifies, the channel is that of its issuer and prefix, and the record's own key is the signer.
pub fn record_signer(m: &Message, anchors: &[[u8; 65]], now: u64) -> Option<Option<Signer>> {
    if !m.name.starts_with(DELEGATION_NAME) {
        return None;
    }
    let check = || {
        if m.delta_format != FORMAT_WHOLE || crate::sha256(&m.payload) != m.file_sha256 {
            return None;
        }
        let (v, _) = flooded(&m.payload, anchors, now)?;
        let d = &v.delegation;
        let text = std::str::from_utf8(&m.payload).ok()?;
        let prefix = text.lines().nth(1)?.strip_prefix("prefix ")?;
        if m.namespace != d.issuer || m.channel != delegation_channel(&d.issuer, prefix) {
            return None;
        }
        let (fingerprint, mut signer) = crate::issuer_signer(&v.key);
        signer.callsign = d.issuer.clone();
        (fingerprint == m.cert_fingerprint).then_some(signer)
    };
    Some(check())
}

// [@ANCHOR: hams_net_delegation_files]
/// The records that verified, by file.
#[derive(Default)]
pub struct Delegations {
    held: HashMap<PathBuf, (Vec<u8>, Verified)>,
    in_force: Vec<Verified>,
}

// [@ANCHOR: hams_net_delegation_files_read]
/// At most [`MAX_RECORD`] bytes and one more, so an oversized file is seen as such.
fn read(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_RECORD as u64 + 1)
        .read_to_end(&mut out)?;
    Ok(out)
}

impl Delegations {
    // [@ANCHOR: hams_net_delegation_files_reload]
    /// Read the files again. A missing file withdraws its delegation; an unreadable or refused one keeps the last good record
    /// (stale data never locks anyone out); an unchanged one is not verified again. `from_neighbours` are the files of the
    /// delegation channels ([`crate::flood::Node::delegation_files`]), verified each time; a withdrawal there also withdraws
    /// the same record given as a file. Returns what to say in the log.
    pub fn reload(
        &mut self,
        paths: &[PathBuf],
        from_neighbours: &[Vec<u8>],
        anchors: &[[u8; 65]],
        now: u64,
    ) -> Vec<String> {
        let mut errors = Vec::new();
        self.held.retain(|p, _| paths.contains(p));
        for p in paths {
            match read(p) {
                Ok(bytes) => {
                    if self.held.get(p).is_some_and(|(b, _)| *b == bytes) {
                        continue;
                    }
                    match verify(&bytes, &RIR_TALS, anchors, now) {
                        Ok(v) => {
                            self.held.insert(p.clone(), (bytes, v));
                        }
                        Err(e) => errors.push(format!("{}: refused: {e:?}", p.display())),
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    self.held.remove(p);
                }
                Err(e) => errors.push(format!("{}: {e}", p.display())),
            }
        }
        let (withdrawn, live): (Vec<_>, Vec<_>) = from_neighbours
            .iter()
            .filter_map(|f| flooded(f, anchors, now))
            .partition(|(_, gone)| *gone);
        let mut all: Vec<Verified> = Vec::new();
        for v in paths
            .iter()
            .filter_map(|p| self.held.get(p).map(|(_, v)| v))
            .chain(live.iter().map(|(v, _)| v))
        {
            let gone = withdrawn.iter().any(|(w, _)| {
                w.key == v.key
                    && w.delegation.issuer == v.delegation.issuer
                    && w.delegation.prefix == v.delegation.prefix
            });
            if !gone
                && !all
                    .iter()
                    .any(|o| o.delegation == v.delegation && o.key == v.key)
            {
                all.push(v.clone());
            }
        }
        // one issuer name with two keys is two claimants of its channels: neither is used
        self.in_force = all
            .iter()
            .filter(|v| {
                let clash = all
                    .iter()
                    .any(|o| o.delegation.issuer == v.delegation.issuer && o.key != v.key);
                if clash {
                    errors.push(format!(
                        "issuer {} is named with two keys: refused",
                        v.delegation.issuer
                    ));
                }
                !clash
            })
            .cloned()
            .collect();
        errors
    }

    // [@ANCHOR: hams_net_delegation_files_list]
    /// The delegations for [`crate::router::Router::set_delegations`].
    pub fn list(&self) -> Vec<Delegation> {
        self.in_force.iter().map(|v| v.delegation.clone()).collect()
    }

    // [@ANCHOR: hams_net_delegation_files_signer]
    /// `None` when the message is not on a delegated issuer's list channel (the certificate store decides). On one, only the
    /// delegation's key signs: `Some(None)` for any other.
    pub fn signer(&self, m: &Message) -> Option<Option<Signer>> {
        let v = self.in_force.iter().find(|v| {
            let i = &v.delegation.issuer;
            m.namespace == *i
                && (m.channel == issuer_list_channel(i) || m.channel == issuer_grants_channel(i))
        })?;
        let (fingerprint, mut signer) = crate::issuer_signer(&v.key);
        signer.callsign = v.delegation.issuer.clone();
        Some((fingerprint == m.cert_fingerprint).then_some(signer))
    }
}
