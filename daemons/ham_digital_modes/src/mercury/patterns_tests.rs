// SPDX-License-Identifier: LGPL-3.0-or-later

//! Tests of the tone patterns. Agreement with Mercury is checked by `tools/mercury_oracle/diff.py` (tone lists, session lists, seeds).

use super::*;

// Tests [@ANCHOR: mercury_patterns_nav_tones]
// Tests [@ANCHOR: mercury_patterns_nav_class_ms]
// Tests [@ANCHOR: mercury_patterns_nav_class_for_ms]
#[test]
fn nav_classes() {
    let n = nav_tones();
    assert_eq!(n.len(), NAV_CLASSES);
    assert_eq!(n[0], [1, 0, 24, 8, 17, 11, 30, 28]);
    assert!(n.iter().all(|l| l.iter().all(|&t| t < 32)));
    assert_eq!(
        (nav_class_ms(0), nav_class_ms(11), nav_class_ms(99)),
        (2000, 32094, 32094)
    );
    assert_eq!(
        (
            nav_class_for_ms(1),
            nav_class_for_ms(2000),
            nav_class_for_ms(2001),
            nav_class_for_ms(99_999)
        ),
        (0, 0, 1, 11)
    );
}

// Tests [@ANCHOR: mercury_patterns_hail_directed]
// Tests [@ANCHOR: mercury_patterns_hail_directed_burst]
// Tests [@ANCHOR: mercury_patterns_tone_burst]
#[test]
fn directed_hail_extends_the_global_one() {
    let t = hail_directed_tones("k6bp");
    assert_eq!(t[..16], expand(&HAIL_TONES)[..]);
    assert_eq!(t, hail_directed_tones("K6BP"));
    assert_ne!(t[16..], hail_directed_tones("W1AW")[16..]);
    assert_eq!(hail_directed_burst("K6BP").len(), 20 * SYM);
}

// Tests [@ANCHOR: mercury_patterns_expand]
// Tests [@ANCHOR: mercury_patterns_xmatch]
#[test]
fn xmatch_counts_agreement() {
    let a = expand(&ACK_TONES);
    assert_eq!(xmatch(&a, &a, 4, false), 16);
    assert!(xmatch(&a, &a, 4, true) < 16);
    assert!(xmatch(&a, &expand(&BREAK_TONES), 4, false) <= 8);
}

// Tests [@ANCHOR: mercury_patterns_session]
#[test]
fn session_lists_are_deterministic_and_distinct() {
    assert_eq!(session_patterns(0), None);
    let a = session_patterns(0x1234).expect("lists");
    assert_eq!(session_patterns(0x1234), Some(a));
    assert_ne!(session_patterns(0x1235), Some(a));
    assert_ne!(a.0, a.1);
    for l in [a.0, a.1] {
        let mut s = l.to_vec();
        s.sort();
        s.dedup();
        assert_eq!(s.len(), 8);
    }
}

// Tests [@ANCHOR: mercury_patterns_session_seed]
#[test]
fn seed_follows_every_field_and_is_never_zero() {
    let s = session_seed(5, 0x1234, 7, "k6bp", "w1aw");
    assert_eq!(s, session_seed(5, 0x1234, 7, "K6BP", "W1AW"));
    for t in [
        session_seed(6, 0x1234, 7, "K6BP", "W1AW"),
        session_seed(5, 0x1235, 7, "K6BP", "W1AW"),
        session_seed(5, 0x1234, 8, "K6BP", "W1AW"),
        session_seed(5, 0x1234, 7, "W1AW", "K6BP"),
    ] {
        assert_ne!(t, s);
    }
    assert_ne!(s, 0);
}

// Tests [@ANCHOR: mercury_patterns_detect]
// Tests [@ANCHOR: mercury_mfsk_pattern_from_tones]
// Tests [@ANCHOR: mercury_mfsk_corr_at]
// Tests [@ANCHOR: mercury_mfsk_bandpass_f64]
#[test]
fn detector_finds_its_pattern_and_not_another() {
    let burst = pattern(&ACK_TONES);
    let mut x = vec![0i16; 3000];
    x.extend(&burst);
    x.extend(vec![0i16; 3000]);
    let (score, pos) = detect(&x, &ACK_TONES);
    assert!(score >= 15, "{score}");
    assert!(pos.abs_diff(3000) < 200, "{pos}"); // a window up to half a symbol off still reads the right peaks
    assert!(detect(&x, &BREAK_TONES).0 < 8);
    // The session lists are told apart from the global ones.
    let (a, _) = session_patterns(77).unwrap();
    assert!(detect(&x, &a).0 < 8);
}

// Tests [@ANCHOR: mercury_patterns_detect_in]
// Tests [@ANCHOR: mercury_mfsk_pattern_in]
#[test]
fn mfsk500_patterns_are_found_in_their_geometry_only() {
    let burst = pattern_in(&N500, &ACK_TONES);
    assert_eq!(burst.len(), 16 * 640);
    let mut x = vec![0i16; 3000];
    x.extend(&burst);
    x.extend(vec![0i16; 3000]);
    let (score, pos) = detect_in(&N500, &x, &ACK_TONES);
    assert!(score >= 15, "{score}");
    assert!(pos.abs_diff(3000) < 400, "{pos}");
    assert!(detect_in(&N500, &x, &BREAK_TONES).0 < 8);
    // the 1 kHz floor's detector does not take it, nor MFSK500's the floor's pattern
    assert!(detect(&x, &ACK_TONES).0 < 8);
    let mut y = vec![0i16; 3000];
    y.extend(pattern(&ACK_TONES));
    y.extend(vec![0i16; 3000]);
    assert!(detect_in(&N500, &y, &ACK_TONES).0 < 8);
}

// The seeded search and the detector are exercised by the session and detector tests above.
// Tests [@ANCHOR: mercury_patterns_splitmix64]
// Tests [@ANCHOR: mercury_patterns_window_score]
