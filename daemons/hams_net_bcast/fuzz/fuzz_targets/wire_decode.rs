// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bytes from a neighbour: `decode` (with its chain), `encode`/`decode` round trip, `verify_envelope`, `decode_frame` and its
//! re-encoding, and `apply_delta`. Nothing panics; a decoded message re-encodes to what was read.
#![no_main]
use hams_net_bcast::flood::{decode_frame, encode_frame};
use hams_net_bcast::{apply_delta, decode, encode, signer_certificate, verify_envelope, Signer};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Some(m) = decode(data) {
        assert_eq!(decode(&encode(&m)).as_ref(), Some(&m));
        let _ = signer_certificate(&m);
        let s = Signer {
            serial: vec![1],
            not_before: 0,
            not_after: u64::MAX,
            public_key: data.iter().copied().take(65).collect(),
            callsign: String::new(),
        };
        let _ = verify_envelope(&m, &s, Some(m.issued_at));
        let _ = verify_envelope(&m, &s, None);
    }
    if let Some((station, w)) = decode_frame(data) {
        assert_eq!(
            decode_frame(&encode_frame(&station, &w)),
            Some((station, w))
        );
    }
    let half = data.len() / 2;
    let _ = apply_delta(&data[..half], &data[half..]);
});
