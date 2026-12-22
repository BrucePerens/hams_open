//! Certificates for tests and the simulated band: a throwaway authority, member certificates with a callsign in the Subject, and
//! revocation lists. Not for production use: the authority key never leaves the process.

#![allow(clippy::expect_used)]

use crate::peer::Identity;
use crate::trust::{Trust, CALLSIGN_OID};
use openssl::asn1::{Asn1Integer, Asn1Time};
use openssl::bn::BigNum;
use openssl::ec::{EcGroup, EcKey};
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkey::{PKey, Private};
use openssl::sign::Signer;
use openssl::x509::extension::BasicConstraints;
use openssl::x509::{X509Builder, X509NameBuilder, X509};
use p256::ecdsa::SigningKey;
use std::sync::Once;

fn callsign_nid() -> Nid {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = Nid::create(CALLSIGN_OID, "hamCallsign", "hamCallsign");
    });
    openssl::asn1::Asn1Object::from_str(CALLSIGN_OID).map_or(Nid::UNDEF, |o| o.nid())
}

/// A throwaway authority that signs member certificates.
pub struct Pki {
    key: PKey<Private>,
    /// The authority's certificate.
    pub root: X509,
}

fn ec_key() -> EcKey<Private> {
    let g = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).expect("P-256");
    EcKey::generate(&g).expect("key")
}

fn der(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut o = vec![tag];
    if body.len() < 128 {
        o.push(body.len() as u8);
    } else {
        o.extend_from_slice(&[0x82, (body.len() >> 8) as u8, body.len() as u8]);
    }
    o.extend_from_slice(body);
    o
}

impl Pki {
    /// A new authority, valid from 2020 to 2040.
    pub fn new() -> Pki {
        let key = PKey::from_ec_key(ec_key()).expect("pkey");
        let mut n = X509NameBuilder::new().expect("name");
        n.append_entry_by_nid(Nid::COMMONNAME, "Test Authority")
            .expect("cn");
        let n = n.build();
        let mut b = X509Builder::new().expect("x509");
        b.set_version(2).expect("v");
        b.set_serial_number(&Asn1Integer::from_bn(&BigNum::from_u32(1).expect("bn")).expect("int"))
            .expect("serial");
        b.set_subject_name(&n).expect("s");
        b.set_issuer_name(&n).expect("i");
        b.set_pubkey(&key).expect("pk");
        b.set_not_before(&Asn1Time::from_unix(1_577_836_800).expect("t"))
            .expect("nb");
        b.set_not_after(&Asn1Time::from_unix(2_208_988_800).expect("t"))
            .expect("na");
        b.append_extension(BasicConstraints::new().critical().ca().build().expect("bc"))
            .expect("ext");
        b.sign(&key, MessageDigest::sha256()).expect("sign");
        Pki {
            key,
            root: b.build(),
        }
    }

    /// The trust store that holds only this authority.
    pub fn trust(&self) -> Trust {
        Trust::new(&self.root.to_pem().expect("pem"), b"").expect("trust")
    }

    fn cert(
        &self,
        call: &str,
        serial: u32,
        from: u64,
        to: u64,
        pad: usize,
        key: &PKey<Private>,
    ) -> X509 {
        let mut n = X509NameBuilder::new().expect("name");
        n.append_entry_by_nid(callsign_nid(), call)
            .expect("callsign");
        let n = n.build();
        let mut b = X509Builder::new().expect("x509");
        b.set_version(2).expect("v");
        b.set_serial_number(
            &Asn1Integer::from_bn(&BigNum::from_u32(serial).expect("bn")).expect("int"),
        )
        .expect("serial");
        b.set_subject_name(&n).expect("s");
        b.set_issuer_name(self.root.subject_name()).expect("i");
        b.set_pubkey(key).expect("pk");
        b.set_not_before(&Asn1Time::from_unix(from as i64).expect("t"))
            .expect("nb");
        b.set_not_after(&Asn1Time::from_unix(to as i64).expect("t"))
            .expect("na");
        if pad > 0 {
            // a private extension of `pad` bytes, only to bring the certificate to a given size
            let oid = openssl::asn1::Asn1Object::from_str("1.3.6.1.4.1.66926.9.9").expect("oid");
            let body =
                openssl::asn1::Asn1OctetString::new_from_bytes(&vec![0x78; pad]).expect("octets");
            let ext = openssl::x509::X509Extension::new_from_der(&oid, false, &body)
                .expect("pad extension");
            b.append_extension(ext).expect("pad");
        }
        b.sign(&self.key, MessageDigest::sha256()).expect("sign");
        b.build()
    }

    /// A station's identity: a certificate for `call` valid from `from` to `to` (Unix seconds). With `len`, the certificate is padded to
    /// exactly that many DER bytes, like the 620-byte member certificate of HAM-0029 section 4.1.
    pub fn issue(
        &self,
        call: &str,
        serial: u32,
        from: u64,
        to: u64,
        len: Option<usize>,
    ) -> Identity {
        let ec = ec_key();
        let key = PKey::from_ec_key(ec.clone()).expect("pkey");
        let sk = SigningKey::from_slice(&ec.private_key().to_vec_padded(32).expect("scalar"))
            .expect("signing key");
        let mut pad = 0usize;
        let mut cert = self.cert(call, serial, from, to, pad, &key);
        if let Some(want) = len {
            for _ in 0..400 {
                let have = cert.to_der().expect("der").len();
                if have == want {
                    break;
                }
                pad = (pad + want).saturating_sub(have);
                cert = self.cert(call, serial, from, to, pad, &key);
            }
            assert_eq!(
                cert.to_der().expect("der").len(),
                want,
                "could not size the certificate"
            );
        }
        Identity {
            callsign: call.to_ascii_uppercase(),
            chain: vec![cert.to_der().expect("der")],
            key: sk,
        }
    }

    /// A revocation list (PEM) signed by this authority that names `serials`.
    pub fn crl(&self, serials: &[u32]) -> Vec<u8> {
        let alg = der(
            0x30,
            &[0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02],
        );
        let utc = |s: &str| der(0x17, s.as_bytes());
        let mut revoked = Vec::new();
        for s in serials {
            let mut int = s.to_be_bytes().to_vec();
            while int.len() > 1 && int[0] == 0 {
                int.remove(0);
            }
            if int[0] & 0x80 != 0 {
                int.insert(0, 0);
            }
            let mut e = der(0x02, &int);
            e.extend(utc("261201000000Z"));
            revoked.extend(der(0x30, &e));
        }
        let mut tbs = alg.clone();
        tbs.extend(self.root.subject_name().to_der().expect("issuer"));
        tbs.extend(utc("261201000000Z"));
        if !serials.is_empty() {
            tbs.extend(der(0x30, &revoked));
        }
        let tbs = der(0x30, &tbs);
        let mut sg = Signer::new(MessageDigest::sha256(), &self.key).expect("signer");
        let sig = sg.sign_oneshot_to_vec(&tbs).expect("sig");
        let mut bits = vec![0];
        bits.extend(sig);
        let mut list = tbs;
        list.extend(alg);
        list.extend(der(0x03, &bits));
        let list = der(0x30, &list);
        let b64 = openssl::base64::encode_block(&list);
        let mut pem = String::from("-----BEGIN X509 CRL-----\n");
        for c in b64.as_bytes().chunks(64) {
            pem.push_str(std::str::from_utf8(c).expect("ascii"));
            pem.push('\n');
        }
        pem.push_str("-----END X509 CRL-----\n");
        pem.into_bytes()
    }
}

impl Default for Pki {
    fn default() -> Self {
        Self::new()
    }
}
