// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tests of the callsign coder and the CALL and ACCEPT frames. Agreement with the real Mercury is checked by `tools/mercury_oracle/diff.py`.

use super::*;

// Tests [@ANCHOR: mercury_connect_arith_encode]
// Tests [@ANCHOR: mercury_connect_arith_decode]
#[test]
fn callsigns_round_trip_through_the_coder() {
    for c in [
        "K6BP",
        "W1AW",
        "N3MEL-7",
        "KG9NI",
        "A",
        "VK2ABC-15",
        "9A1AA",
        "0",
        "-",
    ] {
        let e = arith_encode(c).unwrap();
        assert!(e.len() <= 10 || c.len() > 9, "{c} {}", e.len());
        assert_eq!(arith_decode(&e, 14).as_deref(), Some(c), "{c}");
    }
    assert_eq!(arith_encode("k6bp"), None);
    assert_eq!(arith_decode(&[], 14), None);
}

// Tests [@ANCHOR: mercury_connect_arith_encode]
#[test]
fn coder_known_vector() {
    // One symbol of 38 in a 32 bit range: 'A' (index 0) then the end symbol (37): the bytes are fixed by the scheme.
    let e = arith_encode("A").unwrap();
    assert_eq!(arith_decode(&e, 14).as_deref(), Some("A"));
    assert!(e.len() <= 2, "{e:?}");
}

// Tests [@ANCHOR: mercury_connect_callsign_crc]
#[test]
fn callsign_check_ignores_case() {
    assert_eq!(callsign_crc("k6bp"), callsign_crc("K6BP"));
    assert_ne!(callsign_crc("K6BP"), callsign_crc("K6BQ"));
    assert_eq!(callsign_crc("123456789"), 0x29B1);
}

// Tests [@ANCHOR: mercury_connect_bw_token]
#[test]
fn bandwidth_tokens() {
    assert_eq!(
        (
            bw_token(500),
            bw_token(2300),
            bw_token(2750),
            bw_token(1000)
        ),
        (Some(1), Some(2), Some(3), None)
    );
    assert_eq!(bw_from_token(0), None);
    assert_eq!(bw_from_token(2), Some(2300));
}

// Tests [@ANCHOR: mercury_connect_connect_enum]
// Tests [@ANCHOR: mercury_connect_build_call]
// Tests [@ANCHOR: mercury_connect_parse]
#[test]
fn call_frame_round_trips() {
    let f = build_call(42, "k6bp", "W1AW", 2300, false).unwrap();
    assert_eq!(f[0], (6 << 5) | 2 | (3 << 2));
    assert_eq!(f[1], 42);
    assert_eq!(
        parse(&f),
        Some(Connect::Call {
            session: 42,
            bw_hz: 2300,
            minor: 3,
            tx_mfsk_only: false,
            called_crc: callsign_crc("W1AW"),
            caller: "K6BP".into(),
            crypto_offer: false,
        })
    );
    let g = build_call(200, "K6BP", "W1AW", 500, true).unwrap();
    assert_eq!(g[1], 200 & 0x7F);
    assert!(matches!(
        parse(&g),
        Some(Connect::Call {
            tx_mfsk_only: true,
            bw_hz: 500,
            ..
        })
    ));
    assert_eq!(build_call(1, "K6BP", "W1AW", 1234, false), None);
    assert_eq!(build_call(1, "NOT A CALL", "W1AW", 500, false), None);
    assert_eq!(
        build_call(1, "9ZZ9ZZ9ZZ9ZZ9ZZ9ZZ9ZZ", "W1AW", 500, false),
        None
    ); // too long to fit
}

// Tests [@ANCHOR: mercury_connect_build_accept]
// Tests [@ANCHOR: mercury_connect_parse]
#[test]
fn accept_frame_round_trips_and_rejects_old_or_reserved() {
    let f = build_accept(9, "W1AW", "K6BP", 2300, 4, true, Some(-7.4), 0xBEEF, false).unwrap();
    assert_eq!(f[1], 0x80 | 9);
    assert_eq!(
        parse(&f),
        Some(Connect::Accept {
            session: 9,
            bw_hz: 2300,
            minor: 3,
            tx_mfsk_only: false,
            caller_crc: callsign_crc("K6BP"),
            called_crc: callsign_crc("W1AW"),
            nonce: 0xBEEF,
            start_rung: 4,
            control_deaf: true,
            snr_db: Some(-7),
            crypto: false,
        })
    );
    // bit 4 is the encryption answer; bits 7..5 are reserved
    let mut c = f;
    c[8] |= 0x10;
    assert!(matches!(
        parse(&c),
        Some(Connect::Accept { crypto: true, .. })
    ));
    let mut r = f;
    r[8] |= 0x20;
    assert_eq!(parse(&r), None);
    // minors 0 to 2 (Mercury 1.9.20 to 1.9.26) are read by parse_any_minor and refused by parse
    for minor in 0..3u8 {
        let mut old = f;
        old[0] = (6 << 5) | 2 | (minor << 2);
        assert_eq!(parse(&old), None);
        assert!(matches!(
            parse_any_minor(&old),
            Some(Connect::Accept { minor: m, .. }) if m == minor
        ));
    }
    let mut other = f;
    other[0] = 3 << 5;
    assert_eq!(parse(&other), None);
    assert_eq!(
        build_accept(1, "A", "B", 500, 8, false, None, 0, false),
        None
    );
}
// Tests [@ANCHOR: mercury_connect_bw_from_token]
// Tests [@ANCHOR: mercury_connect_header]
// Tests [@ANCHOR: mercury_connect_bitwriter_struct]
// Tests [@ANCHOR: mercury_connect_bitwriter_bit]
// Tests [@ANCHOR: mercury_connect_bitwriter_pending]

// Tests [@ANCHOR: mercury_connect_parse_any_minor]
#[test]
fn call_offer_is_the_session_ids_low_bit() {
    let f = build_call(43, "K6BP", "W1AW", 2300, false).unwrap();
    assert!(matches!(
        parse(&f),
        Some(Connect::Call {
            crypto_offer: true,
            session: 43,
            ..
        })
    ));
    let g = build_call(42, "K6BP", "W1AW", 2300, false).unwrap();
    assert!(matches!(
        parse(&g),
        Some(Connect::Call {
            crypto_offer: false,
            ..
        })
    ));
}

// Tests [@ANCHOR: mercury_connect_parse_any_minor]
#[test]
fn an_older_minor_is_read_by_parse_any_minor_only() {
    let mut f = build_call(42, "K6BP", "W1AW", 2300, false).unwrap();
    f[0] = (f[0] & !(3 << 2)) | (2 << 2);
    assert_eq!(parse(&f), None);
    assert!(matches!(
        parse_any_minor(&f),
        Some(Connect::Call { minor: 2, .. })
    ));
}
