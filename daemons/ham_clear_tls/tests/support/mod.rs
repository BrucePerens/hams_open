// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Bruce Perens K6BP

//! A throw-away certificate hierarchy shaped like HAM-0008: a root, an identity CA (clientAuth) and a relay CA (serverAuth).
#![allow(dead_code)]

use rcgen::{
    BasicConstraints, CertificateParams, CertificateRevocationListParams, CustomExtension, DnType,
    ExtendedKeyUsagePurpose, IsCa, Issuer, KeyIdMethod, KeyPair, KeyUsagePurpose,
    RevokedCertParams, SerialNumber,
};

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

pub const STATION: u8 = 1;
pub const MEMBER: u8 = 2;
pub const LISTENER: u8 = 3;

pub struct Sub {
    params: CertificateParams,
    key: KeyPair,
    pem: String,
}

pub struct Ca {
    root: Sub,
    identity: Sub,
    relay: Sub,
}

pub struct Leaf {
    /// Chain then key, as hams.com downloads it.
    pub pem: String,
    pub serial: u64,
}

fn ca_params(name: &str, usage: Option<ExtendedKeyUsagePurpose>) -> CertificateParams {
    let mut p = CertificateParams::default();
    p.distinguished_name.push(DnType::CommonName, name);
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    p.extended_key_usages = usage.into_iter().collect();
    p
}

impl Ca {
    pub fn new() -> Res<Ca> {
        let key = KeyPair::generate()?;
        let params = ca_params("TEST root", None);
        let pem = params.self_signed(&key)?.pem();
        let root = Sub { params, key, pem };
        let sub = |name: &str, usage| -> Res<Sub> {
            let key = KeyPair::generate()?;
            let params = ca_params(name, Some(usage));
            let pem = params
                .signed_by(&key, &Issuer::from_params(&root.params, &root.key))?
                .pem();
            Ok(Sub { params, key, pem })
        };
        let identity = sub("TEST identity CA", ExtendedKeyUsagePurpose::ClientAuth)?;
        let relay = sub("TEST relay CA", ExtendedKeyUsagePurpose::ServerAuth)?;
        Ok(Ca {
            root,
            identity,
            relay,
        })
    }

    pub fn root_pem(&self) -> &str {
        &self.root.pem
    }

    /// Any leaf: `policy` is the last arc of 1.3.6.1.4.1.66926.2.
    pub fn leaf(&self, callsign: Option<&str>, policy: u8, relay: bool, serial: u64) -> Res<Leaf> {
        let issuer = if relay { &self.relay } else { &self.identity };
        let mut p = CertificateParams::default();
        p.distinguished_name.push(DnType::CommonName, "TEST leaf");
        if let Some(c) = callsign {
            p.distinguished_name
                .push(DnType::CustomDnType(vec![1, 3, 6, 1, 4, 1, 66926, 1, 1]), c);
        }
        p.serial_number = Some(SerialNumber::from(serial));
        p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        p.extended_key_usages = vec![if relay {
            ExtendedKeyUsagePurpose::ServerAuth
        } else {
            ExtendedKeyUsagePurpose::ClientAuth
        }];
        // certificatePolicies: SEQUENCE { SEQUENCE { OID 1.3.6.1.4.1.66926.2.<policy> } }
        let oid = [0x2b, 0x06, 0x01, 0x04, 0x01, 0x84, 0x8a, 0x6e, 0x02, policy];
        let mut der = vec![0x30, 14, 0x30, 12, 0x06, 10];
        der.extend_from_slice(&oid);
        p.custom_extensions = vec![CustomExtension::from_oid_content(&[2, 5, 29, 32], der)];
        let key = KeyPair::generate()?;
        let cert = p.signed_by(&key, &Issuer::from_params(&issuer.params, &issuer.key))?;
        Ok(Leaf {
            pem: format!("{}{}{}", cert.pem(), issuer.pem, key.serialize_pem()),
            serial,
        })
    }

    pub fn member(&self, callsign: &str) -> Res<Leaf> {
        self.leaf(Some(callsign), MEMBER, false, 100)
    }

    pub fn station(&self, callsign: &str) -> Res<Leaf> {
        self.leaf(Some(callsign), STATION, true, 200)
    }

    /// The identity CA's revocation list, PEM, long out of date on purpose.
    pub fn identity_crl(&self, revoked: u64) -> Res<String> {
        let params = CertificateRevocationListParams {
            this_update: rcgen::date_time_ymd(2020, 1, 1),
            next_update: rcgen::date_time_ymd(2020, 2, 1),
            crl_number: SerialNumber::from(1u64),
            issuing_distribution_point: None,
            revoked_certs: vec![RevokedCertParams {
                serial_number: SerialNumber::from(revoked),
                revocation_time: rcgen::date_time_ymd(2020, 1, 1),
                reason_code: None,
                invalidity_date: None,
            }],
            key_identifier_method: KeyIdMethod::Sha256,
        };
        Ok(params
            .signed_by(&Issuer::from_params(
                &self.identity.params,
                &self.identity.key,
            ))?
            .pem()?)
    }
}
