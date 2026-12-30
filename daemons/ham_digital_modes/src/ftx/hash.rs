// SPDX-License-Identifier: AGPL-3.0-or-later
//! Callsign hashes of the 77-bit message (docs/references/FTX_CODEC_SPEC.md, "Hashed calls"): the
//! 10-, 12- and 22-bit hash of a call, and the table of calls seen so far that resolves a received
//! hash back to a call.

const BASE38: &str = " 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ/";
/// Most recent 22-bit-hash entries kept.
const MAX22: usize = 1000;

/// The base-38 number of the first 11 characters of a call, left-justified and blank padded.
// [@ANCHOR: ftx_call_n58]
pub fn call_n58(call: &str) -> Option<u64> {
    let mut n = 0u64;
    let mut it = call.bytes();
    for _ in 0..11 {
        let c = it.next().unwrap_or(b' ');
        n = n * 38 + BASE38.bytes().position(|x| x == c)? as u64;
    }
    Some(n)
}

/// Hash of a call to `m` bits (1 to 32, else `None`): the top `m` bits of the low 64 bits of `47055833459 * n58`.
// [@ANCHOR: ftx_hash_call]
pub fn hash_call(call: &str, m: u32) -> Option<u32> {
    // The result is a u32 and the shift below needs 0 < m <= 64; wider or empty hashes are not a thing.
    if m == 0 || m > 32 {
        return None;
    }
    let n = call_n58(call)?;
    Some((n.wrapping_mul(47_055_833_459) >> (64 - m)) as u32)
}

// [@ANCHOR: ham_digital_modes_ftx_hashes]
/// Calls seen in received messages, looked up by their 10-, 12- or 22-bit hash.
#[derive(Clone, Debug)]
pub struct Hashes {
    c10: Vec<String>,
    c12: Vec<String>,
    /// Newest first.
    c22: Vec<(u32, String)>,
}

impl Default for Hashes {
    // [@ANCHOR: ftx_default]
    fn default() -> Self {
        Hashes {
            c10: vec![String::new(); 1024],
            c12: vec![String::new(); 4096],
            c22: Vec::new(),
        }
    }
}

impl Hashes {
    /// Remember a call (angle brackets stripped; calls shorter than 3 characters are ignored).
    // [@ANCHOR: ftx_hashes_save]
    pub fn save(&mut self, call: &str) {
        let c = call.trim().trim_start_matches('<');
        let c = c.split('>').next().unwrap_or("").trim();
        if c.len() < 3 || c.len() > 13 {
            return;
        }
        let (Some(h10), Some(h12), Some(h22)) =
            (hash_call(c, 10), hash_call(c, 12), hash_call(c, 22))
        else {
            return;
        };
        self.c10[h10 as usize] = c.to_string();
        self.c12[h12 as usize] = c.to_string();
        if let Some(i) = self.c22.iter().position(|e| e.0 == h22) {
            self.c22.remove(i);
        }
        self.c22.insert(0, (h22, c.to_string()));
        self.c22.truncate(MAX22);
    }

    // [@ANCHOR: ftx_show]
    fn show(c: &str) -> String {
        if c.is_empty() {
            "<...>".into()
        } else {
            format!("<{c}>")
        }
    }

    /// `<CALL>` for a 10-bit hash, `<...>` if unknown.
    // [@ANCHOR: ftx_hashes_get10]
    pub fn get10(&self, n: u32) -> String {
        Self::show(self.c10.get(n as usize).map_or("", |s| s))
    }

    /// `<CALL>` for a 12-bit hash, `<...>` if unknown.
    // [@ANCHOR: ftx_hashes_get12]
    pub fn get12(&self, n: u32) -> String {
        Self::show(self.c12.get(n as usize).map_or("", |s| s))
    }

    /// `<CALL>` for a 22-bit hash, `<...>` if unknown.
    // [@ANCHOR: ftx_hashes_get22]
    pub fn get22(&self, n: u32) -> String {
        Self::show(self.c22.iter().find(|e| e.0 == n).map_or("", |e| &e.1))
    }
}
