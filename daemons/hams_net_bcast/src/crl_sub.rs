// SPDX-License-Identifier: AGPL-3.0-or-later
//! A node's subscription to the two CRL channels, `hams.com/crl-identity` and `hams.com/crl-relay` (HAM-0006 sections 6 and 7.2):
//! the `SUB` and cookie datagrams and what to do with a message pushed by the upstream. No sockets and no files: the caller passes
//! the datagram and what it holds, and accepts datagrams from its upstream only.
//! Every datagram begins with the sender's callsign (section 11): one byte of length, then the callsign; www.ham, a server and not
//! a radio station, sends a length of zero.

use crate::{
    channel_id, decode, issuer_signer, receive, Action, ChannelId, Held, SeqTable, Signer,
};
use std::collections::HashMap;

/// The channels followed, by the name under `hams.com`.
pub const CHANNELS: [&str; 2] = ["crl-identity", "crl-relay"];
/// A `SUB` is repeated this often, seconds (the upstream drops it after 1800).
pub const REFRESH_S: u64 = 600;

const TAG_SUB: u8 = 1;
const TAG_COOKIE: u8 = 2;
/// Tag, channel id, cookie.
const COOKIE_LEN: usize = 25;
/// The longest sender callsign a frame may carry.
pub const MAX_CALL: usize = 16;

// [@ANCHOR: hams_net_crl_sub_unframe]
/// The body after the sender's callsign; `None` when that field is too long, cut off or not callsign characters.
fn unframe(b: &[u8]) -> Option<&[u8]> {
    let (&len, rest) = b.split_first()?;
    let len = usize::from(len);
    if len > MAX_CALL || rest.len() < len {
        return None;
    }
    let (call, body) = rest.split_at(len);
    call.iter().all(|&c| is_call_char(c)).then_some(body)
}

fn is_call_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'/' || c == b'-'
}

// [@ANCHOR: hams_net_crl_sub_have]
/// What is held of a channel: its `seq` (0: none) and the DER file, when there is one.
#[derive(Debug, Default)]
pub struct Have {
    /// The CRL number held.
    pub seq: u64,
    /// The CRL held (DER): the base a pushed patch applies to.
    pub der: Option<Vec<u8>>,
}

// [@ANCHOR: hams_net_crl_sub_got]
/// What to do after a datagram.
#[derive(Debug, PartialEq, Eq)]
pub enum Got {
    /// Nothing: not for us, not verified, or not newer than what is held.
    Nothing,
    /// Send this datagram back to the upstream.
    Send(Vec<u8>),
    /// A verified newer CRL: keep it.
    Store {
        /// The channel.
        name: &'static str,
        /// Its CRL number.
        seq: u64,
        /// The CRL (DER).
        der: Vec<u8>,
    },
    /// A verified newer version whose file did not come with it: download it.
    Fetch,
}

// [@ANCHOR: hams_net_crl_sub]
/// The subscriber: the pinned issuer keys and the upstream's cookies.
pub struct CrlSub {
    call: String,
    signers: Vec<([u8; 32], Signer)>,
    cookies: HashMap<ChannelId, [u8; 8]>,
}

/// The channel with this id, if it is one followed.
fn followed(id: &[u8]) -> Option<&'static str> {
    CHANNELS
        .into_iter()
        .find(|name| channel_id("hams.com", name) == *id)
}

impl CrlSub {
    // [@ANCHOR: hams_net_crl_sub_new]
    /// A subscriber that sends as the station `call` and believes messages signed by these relay issuer keys. `None` when
    /// `call` is not a callsign a frame can carry: a transmission must identify its sender.
    pub fn new(call: &str, keys: &[[u8; 65]]) -> Option<Self> {
        if call.is_empty() || call.len() > MAX_CALL || !call.bytes().all(is_call_char) {
            return None;
        }
        Some(Self {
            call: call.to_ascii_uppercase(),
            signers: keys.iter().map(issuer_signer).collect(),
            cookies: HashMap::new(),
        })
    }

    // [@ANCHOR: hams_net_crl_sub_sub]
    /// The `SUB` datagram for a channel: this station's callsign, then tag 1, channel id, the `seq` held, the upstream's cookie (zeros before it gave one).
    pub fn sub(&self, name: &str, have_seq: u64) -> Vec<u8> {
        let id = channel_id("hams.com", name);
        let mut b = vec![self.call.len() as u8];
        b.extend_from_slice(self.call.as_bytes());
        b.push(TAG_SUB);
        b.extend_from_slice(&id);
        b.extend_from_slice(&have_seq.to_be_bytes());
        b.extend_from_slice(self.cookies.get(&id).unwrap_or(&[0; 8]));
        b
    }

    // [@ANCHOR: hams_net_crl_sub_handle]
    /// One datagram from the upstream. `have` reads what is held of a channel. A CRL message is exempt from the clock check
    /// (HAM-0006 section 6.1); its CRL number must be above the one held.
    pub fn handle(&mut self, datagram: &[u8], have: impl Fn(&str) -> Have) -> Got {
        let Some(datagram) = unframe(datagram) else {
            return Got::Nothing;
        };
        if datagram.len() == COOKIE_LEN && datagram[0] == TAG_COOKIE {
            return self.on_cookie(&datagram[1..], have);
        }
        let Some(m) = decode(datagram) else {
            return Got::Nothing;
        };
        let Some(name) = followed(&m.channel) else {
            return Got::Nothing;
        };
        let Some((_, signer)) = self.signers.iter().find(|(f, _)| *f == m.cert_fingerprint) else {
            return Got::Nothing;
        };
        let held = have(name);
        if m.seq <= held.seq {
            return Got::Nothing;
        }
        let base = held.der.as_deref().map(|bytes| Held {
            seq: held.seq,
            bytes,
        });
        match receive(&m, signer, None, &mut SeqTable::default(), base.as_ref()) {
            Action::Store(der) => Got::Store {
                name,
                seq: m.seq,
                der,
            },
            Action::Fetch => Got::Fetch,
            Action::Drop(_) => Got::Nothing,
        }
    }

    // [@ANCHOR: hams_net_crl_sub_on_cookie]
    /// The upstream's cookie for a channel (`rest`: channel id and cookie): keep it and repeat the `SUB` with it.
    fn on_cookie(&mut self, rest: &[u8], have: impl Fn(&str) -> Have) -> Got {
        let (id, cookie) = rest.split_at(16);
        let (Some(name), Ok(cookie)) = (followed(id), <[u8; 8]>::try_from(cookie)) else {
            return Got::Nothing;
        };
        if self.cookies.insert(channel_id("hams.com", name), cookie) == Some(cookie) {
            return Got::Nothing;
        }
        Got::Send(self.sub(name, have(name).seq))
    }
}
