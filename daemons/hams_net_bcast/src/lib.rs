//! Hamlink reliable broadcast, the part the relay and the node packages share (design note
//! `docs/design/hams-net-reliable-broadcast.md` in hams_shared, sections 1.2 and 2.2): channel id, the signed message and
//! its canonical signing bytes, envelope verification, delta apply with the SHA-256 check, and the per-(channel,
//! certificate serial) `seq` rule. No networking, no certificate-chain or CRL checking: the caller resolves the
//! signing certificate into a [`Signer`] (chain, CRL and fingerprint lookup are the relay's job) and supplies the clock.

#[cfg(feature = "x509")]
pub mod certs;
pub mod crl_sub;
pub mod daemon;
pub mod delegation;
#[cfg(feature = "x509")]
pub mod delegation_files;
#[cfg(feature = "x509")]
pub mod delegation_proof;
pub mod flood;
pub mod hosts;
pub mod hub_cert;
#[cfg(feature = "x509")]
pub mod hub_issue;
pub mod hub_publish;
pub mod iproute;
pub mod kernel;
pub mod linkconf;
pub mod local_publish;
pub mod lsdb;
pub mod own_publish;
pub mod probe;
pub mod rank;
pub mod router;
pub mod routing;
pub mod shadow;
pub mod store;

use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;

/// A whole file fetched by HTTP is at most this many bytes (decision D4); a patch's output is capped to it.
pub const MAX_FILE: usize = 1 << 20;
/// A message payload (a delta or one piece) is at most this many bytes.
pub const MAX_PAYLOAD: usize = 64 << 10;
/// zstd patch-from needs a window as large as the file; a receiver refuses a larger one (8 MiB).
const WINDOW_LOG_MAX: u32 = 23;
/// A message carries at most this many certificates (the signer's and the ones above it) ...
pub const MAX_CHAIN: usize = 4;
/// ... and at most this many bytes of them (DER).
pub const MAX_CHAIN_BYTES: usize = 4096;
/// A message may be issued at most this many seconds ahead of the receiver's clock.
pub const MAX_AHEAD: u64 = 24 * 3600;

/// `delta_format` 0: the payload is the whole file, or empty for a head.
pub const FORMAT_WHOLE: u8 = 0;
/// `delta_format` 1: the payload is a zstd patch-from the previous version.
pub const FORMAT_ZSTD: u8 = 1;

// [@ANCHOR: hams_net_bcast_channel_id_type]
/// 16-byte channel id on the wire.
pub type ChannelId = [u8; 16];

// [@ANCHOR: hams_net_bcast_channel_id]
/// `SHA-256("hams-bcast-v1\0" || namespace || 0x00 || name)[0..16]`.
pub fn channel_id(namespace: &str, name: &str) -> ChannelId {
    let mut h = Sha256::new();
    h.update(b"hams-bcast-v1\0");
    h.update(namespace.as_bytes());
    h.update([0]);
    h.update(name.as_bytes());
    let mut id = [0u8; 16];
    id.copy_from_slice(&h.finalize()[..16]);
    id
}

/// SHA-256 of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

// [@ANCHOR: hams_net_bcast_message]
/// One broadcast message. `namespace` and `name` travel in clear and must hash to `channel_id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// Channel id; must equal [`channel_id`] of `namespace` and `name`.
    pub channel: ChannelId,
    /// Channel namespace (a callsign, `key:<hash>` or `hams.com`).
    pub namespace: String,
    /// Channel name.
    pub name: String,
    /// The channel's counter (for the CRL, the CRL number); strictly increasing per signing certificate.
    pub seq: u64,
    /// Unix seconds the publisher issued it.
    pub issued_at: u64,
    /// Publisher callsign.
    pub pub_call: String,
    /// SHA-256 of the whole new file.
    pub file_sha256: [u8; 32],
    /// [`FORMAT_WHOLE`] or [`FORMAT_ZSTD`]; other values are reserved and make the message a bare announcement.
    pub delta_format: u8,
    /// SHA-256 fingerprint of the signing certificate.
    pub cert_fingerprint: [u8; 32],
    /// The delta, or the whole file, or empty (a head).
    pub payload: Vec<u8>,
    /// ECDSA P-256 signature (DER) over [`signing_bytes`].
    pub signature: Vec<u8>,
    /// The signing certificate (DER) and the certificates above it, which the sender presents so that a receiver needs no earlier fetch
    /// (Bruce 2026-12-09). Empty for a `hams.com` channel (the signer is a pinned key) and for a head. Not signed: the first certificate
    /// counts only when its SHA-256 is `cert_fingerprint` ([`signer_certificate`]), the rest only help build the chain.
    pub chain: Vec<Vec<u8>>,
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}

// [@ANCHOR: hams_net_bcast_signing_bytes]
/// The bytes the publisher signs: every field but the signature, with `SHA-256(payload)` in place of the payload.
pub fn signing_bytes(m: &Message) -> Vec<u8> {
    let mut b = b"hams-bcast-msg-v1\0".to_vec();
    b.extend_from_slice(&m.channel);
    b.extend_from_slice(&m.seq.to_be_bytes());
    b.extend_from_slice(&m.issued_at.to_be_bytes());
    put_str(&mut b, &m.pub_call);
    b.extend_from_slice(&m.file_sha256);
    b.push(m.delta_format);
    b.extend_from_slice(&m.cert_fingerprint);
    b.extend_from_slice(&sha256(&m.payload));
    b
}

// [@ANCHOR: hams_net_bcast_encode]
/// Wire form: the fields in order, strings and the signature with a 2-byte length, the payload with a 4-byte one, then, only when the message presents a
/// certificate chain, a count byte and each certificate with a 2-byte length (a message without a chain is byte for byte what it was before).
pub fn encode(m: &Message) -> Vec<u8> {
    let mut b = Vec::with_capacity(m.payload.len() + 256);
    b.extend_from_slice(&m.channel);
    put_str(&mut b, &m.namespace);
    put_str(&mut b, &m.name);
    b.extend_from_slice(&m.seq.to_be_bytes());
    b.extend_from_slice(&m.issued_at.to_be_bytes());
    put_str(&mut b, &m.pub_call);
    b.extend_from_slice(&m.file_sha256);
    b.push(m.delta_format);
    b.extend_from_slice(&m.cert_fingerprint);
    b.extend_from_slice(&(m.signature.len() as u16).to_be_bytes());
    b.extend_from_slice(&m.signature);
    b.extend_from_slice(&(m.payload.len() as u32).to_be_bytes());
    b.extend_from_slice(&m.payload);
    if !m.chain.is_empty() {
        b.push(m.chain.len() as u8);
        for c in &m.chain {
            b.extend_from_slice(&(c.len() as u16).to_be_bytes());
            b.extend_from_slice(c);
        }
    }
    b
}

// [@ANCHOR: hams_net_bcast_cursor]
struct Cur<'a>(&'a [u8]);

impl<'a> Cur<'a> {
    // [@ANCHOR: hams_net_bcast_cursor_take]
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    // [@ANCHOR: hams_net_bcast_cursor_arr]
    fn arr<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
    // [@ANCHOR: hams_net_bcast_cursor_u16]
    fn u16(&mut self) -> Option<usize> {
        Some(u16::from_be_bytes(self.arr()?) as usize)
    }
    // [@ANCHOR: hams_net_bcast_cursor_string]
    fn string(&mut self) -> Option<String> {
        let n = self.u16()?;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
}

// [@ANCHOR: hams_net_bcast_decode]
/// Parse the wire form; `None` for a short, over-long (payload above [`MAX_PAYLOAD`], or a chain above [`MAX_CHAIN`] certificates or [`MAX_CHAIN_BYTES`]) or trailing-garbage message.
pub fn decode(bytes: &[u8]) -> Option<Message> {
    let mut c = Cur(bytes);
    let channel = c.arr()?;
    let namespace = c.string()?;
    let name = c.string()?;
    let seq = u64::from_be_bytes(c.arr()?);
    let issued_at = u64::from_be_bytes(c.arr()?);
    let pub_call = c.string()?;
    let file_sha256 = c.arr()?;
    let delta_format = c.arr::<1>()?[0];
    let cert_fingerprint = c.arr()?;
    let n = c.u16()?;
    let signature = c.take(n)?.to_vec();
    let n = u32::from_be_bytes(c.arr()?) as usize;
    if n > MAX_PAYLOAD {
        return None;
    }
    let payload = c.take(n)?.to_vec();
    let mut chain = Vec::new();
    if !c.0.is_empty() {
        let count = c.arr::<1>()?[0] as usize;
        if count == 0 || count > MAX_CHAIN {
            return None;
        }
        let mut total = 0;
        for _ in 0..count {
            let n = c.u16()?;
            total += n;
            if n == 0 || total > MAX_CHAIN_BYTES {
                return None;
            }
            chain.push(c.take(n)?.to_vec());
        }
    }
    c.0.is_empty().then_some(Message {
        channel,
        namespace,
        name,
        seq,
        issued_at,
        pub_call,
        file_sha256,
        delta_format,
        cert_fingerprint,
        payload,
        signature,
        chain,
    })
}

// [@ANCHOR: hams_net_bcast_signer_certificate]
/// The DER of the signing certificate the message presents: the first of its chain when its SHA-256 is the message's `cert_fingerprint`.
/// `None` for a message with no chain or a chain that does not start with the signer. The receiver then checks that certificate to its pinned
/// roots and the CRLs it holds, as for a fetched one; nothing needs to have been fetched or published before.
pub fn signer_certificate(m: &Message) -> Option<&[u8]> {
    let first = m.chain.first()?;
    (sha256(first) == m.cert_fingerprint).then_some(first.as_slice())
}

// [@ANCHOR: hams_net_bcast_signer]
/// The signing certificate as the caller resolved it from `cert_fingerprint`: chain to the pinned root and the cached CRL
/// are the caller's checks (a certificate in the CRL is never turned into a `Signer`).
#[derive(Clone, Debug)]
pub struct Signer {
    /// Certificate serial.
    pub serial: Vec<u8>,
    /// Certificate `notBefore`, unix seconds.
    pub not_before: u64,
    /// Certificate `notAfter`, unix seconds.
    pub not_after: u64,
    /// SEC1 bytes of the P-256 public key.
    pub public_key: Vec<u8>,
    /// The callsign the certificate was issued to.
    pub callsign: String,
}

/// DER prefix of a P-256 SubjectPublicKeyInfo holding an uncompressed point.
const SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

// [@ANCHOR: hams_net_bcast_issuer_signer]
/// A pinned relay issuer key as a signer of `hams.com` channels: the fingerprint a message carries (the SHA-256 of the key's
/// SubjectPublicKeyInfo) and the [`Signer`], valid for all time (`hams.com` channels never change serial).
pub fn issuer_signer(key: &[u8; 65]) -> ([u8; 32], Signer) {
    let mut spki = SPKI_PREFIX.to_vec();
    spki.extend_from_slice(key);
    let signer = Signer {
        serial: vec![0],
        not_before: 0,
        not_after: u64::MAX,
        public_key: key.to_vec(),
        callsign: "HAMS.COM".to_string(),
    };
    (sha256(&spki), signer)
}

// [@ANCHOR: hams_net_bcast_reject]
/// Why a message was dropped.
#[derive(Debug, PartialEq, Eq)]
pub enum Reject {
    /// `channel` is not the hash of `namespace` and `name`.
    ChannelMismatch,
    /// The signature does not verify (or the key is unusable).
    BadSignature,
    /// The certificate was not valid at `issued_at`.
    CertNotValid,
    /// `issued_at` is more than 24 hours ahead of the receiver's clock.
    FromTheFuture,
    /// `seq` is not above the highest accepted for this certificate, or the certificate is older than the stored one's.
    Replay,
}

// [@ANCHOR: hams_net_bcast_verify_envelope]
/// Check the envelope. `now` is the receiver's unix time, or `None` for a CRL message, which is exempt from the clock check
/// (the CA's signature and the CRL number decide it). The signature is checked first, so a forged message costs nothing more.
pub fn verify_envelope(m: &Message, s: &Signer, now: Option<u64>) -> Result<(), Reject> {
    let key = VerifyingKey::from_sec1_bytes(&s.public_key).map_err(|_| Reject::BadSignature)?;
    let sig = Signature::from_der(&m.signature).map_err(|_| Reject::BadSignature)?;
    key.verify(&signing_bytes(m), &sig)
        .map_err(|_| Reject::BadSignature)?;
    if channel_id(&m.namespace, &m.name) != m.channel {
        return Err(Reject::ChannelMismatch);
    }
    if m.issued_at < s.not_before || m.issued_at > s.not_after {
        return Err(Reject::CertNotValid);
    }
    if now.is_some_and(|n| m.issued_at > n.saturating_add(MAX_AHEAD)) {
        return Err(Reject::FromTheFuture);
    }
    Ok(())
}

// [@ANCHOR: hams_net_bcast_seen]
struct Seen {
    serial: Vec<u8>,
    not_before: u64,
    seq: u64,
}

// [@ANCHOR: hams_net_bcast_seq_table]
/// The highest accepted `seq` per channel and signing-certificate serial (one record per channel).
#[derive(Default)]
pub struct SeqTable(HashMap<ChannelId, Seen>);

impl SeqTable {
    /// The highest `seq` accepted for a channel, if any.
    pub fn highest(&self, channel: &ChannelId) -> Option<u64> {
        self.0.get(channel).map(|s| s.seq)
    }

    /// Forget a channel's record, so a channel taken up again starts fresh (its file was dropped with it).
    pub fn forget(&mut self, channel: &ChannelId) {
        self.0.remove(channel);
    }

    // [@ANCHOR: hams_net_bcast_seq_retain]
    /// Forget the channels `keep` refuses: a channel no longer followed holds no file, so its old `seq` must not stop the same
    /// version being fetched when the channel is followed again.
    pub fn retain(&mut self, keep: impl Fn(&ChannelId) -> bool) {
        self.0.retain(|c, _| keep(c));
    }

    // [@ANCHOR: hams_net_bcast_seq_accept]
    /// The seq rule: the same certificate serial needs a `seq` above the stored one; a different serial is accepted when its
    /// `notBefore` is later than the stored certificate's (a rotated certificate restarts `seq`), and refused when older.
    /// On acceptance the table records the message.
    pub fn accept(&mut self, channel: ChannelId, s: &Signer, seq: u64) -> Result<(), Reject> {
        let ok = match self.0.get(&channel) {
            None => true,
            Some(o) if o.serial == s.serial => seq > o.seq,
            Some(o) => s.not_before > o.not_before,
        };
        if !ok {
            return Err(Reject::Replay);
        }
        self.0.insert(
            channel,
            Seen {
                serial: s.serial.clone(),
                not_before: s.not_before,
                seq,
            },
        );
        Ok(())
    }
}

// [@ANCHOR: hams_net_bcast_apply_delta]
/// Apply a zstd patch-from `patch` to `old`; `None` if it does not decode, needs a window above 8 MiB, or the result exceeds
/// [`MAX_FILE`]. The caller checks the SHA-256.
pub fn apply_delta(old: &[u8], patch: &[u8]) -> Option<Vec<u8>> {
    let mut d = zstd::stream::read::Decoder::with_dictionary(patch, old).ok()?;
    d.window_log_max(WINDOW_LOG_MAX).ok()?;
    let mut out = Vec::new();
    d.take(MAX_FILE as u64 + 1).read_to_end(&mut out).ok()?;
    (out.len() <= MAX_FILE).then_some(out)
}

// [@ANCHOR: hams_net_bcast_held]
/// The version a subscriber holds.
pub struct Held<'a> {
    /// Its seq (for the CRL, the CRL number).
    pub seq: u64,
    /// Its bytes.
    pub bytes: &'a [u8],
}

// [@ANCHOR: hams_net_bcast_action]
/// What the subscriber does with a message.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Dropped; nothing else is done.
    Drop(Reject),
    /// The new file, rebuilt or received whole, matches the announced hash: store it (after its own content check).
    Store(Vec<u8>),
    /// Fetch the whole file with `GET /bcast/<channel>/<seq>` and check it with [`file_matches`].
    Fetch,
}

// [@ANCHOR: hams_net_bcast_receive]
/// Section 1.2, subscriber steps 1 to 3: envelope first, then the seq rule, then the delta (only format 1 on exactly
/// `seq - 1`) or whole file, then the hash; a gap, an unknown format, a head or a hash mismatch is a `Fetch`.
pub fn receive(
    m: &Message,
    s: &Signer,
    now: Option<u64>,
    seqs: &mut SeqTable,
    held: Option<&Held>,
) -> Action {
    if let Err(r) = verify_envelope(m, s, now).and_then(|()| seqs.accept(m.channel, s, m.seq)) {
        return Action::Drop(r);
    }
    let file = match (m.delta_format, held) {
        (FORMAT_WHOLE, _) if !m.payload.is_empty() => Some(m.payload.clone()),
        (FORMAT_ZSTD, Some(h)) if h.seq.checked_add(1) == Some(m.seq) => {
            apply_delta(h.bytes, &m.payload)
        }
        _ => None,
    };
    match file {
        Some(f) if file_matches(&f, &m.file_sha256) => Action::Store(f),
        _ => Action::Fetch,
    }
}

// [@ANCHOR: hams_net_bcast_file_matches]
/// Whether `bytes` hash to the announced `sha256` (also for a fetched file).
pub fn file_matches(bytes: &[u8], sha256_: &[u8; 32]) -> bool {
    bytes.len() <= MAX_FILE && sha256(bytes) == *sha256_
}
