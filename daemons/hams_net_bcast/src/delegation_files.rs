//! The delegation records a node is configured with (`delegation FILE`), verified and kept: the router gets the delegations,
//! and each issuer's key signs that issuer's two list channels (HAM-0024 section 8).

use crate::delegation::Delegation;
use crate::delegation_proof::{verify, Verified, MAX_RECORD, RIR_TALS};
use crate::flood::{issuer_grants_channel, issuer_list_channel};
use crate::{Message, Signer};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;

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
    /// (stale data never locks anyone out); an unchanged one is not verified again. Returns what to say in the log.
    pub fn reload(&mut self, paths: &[PathBuf], anchors: &[[u8; 65]], now: u64) -> Vec<String> {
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
        // one issuer name with two keys is two claimants of its channels: neither is used
        self.in_force = paths
            .iter()
            .filter_map(|p| self.held.get(p).map(|(_, v)| v))
            .filter(|v| {
                let clash = self
                    .held
                    .values()
                    .any(|(_, o)| o.delegation.issuer == v.delegation.issuer && o.key != v.key);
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
