#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The callsign rule for peer certificates under hostile certificate fields: odd string types, control bytes, repeated or conflicting
//! callsigns, listener policies mixed with station ones, malformed policy extensions, and certificates whose DER was damaged in
//! transit. A certificate is admitted only when its callsign is capitals and digits in at most three `/` parts; everything else is a
//! clean error. (Lower case is admitted on purpose: the rule upper-cases first, and `callsign_cert.rs` holds the shared vectors.)

use ham_proxy::callsign_cert::{
    policies, require_callsign_cert, CALLSIGN_OID, LICENSED_POLICY, LISTENER_POLICY, STATION_POLICY,
};
use openssl::asn1::Asn1Type;
use openssl::ec::{EcGroup, EcKey};
use openssl::nid::Nid;
use openssl::pkey::{PKey, Private};
use openssl::x509::X509;
use std::sync::OnceLock;

fn key() -> &'static PKey<Private> {
    static K: OnceLock<PKey<Private>> = OnceLock::new();
    K.get_or_init(|| {
        let g = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
        PKey::from_ec_key(EcKey::generate(&g).unwrap()).unwrap()
    })
}

/// One DER element.
fn der(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    match body.len() {
        n if n < 0x80 => out.push(n as u8),
        n => out.extend_from_slice(&[0x82, (n >> 8) as u8, n as u8]),
    }
    out.extend_from_slice(body);
    out
}

/// The DER body of an object identifier given in dotted text.
fn oid_der(dotted: &str) -> Vec<u8> {
    let arcs: Vec<u64> = dotted.split('.').map(|a| a.parse().unwrap()).collect();
    let mut out = vec![(arcs[0] * 40 + arcs[1]) as u8];
    for &a in &arcs[2..] {
        let mut chunk = vec![(a & 0x7f) as u8];
        let mut v = a >> 7;
        while v > 0 {
            chunk.push((v & 0x7f) as u8 | 0x80);
            v >>= 7;
        }
        chunk.reverse();
        out.extend(chunk);
    }
    out
}

/// The DER of a certificate written by hand, so that every field can be hostile: the callsign subject entries (bytes, ASN.1 string
/// type) and the body of the certificatePolicies extension (`None`: no extension). From_der does not check the signature, which is
/// how a damaged or forged certificate looks to the reader; the handshake's chain check is not what is under test here.
fn try_raw_cert(
    calls: &[(&[u8], Asn1Type)],
    policies_ext: Option<Vec<u8>>,
) -> Result<X509, openssl::error::ErrorStack> {
    let attr = |oid: &[u8], tag: u8, v: &[u8]| {
        der(0x31, &der(0x30, &[der(0x06, oid), der(tag, v)].concat()))
    };
    let mut rdns: Vec<u8> = calls
        .iter()
        .flat_map(|(t, ty)| attr(&oid_der(CALLSIGN_OID), ty.as_raw() as u8, t))
        .collect();
    rdns.extend(attr(&oid_der("2.5.4.3"), 0x0c, b"localhost"));
    let name = der(0x30, &rdns);
    let alg = der(0x30, &der(0x06, &oid_der("1.2.840.10045.4.3.2")));
    let time = |t: &[u8]| der(0x17, t);
    let mut tbs = [
        der(0xA0, &der(0x02, &[2])),
        der(0x02, &[1]),
        alg.clone(),
        name.clone(),
        der(
            0x30,
            &[time(b"250101000000Z"), time(b"491231000000Z")].concat(),
        ),
        name,
        key().public_key_to_der().unwrap(),
    ]
    .concat();
    if let Some(value) = policies_ext {
        let ext = der(
            0x30,
            &[der(0x06, &oid_der("2.5.29.32")), der(0x04, &value)].concat(),
        );
        tbs.extend(der(0xA3, &der(0x30, &ext)));
    }
    let cert = der(
        0x30,
        &[der(0x30, &tbs), alg, der(0x03, &[0, 1, 2, 3])].concat(),
    );
    X509::from_der(&cert)
}

fn raw_cert(calls: &[(&[u8], Asn1Type)], policies_ext: Option<Vec<u8>>) -> X509 {
    try_raw_cert(calls, policies_ext).expect("the hand-written certificate parses")
}

/// A certificate with the given callsign subject entries and certificatePolicies OIDs (`None`: no extension).
fn cert(calls: &[(&str, Asn1Type)], policy_oids: Option<&[&str]>) -> X509 {
    let calls: Vec<(&[u8], Asn1Type)> = calls.iter().map(|(t, ty)| (t.as_bytes(), *ty)).collect();
    raw_cert(&calls, policy_oids.map(policies_value))
}

/// The value of a certificatePolicies extension naming `oids`.
fn policies_value(oids: &[&str]) -> Vec<u8> {
    let infos: Vec<u8> = oids
        .iter()
        .flat_map(|o| der(0x30, &der(0x06, &oid_der(o))))
        .collect();
    der(0x30, &infos)
}

/// The rule written out again, independently: capitals and digits, 1 to 8 per part, at most three parts, a digit and a capital.
fn shaped(c: &str) -> bool {
    let parts: Vec<&str> = c.split('/').collect();
    parts.len() <= 3
        && parts.iter().all(|p| {
            (1..=8).contains(&p.len())
                && p.chars()
                    .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit())
        })
        && c.chars().any(|ch| ch.is_ascii_digit())
        && c.chars().any(|ch| ch.is_ascii_uppercase())
}

const STATION: &[&str] = &[STATION_POLICY];

#[test]
fn only_a_well_formed_callsign_under_an_admitted_policy_is_a_party() {
    // Tests [@ANCHOR: ham_proxy_require_callsign_cert]
    // Tests [@ANCHOR: ham_proxy_cert_policies]
    let u = Asn1Type::UTF8STRING;
    for (call, ok) in [
        ("W1AW", true),
        ("VE3/W1AW/P", true),
        ("W1AW/P", true),
        ("K6BP", true),
        ("w1aw", true),
        ("", false),
        ("W1AW\n", false),
        ("W1AW\r\nX-Ham-Callsign: X", false),
        ("W1\0AW", false),
        ("W1AW\0", false),
        (" W1AW", false),
        ("W1 AW", false),
        ("W1AW ", false),
        ("W\u{e9}1AW", false),
        ("\u{ff37}1AW", false),
        ("W1AWABCDEFG", false),
        ("A/B1/C/D", false),
        ("/", false),
        ("//", false),
        ("W1AW/", false),
        ("/W1AW", false),
        ("W1AW//P", false),
        ("WWWW", false),
        ("12345", false),
        ("W1AW;", false),
        ("W1AW,K6BP", false),
        ("-", false),
        ("W1AW\u{202e}", false),
        (&"W1AW".repeat(1000), false),
    ] {
        for policy in [STATION_POLICY, LICENSED_POLICY] {
            let c = cert(&[(call, u)], Some(&[policy]));
            let got = require_callsign_cert(&c);
            assert_eq!(got.is_ok(), ok, "{call:?} under {policy}");
            if let Ok(got) = got {
                assert!(shaped(&got), "{got:?}");
            }
        }
    }
    // The same text in the other string types a CA might use.
    for ty in [
        Asn1Type::PRINTABLESTRING,
        Asn1Type::IA5STRING,
        Asn1Type::UTF8STRING,
    ] {
        let c = cert(&[("W1AW", ty)], Some(STATION));
        assert_eq!(require_callsign_cert(&c).unwrap(), "W1AW");
    }
}

#[test]
fn repeated_conflicting_or_missing_callsigns_and_mixed_policies_are_refused() {
    // Tests [@ANCHOR: ham_proxy_require_callsign_cert]
    let u = Asn1Type::UTF8STRING;
    assert!(require_callsign_cert(&cert(&[], Some(STATION))).is_err());
    assert!(require_callsign_cert(&cert(&[("W1AW", u), ("W1AW", u)], Some(STATION))).is_err());
    assert!(require_callsign_cert(&cert(&[("W1AW", u), ("K6BP", u)], Some(STATION))).is_err());
    assert!(
        require_callsign_cert(&cert(&[("W1AW", u), ("not a call", u)], Some(STATION))).is_err()
    );
    assert!(require_callsign_cert(&cert(&[("W1AW", u)], None)).is_err());
    assert!(require_callsign_cert(&cert(&[("W1AW", u)], Some(&["1.2.3.4"]))).is_err());
    for mixed in [
        vec![STATION_POLICY, LISTENER_POLICY],
        vec![LISTENER_POLICY, LICENSED_POLICY],
        vec!["1.2.3", LISTENER_POLICY, STATION_POLICY, "4.5.6"],
        vec![LISTENER_POLICY],
    ] {
        let c = cert(&[("W1AW", u)], Some(&mixed));
        assert!(
            require_callsign_cert(&c).is_err(),
            "a listener policy anywhere refuses: {mixed:?}"
        );
    }
    // Both an admitted and an unknown policy: admitted.
    let c = cert(&[("W1AW", u)], Some(&["1.2.3.4", LICENSED_POLICY]));
    assert!(require_callsign_cert(&c).is_ok());
    assert_eq!(
        policies(&c),
        ["1.2.3.4".to_string(), LICENSED_POLICY.to_string()]
    );
}

#[test]
fn a_policy_extension_with_a_hostile_body_is_read_as_no_policy() {
    // Tests [@ANCHOR: ham_proxy_cert_tlv]
    // Tests [@ANCHOR: ham_proxy_cert_oid_text]
    let mut hostile: Vec<Vec<u8>> = vec![
        vec![],
        vec![0x30],
        vec![0x30, 0x80],
        vec![0x30, 0x84, 0xff, 0xff, 0xff, 0xff],
        vec![0x30, 0x82, 0xff, 0xff, 0],
        vec![0x30, 0x03, 0x06, 0x05, 0x2b],
        vec![0x30, 0x06, 0x30, 0x04, 0x06, 0x02, 0xff, 0xff],
        vec![
            0x30, 0x0c, 0x30, 0x0a, 0x06, 0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f,
        ],
        vec![0x30, 0x02, 0x30, 0x00],
        vec![0x04, 0x00],
    ];
    // One deeply nested sequence: 3000 levels of 0x30 with a lying length each.
    let mut deep = vec![];
    for _ in 0..3000 {
        deep.extend_from_slice(&[0x30, 0x82, 0xff, 0xff]);
    }
    hostile.push(deep);
    for body in hostile {
        let c = raw_cert(&[(b"W1AW", Asn1Type::UTF8STRING)], Some(body.clone()));
        // Whatever it makes of the garbage, the certificate is not admitted as a station or member.
        assert!(
            require_callsign_cert(&c).is_err(),
            "{:x?}",
            &body[..body.len().min(16)]
        );
        let _ = policies(&c);
    }
}

#[test]
fn random_callsign_bytes_never_admit_anything_the_rule_does_not_describe() {
    // Tests [@ANCHOR: ham_proxy_require_callsign_cert]
    let alphabet: Vec<char> = "AWK6B1/9z -\0\r\n\t\u{e9};,.".chars().collect();
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        s ^= s >> 12;
        s ^= s << 25;
        s ^= s >> 27;
        s.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    for i in 0..3000 {
        let len = (next() % 14) as usize;
        let text: String = (0..len)
            .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
            .collect();
        let c = cert(&[(&text, Asn1Type::UTF8STRING)], Some(STATION));
        if let Ok(got) = require_callsign_cert(&c) {
            assert!(shaped(&got), "case {i}: {text:?} admitted as {got:?}");
            assert_eq!(got, text.to_ascii_uppercase());
        }
    }
}

#[test]
fn certificates_damaged_in_transit_never_panic_the_reader() {
    // Tests [@ANCHOR: ham_proxy_cert_policies]
    // Tests [@ANCHOR: ham_proxy_cert_tlv]
    let base = cert(
        &[("W1AW", Asn1Type::UTF8STRING)],
        Some(&[STATION_POLICY, LISTENER_POLICY]),
    )
    .to_der()
    .unwrap();
    let mut s = 0xD1CE_u64;
    let mut next = || {
        s ^= s >> 12;
        s ^= s << 25;
        s ^= s >> 27;
        s.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    let mut parsed = 0;
    for _ in 0..20_000 {
        let mut d = base.clone();
        for _ in 0..1 + next() % 4 {
            let i = (next() % d.len() as u64) as usize;
            match next() % 3 {
                0 => d[i] ^= 1 << (next() % 8),
                1 => d[i] = (next() % 256) as u8,
                _ => d.truncate(i.max(1)),
            }
        }
        if let Ok(c) = X509::from_der(&d) {
            parsed += 1;
            let _ = policies(&c);
            if let Ok(got) = require_callsign_cert(&c) {
                assert!(shaped(&got), "{got:?}");
            }
        }
    }
    assert!(
        parsed > 100,
        "the corpus should keep some parseable certificates"
    );
}

#[test]
fn callsign_bytes_that_are_not_text_are_refused() {
    // Tests [@ANCHOR: ham_proxy_require_callsign_cert]
    for (bytes, ty) in [
        (&b"W1\xffW"[..], Asn1Type::UTF8STRING),
        (b"\xc3\x28W1AW", Asn1Type::UTF8STRING),
        (b"W1AW\xed\xa0\x80", Asn1Type::UTF8STRING),
        (b"\xff\xfe\xfd", Asn1Type::UTF8STRING),
        (b"\0W\x001\0A\0W", Asn1Type::BMPSTRING),
        (b"W1AW\xe9", Asn1Type::T61STRING),
        (b"\xe9W1AW", Asn1Type::T61STRING),
    ] {
        // OpenSSL itself refuses invalid UTF-8 when it parses the name; if it does not, the rule must.
        if let Ok(c) = try_raw_cert(&[(bytes, ty)], Some(policies_value(STATION))) {
            assert!(require_callsign_cert(&c).is_err(), "{bytes:x?}");
        }
    }
}
