//! A hub publishing its own routing file (HAM-0024 sections 3 and 6): [`own_file`] of the links whose neighbours are heard, signed
//! with the operator's member certificate key and handed to the flood node, when its bytes differ from the file held for the channel
//! and at least every 24 hours. The key and the chain are read at each publication, so a renewed certificate is picked up.

use crate::daemon::Daemon;
use crate::flood::route_channel;
use crate::linkconf::Own;
use crate::local_publish::pem_chain;
use crate::lsdb::Installer;
use crate::routing::sign_route_head;
use crate::{router::own_file, sha256};
use p256::ecdsa::SigningKey;
use p256::pkcs8::DecodePrivateKey;
use std::collections::BTreeSet;

/// A file that has not changed is published again after this many seconds.
const REFRESH_SECS: u64 = 24 * 60 * 60;
/// After a refused or failed publication the next try waits this long.
const RETRY_SECS: u64 = 60;

// [@ANCHOR: hams_net_own_publish]
/// The state of one hub's publications. Call [`OwnPublisher::step`] in the daemon's loop.
pub struct OwnPublisher<'a> {
    me: &'a str,
    own: &'a Own,
    /// Monotonic second of the last publication.
    last: Option<u64>,
    checked: Option<u64>,
    retry_at: u64,
}

impl<'a> OwnPublisher<'a> {
    /// Nothing published yet.
    pub fn new(me: &'a str, own: &'a Own) -> Self {
        OwnPublisher {
            me,
            own,
            last: None,
            checked: None,
            retry_at: 0,
        }
    }

    // [@ANCHOR: hams_net_own_publish_step]
    /// Publish if due; looks once a second. `now` is the daemon's monotonic second.
    pub fn step<I: Installer>(&mut self, d: &mut Daemon<I>, now: u64) -> Result<(), String> {
        if self.checked == Some(now) || now < self.retry_at {
            return Ok(());
        }
        self.checked = Some(now);
        let live = d.live_links(&self.own.links, now);
        let file = own_file(
            self.me,
            self.own.block,
            &self.own.links,
            &live,
            &BTreeSet::new(),
            now,
        );
        let held = d.head(&route_channel(self.me));
        let same = held
            .as_ref()
            .is_some_and(|m| m.file_sha256 == sha256(&file));
        if same
            && self
                .last
                .is_some_and(|t| now.saturating_sub(t) < REFRESH_SECS)
        {
            return Ok(());
        }
        let done = self.publish(d, file, held.map_or(0, |m| m.seq), now);
        match done {
            Ok(()) => self.last = Some(now),
            Err(_) => self.retry_at = now + RETRY_SECS,
        }
        done
    }

    // [@ANCHOR: hams_net_own_publish_sign]
    /// Sign `file` and hand it to the daemon. The `seq` is above the held one and at least the clock, so a restarted hub is not
    /// behind what its neighbours hold.
    fn publish<I: Installer>(
        &self,
        d: &mut Daemon<I>,
        file: Vec<u8>,
        held_seq: u64,
        now: u64,
    ) -> Result<(), String> {
        let read = |p: &std::path::Path| {
            std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
        };
        let key = SigningKey::from_pkcs8_pem(&read(&self.own.key)?)
            .map_err(|e| format!("{}: {e}", self.own.key.display()))?;
        let chain = pem_chain(&read(&self.own.chain)?);
        let leaf = chain
            .first()
            .ok_or_else(|| format!("{}: no certificate", self.own.chain.display()))?;
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs();
        let seq = unix.max(held_seq.saturating_add(1));
        let mut head = sign_route_head(&key, sha256(leaf), self.me, seq, unix, &file);
        head.chain = chain;
        d.inject(head, file, now)
    }
}
