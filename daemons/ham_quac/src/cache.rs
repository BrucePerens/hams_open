//! The certificate cache of HAM-0029 section 15. A certificate is public data; the cache only saves airtime. An entry is the chain an end
//! presented, under (callsign, short fingerprint), and every use checks it again at the verifier's own time with the newest revocation
//! list held, so a cached chain is exactly as strong as one received afresh.

use crate::trust::{short_fp, Refused, Trust, Verified};
use std::collections::HashMap;

// [@ANCHOR: ham_quac_cache_key]
/// The cache key: the callsign inside the certificate and the short fingerprint of the end certificate.
pub type CacheKey = (String, [u8; 8]);

// [@ANCHOR: ham_quac_cache_entry]
struct Entry {
    chain: Vec<Vec<u8>>,
    used: u64,
}

// [@ANCHOR: ham_quac_cert_cache]
/// Chains of the stations heard, evicting the least recently used first.
pub struct CertCache {
    cap: usize,
    tick: u64,
    map: HashMap<CacheKey, Entry>,
}

impl CertCache {
    /// A cache of at most `cap` entries (an operator setting, section 12.10).
    pub fn new(cap: usize) -> CertCache {
        CertCache {
            cap,
            tick: 0,
            map: HashMap::new(),
        }
    }

    /// How many entries are held.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Whether the cache is empty.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    // [@ANCHOR: quac_cache_admit]
    /// Verify `chain` (chain, validity at `now`, callsign rule, revocation) and store it. A chain that fails any check is not stored. The
    /// caller has already verified the signature of the hello the chain came with; a chain learned another way (a broadcast part, a fetch
    /// from a neighbour) is passed here and stored only if it verifies.
    pub fn admit(
        &mut self,
        trust: &Trust,
        chain: &[Vec<u8>],
        now: u64,
    ) -> Result<Verified, Refused> {
        let v = trust.verify(chain, now)?;
        self.store_verified(chain, &v);
        Ok(v)
    }

    // [@ANCHOR: quac_cache_certcache_store_verified]
    /// Store a chain that `v` came from, once the signature that goes with it has been checked too.
    pub fn store_verified(&mut self, chain: &[Vec<u8>], v: &Verified) {
        self.tick += 1;
        self.map.insert(
            (v.callsign.clone(), v.fp),
            Entry {
                chain: chain.to_vec(),
                used: self.tick,
            },
        );
        while self.map.len() > self.cap {
            let oldest = self
                .map
                .iter()
                .min_by_key(|(_, e)| e.used)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => self.map.remove(&k),
                None => break,
            };
        }
    }

    // [@ANCHOR: quac_cache_lookup]
    /// The verified chain for (`callsign`, `fp`), judged again now. An entry that is missing, expired, revoked, damaged, or whose
    /// certificate is not the one named is not returned, and a bad one is removed. The caller still checks the hello's signature under the
    /// returned key.
    pub fn lookup(
        &mut self,
        trust: &Trust,
        callsign: &str,
        fp: &[u8; 8],
        now: u64,
    ) -> Option<Verified> {
        let key = (callsign.to_string(), *fp);
        let entry = self.map.get(&key)?;
        let ok = trust.verify(&entry.chain, now).ok().filter(|v| {
            v.callsign == key.0
                && v.fp == key.1
                && entry.chain.first().is_some_and(|c| short_fp(c) == *fp)
        });
        match ok {
            Some(v) => {
                self.tick += 1;
                if let Some(e) = self.map.get_mut(&key) {
                    e.used = self.tick;
                }
                Some(v)
            }
            None => {
                self.map.remove(&key);
                None
            }
        }
    }

    // [@ANCHOR: quac_cache_purge]
    /// Remove every entry that is expired or revoked at `now`, as when a revocation list arrives. Returns how many were removed.
    pub fn purge(&mut self, trust: &Trust, now: u64) -> usize {
        let before = self.map.len();
        self.map.retain(|k, e| {
            trust
                .verify(&e.chain, now)
                .is_ok_and(|v| v.callsign == k.0 && v.fp == k.1)
        });
        before - self.map.len()
    }

    /// Put a chain in the cache without any check. Only for tests of the fail-closed paths: it stands for an entry that was damaged or
    /// planted; production code never calls it.
    #[doc(hidden)]
    pub fn plant(&mut self, callsign: &str, fp: [u8; 8], chain: Vec<Vec<u8>>) {
        self.tick += 1;
        self.map.insert(
            (callsign.to_string(), fp),
            Entry {
                chain,
                used: self.tick,
            },
        );
    }
}
