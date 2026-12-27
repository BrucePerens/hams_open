//! The callsign rule for the RF leg (HAM-0008 section 9, HAM-0005): both peers of an integrity-only TLS link on the ham-only network
//! present a certificate that carries a callsign, and a listener (SWL) certificate or a certificate with no callsign is refused
//! inside the handshake, before any request byte is read or written.

use crate::{null_only, ProxyError};
use openssl::pkey::{PKey, Private};
use openssl::ssl::{
    SslAcceptor, SslConnector, SslContextBuilder, SslFiletype, SslMethod, SslVerifyMode,
};
use openssl::x509::{X509PurposeId, X509Ref, X509};
use std::path::Path;

/// Subject attribute holding the callsign (HAM-0008 section 1).
pub const CALLSIGN_OID: &str = "1.3.6.1.4.1.66926.1.1";
/// Certificate policy of a relay, node or gateway station certificate.
pub const STATION_POLICY: &str = "1.3.6.1.4.1.66926.2.1";
/// Certificate policy of a licensed member identity certificate.
pub const LICENSED_POLICY: &str = "1.3.6.1.4.1.66926.2.2";
/// Certificate policy of a listener (SWL) certificate: never admitted to the ham-only network.
pub const LISTENER_POLICY: &str = "1.3.6.1.4.1.66926.2.3";

// [@ANCHOR: ham_proxy_cert_tlv]
/// One DER element: (tag, content, rest).
fn tlv(d: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, d) = d.split_first()?;
    let (&l, d) = d.split_first()?;
    let (len, d) = if l < 0x80 {
        (usize::from(l), d)
    } else {
        let n = usize::from(l & 0x7f);
        if n == 0 || n > 3 || d.len() < n {
            return None;
        }
        (
            d[..n]
                .iter()
                .fold(0usize, |a, b| (a << 8) | usize::from(*b)),
            &d[n..],
        )
    };
    (d.len() >= len).then(|| (tag, &d[..len], &d[len..]))
}

// [@ANCHOR: ham_proxy_cert_oid_text]
/// Dotted text of a DER OBJECT IDENTIFIER body.
fn oid_text(b: &[u8]) -> String {
    let mut arcs: Vec<u64> = Vec::new();
    let mut v: u64 = 0;
    for &x in b {
        v = (v << 7) | u64::from(x & 0x7f);
        if x & 0x80 == 0 {
            if arcs.is_empty() {
                let first = (v / 40).min(2);
                arcs.extend([first, v - first * 40]);
            } else {
                arcs.push(v);
            }
            v = 0;
        }
    }
    arcs.iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

// [@ANCHOR: ham_proxy_cert_extension_value]
/// The content of the extension `want` (dotted OID) of a certificate: the bytes inside its OCTET STRING.
fn extension_value(cert: &X509Ref, want: &str) -> Option<Vec<u8>> {
    let der = cert.to_der().ok()?;
    // Certificate ::= SEQ { tbs SEQ { [0] version, serial, sigalg, issuer, validity, subject, spki, ... [3] extensions }, ... }
    let (_, cert_body, _) = tlv(&der)?;
    let (_, mut tbs, _) = tlv(cert_body)?;
    while let Some((tag, body, rest)) = tlv(tbs) {
        tbs = rest;
        if tag != 0xA3 {
            continue;
        }
        let (_, mut exts, _) = tlv(body)?;
        while let Some((_, ext, more)) = tlv(exts) {
            exts = more;
            let Some((6, id, after)) = tlv(ext) else {
                continue;
            };
            if oid_text(id) != want {
                continue;
            }
            // [critical BOOLEAN] OCTET STRING
            let value = match tlv(after) {
                Some((1, _, r)) => tlv(r),
                other => other,
            };
            if let Some((4, octets, _)) = value {
                return Some(octets.to_vec());
            }
        }
    }
    None
}

// [@ANCHOR: ham_proxy_cert_policies]
/// The certificate policy OIDs (dotted) of a certificate, read from its certificatePolicies extension; empty when it has none.
pub fn policies(cert: &X509Ref) -> Vec<String> {
    let mut out = Vec::new();
    // SEQ OF PolicyInformation { OID, ... }
    let Some(octets) = extension_value(cert, "2.5.29.32") else {
        return out;
    };
    let Some((_, mut infos, _)) = tlv(&octets) else {
        return out;
    };
    while let Some((_, info, next)) = tlv(infos) {
        infos = next;
        if let Some((6, p, _)) = tlv(info) {
            out.push(oid_text(p));
        }
    }
    out
}

// [@ANCHOR: ham_proxy_cert_client_usage]
/// Whether the extended key usage of a peer's own certificate fits the client leg: none at all, or serverAuth (a station certificate,
/// which the serverAuth-only relay issuing CA signs) or clientAuth (a member identity certificate). Any other usage (codeSigning, ...) fails.
fn client_leg_usage_ok(cert: &X509Ref) -> bool {
    let Some(octets) = extension_value(cert, "2.5.29.37") else {
        return true;
    };
    let Some((_, mut usages, _)) = tlv(&octets) else {
        return false;
    };
    while let Some((tag, oid, rest)) = tlv(usages) {
        usages = rest;
        if tag == 6
            && matches!(
                oid_text(oid).as_str(),
                "1.3.6.1.5.5.7.3.1" | "1.3.6.1.5.5.7.3.2"
            )
        {
            return true;
        }
    }
    false
}

/// Capital letters and digits, at least one of each, up to three parts joined by `/`, each 1 to 8 characters.
fn callsign_shaped(c: &str) -> bool {
    let parts: Vec<&str> = c.split('/').collect();
    parts.len() <= 3
        && parts.iter().all(|p| {
            (1..=8).contains(&p.len())
                && p.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        })
        && c.bytes().any(|b| b.is_ascii_digit())
        && c.bytes().any(|b| b.is_ascii_uppercase())
}

// [@ANCHOR: ham_proxy_require_callsign_cert]
/// The callsign of `cert` if it may be a party on the ham-only network: policy station (.2.1) or licensed member (.2.2), never the listener
/// policy (.2.3), and a well-formed callsign in the Subject under [`CALLSIGN_OID`]. Anything else is refused.
pub fn require_callsign_cert(cert: &X509Ref) -> Result<String, ProxyError> {
    let refuse = |why: &str| {
        Err(ProxyError::Tls(format!(
            "certificate refused on the ham-only network: {why}"
        )))
    };
    let pols = policies(cert);
    if pols.iter().any(|p| p == LISTENER_POLICY) {
        return refuse("listener certificate");
    }
    if !pols
        .iter()
        .any(|p| p == STATION_POLICY || p == LICENSED_POLICY)
    {
        return refuse("no station or licensed-member policy");
    }
    let mut found: Vec<String> = Vec::new();
    for e in cert.subject_name().entries() {
        if e.object().to_string() == CALLSIGN_OID {
            let text = String::from_utf8_lossy(e.data().as_slice()).to_ascii_uppercase();
            found.push(text);
        }
    }
    match found.as_slice() {
        [c] if callsign_shaped(c) => Ok(c.clone()),
        [] => refuse("no callsign"),
        _ => refuse("malformed or conflicting callsign"),
    }
}

// [@ANCHOR: ham_proxy_cert_enforce]
/// Make the handshake itself fail on the peer's certificate: at depth 0 the callsign rule above decides; with `chain` the usual chain
/// result must also be good, without it (DANE-EE, where a TLSA record pins the certificate) the chain result is ignored.
/// The server leg (the connector checking a gateway or `.ham` server) keeps OpenSSL's default server purpose: serverAuth in the leaf and
/// every CA. The client leg (`client_leg`, the acceptor checking a node or member) cannot use the client purpose, because station
/// certificates come from the serverAuth-only relay issuing CA; its chain is checked with purpose any and the leaf must carry serverAuth
/// (station) or clientAuth (member identity) under [`client_leg_usage_ok`].
fn enforce(b: &mut SslContextBuilder, mode: SslVerifyMode, chain: bool, client_leg: bool) {
    if client_leg {
        b.verify_param_mut().set_purpose(X509PurposeId::ANY).ok();
    }
    b.set_verify_callback(mode, move |pre, ctx| {
        if ctx.error_depth() == 0
            && ctx.current_cert().is_none_or(|c| {
                require_callsign_cert(c).is_err() || (client_leg && !client_leg_usage_ok(c))
            })
        {
            return false;
        }
        pre || !chain
    });
}

// [@ANCHOR: ham_proxy_station]
/// This station's own certificate and key, presented to the peer on the RF leg.
pub struct Station {
    cert: X509,
    /// The certificates after the first in the file (the issuing CAs), sent with it so a peer that trusts only the root can build the path.
    chain: Vec<X509>,
    key: PKey<Private>,
}

impl Station {
    // [@ANCHOR: ham_proxy_station_load]
    /// Load a PEM certificate (chain) and key; the certificate must itself pass [`require_callsign_cert`].
    pub fn load(cert: &Path, key: &Path) -> Result<Self, ProxyError> {
        let mut all = X509::stack_from_pem(&std::fs::read(cert)?)?.into_iter();
        let cert = all
            .next()
            .ok_or_else(|| ProxyError::Tls("no certificate in the station file".into()))?;
        require_callsign_cert(&cert)?;
        Ok(Station {
            cert,
            chain: all.collect(),
            key: PKey::private_key_from_pem(&std::fs::read(key)?)?,
        })
    }

    // [@ANCHOR: ham_proxy_station_present]
    /// Present this certificate as the client certificate.
    pub(crate) fn present(&self, b: &mut SslContextBuilder) -> Result<(), ProxyError> {
        b.set_certificate(&self.cert)?;
        for c in &self.chain {
            b.add_extra_chain_cert(c.clone())?;
        }
        b.set_private_key(&self.key)?;
        b.check_private_key()?;
        Ok(())
    }
}

// [@ANCHOR: ham_proxy_ham_acceptor_mutual]
/// The ham-side acceptor of the binary: integrity-only suites, and a client certificate is required whose chain ends at `client_ca` and
/// which carries a callsign. A listener certificate, a callsign-less one or none at all fails the handshake.
pub fn ham_acceptor_mutual(
    cert: &Path,
    key: &Path,
    client_ca: &Path,
) -> Result<SslAcceptor, ProxyError> {
    let mut b = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls_server())?;
    null_only(&mut b)?;
    b.set_certificate_chain_file(cert)?;
    b.set_private_key_file(key, SslFiletype::PEM)?;
    b.check_private_key()?;
    b.set_ca_file(client_ca)?;
    enforce(
        &mut b,
        SslVerifyMode::PEER | SslVerifyMode::FAIL_IF_NO_PEER_CERT,
        true,
        true,
    );
    Ok(b.build())
}

// [@ANCHOR: ham_proxy_station_connector]
/// The connector toward a gateway: integrity-only suites, the gateway's certificate must chain to `ca` and carry a callsign, and `station`
/// is presented as the client certificate.
pub fn station_connector(ca: &Path, station: &Station) -> Result<SslConnector, ProxyError> {
    let mut b = crate::ham_client_builder()?;
    b.set_ca_file(ca)?;
    station.present(&mut b)?;
    enforce(&mut b, SslVerifyMode::PEER, true, false);
    Ok(b.build())
}

// [@ANCHOR: ham_proxy_dane_builder]
/// A client builder for a `.ham` server pinned by DANE: the chain is not checked, the callsign rule is, and `station` is presented.
pub(crate) fn dane_builder(
    station: &Station,
) -> Result<openssl::ssl::SslConnectorBuilder, ProxyError> {
    let mut b = crate::ham_client_builder()?;
    station.present(&mut b)?;
    enforce(&mut b, SslVerifyMode::PEER, false, false);
    Ok(b)
}
