// SPDX-License-Identifier: AGPL-3.0-or-later
//! Property tests standing in for fuzzing the Mercury ARQ entry points that take bytes off the air: the session's frame
//! handler (seeded and plain frames, every mode, hostile SNR) in the idle, calling and connected states, and the Reed-Solomon
//! piece decoder. Random and truncated input must not panic, hang, or queue unbounded work. Bounded for CI (32 cases);
//! a long run: `PROPTEST_CASES=100000 cargo test --release --test integration fuzz_mercury_session::`.
#![allow(clippy::expect_used)]

use ham_digital_modes::mercury::arq::{rs_decode, rs_piece, Mode};
use ham_digital_modes::mercury::connect;
use ham_digital_modes::mercury::session::{Session, Settings};
use proptest::prelude::*;

fn config() -> ProptestConfig {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(32);
    ProptestConfig {
        cases,
        ..ProptestConfig::default()
    }
}

const MODES: [Mode; 17] = [
    Mode::Mfsk,
    Mode::MfskN32,
    Mode::MfskW2,
    Mode::Datac16,
    Mode::Pskc,
    Mode::Datac15,
    Mode::Datac4,
    Mode::Datac3,
    Mode::Datac1,
    Mode::Datac17,
    Mode::Qam16c2,
    Mode::Datac17w,
    Mode::Qam16c2w,
    Mode::Datan1,
    Mode::Qam16n1,
    Mode::Qam16n2,
    Mode::Psk3,
];

fn any_mode() -> impl Strategy<Value = Mode> {
    (0..MODES.len()).prop_map(|i| MODES[i])
}

fn any_snr() -> impl Strategy<Value = f32> {
    prop_oneof![
        -50.0f32..50.0,
        Just(f32::NAN),
        Just(f32::INFINITY),
        Just(f32::NEG_INFINITY),
        any::<f32>()
    ]
}

fn settings(listen: bool) -> Settings {
    Settings {
        mycall: "W1AW".into(),
        secondary: vec![],
        listen,
        retries: 0,
        bw: 2300,
    }
}

/// A frame the session may accept: sometimes a valid CALL for us, else random bytes, optionally truncated or with a flipped byte.
fn any_frame() -> impl Strategy<Value = Vec<u8>> {
    let call = connect::build_call(5, "K1ABC", "W1AW", 2300, false)
        .expect("call")
        .to_vec();
    prop_oneof![
        3 => proptest::collection::vec(any::<u8>(), 0..64),
        2 => (0..=call.len(), any::<usize>(), any::<u8>()).prop_map(move |(cut, at, x)| {
            let mut f = call.clone();
            let i = at % f.len();
            f[i] ^= x;
            f.truncate(cut);
            f
        }),
    ]
}

/// What a session may hold after a burst of frames: its queues stay small.
fn check_bounded(s: &mut Session) {
    let (acts, host) = s.take();
    assert!(acts.len() < 1000 && host.len() < 1000);
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn session_survives_any_frames_when_listening(
        frames in proptest::collection::vec((any_frame(), any::<bool>(), any_mode(), any_snr(), any::<u64>()), 1..24),
        entropy in any::<u64>(),
    ) {
        let mut s = Session::new(entropy);
        s.set(settings(true));
        let mut now = 1000u64;
        for (f, seeded, mode, snr, age) in &frames {
            s.on_frame(now, f, *age, *seeded, *mode, *snr);
            now += 500;
            s.tick(now);
            s.on_tx_done(now);
            check_bounded(&mut s);
        }
        s.disconnect(now, true);
        s.tick(now + 1_000_000);
        check_bounded(&mut s);
    }

    #[test]
    fn session_survives_any_frames_after_connect_and_data(
        frames in proptest::collection::vec((any_frame(), any::<bool>(), any_mode(), any_snr(), any::<u64>()), 1..24),
        data in proptest::collection::vec(any::<u8>(), 0..3000),
        entropy in any::<u64>(),
        patterns in proptest::collection::vec(any::<u8>(), 0..6),
    ) {
        let mut s = Session::new(entropy);
        s.set(settings(false));
        s.connect(1000, "K1ABC");
        s.app_write(1000, &data);
        let mut now = 1000u64;
        for (f, seeded, mode, snr, age) in &frames {
            s.on_frame(now, f, *age, *seeded, *mode, *snr);
            now += 700;
            s.tick(now);
            s.on_tx_done(now);
            check_bounded(&mut s);
        }
        for p in &patterns {
            s.on_pattern(now, *p);
            s.carrier(*p);
        }
        s.call_progress(now);
        s.tick(now + 10_000_000);
        check_bounded(&mut s);
    }

    #[test]
    fn rs_decode_survives_any_pieces(
        k in 0usize..300,
        pieces in proptest::collection::vec((0usize..400, proptest::collection::vec(any::<u8>(), 0..40)), 0..12),
    ) {
        let _ = rs_decode(k, &pieces);
    }

    #[test]
    fn rs_roundtrips_from_any_k_distinct_pieces(
        data in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 8), 1..8),
        picks in proptest::collection::vec(any::<u8>(), 8),
    ) {
        let k = data.len();
        let mut idxs: Vec<usize> = Vec::new();
        for p in picks {
            let i = p as usize;
            if !idxs.contains(&i) && idxs.len() < k {
                idxs.push(i);
            }
        }
        let mut i = 0;
        while idxs.len() < k {
            if !idxs.contains(&i) { idxs.push(i); }
            i += 1;
        }
        let pieces: Vec<(usize, Vec<u8>)> = idxs.iter().map(|&i| (i, rs_piece(&data, i))).collect();
        prop_assert_eq!(rs_decode(k, &pieces), Some(data));
    }
}
