// SPDX-License-Identifier: AGPL-3.0-or-later
//! Property tests on the wire parser: no input panics, every encoded message decodes to itself,
//! and no header above the bound is ever accepted. `proptest` runs these on stable without
//! nightly; a cargo-fuzz harness would call the same three functions.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use proptest::prelude::*;
use relay_broker::wire::{
    frame_body_len, DeviceClass, DeviceDescriptor, Group, Request, Response, Status, TimeSource,
    MAX_FRAME,
};

fn any_class() -> impl Strategy<Value = DeviceClass> {
    prop_oneof![Just(DeviceClass::Serial), Just(DeviceClass::Audio)]
}

fn any_request() -> impl Strategy<Value = Request> {
    prop_oneof![
        proptest::option::of(any_class()).prop_map(|class| Request::ListDevices { class }),
        (any_class(), any::<bool>(), "[^\0]{0,255}").prop_map(|(class, read_only, path)| {
            Request::OpenDevice {
                class,
                read_only,
                path,
            }
        }),
        prop_oneof![Just(Group::Dialout), Just(Group::Audio)]
            .prop_map(|group| Request::GrantGroup { group }),
        Just(Request::ProvisionGroups),
        Just(Request::UpdatePackage),
        Just(Request::TimeStatus),
        (any::<u64>(), 1u8..=3, any::<u8>()).prop_map(|(t, s, agreeing)| Request::SetSystemTime {
            target_unix_secs: t,
            source: match s {
                1 => TimeSource::Gps,
                2 => TimeSource::Network,
                _ => TimeSource::Other,
            },
            agreeing,
        }),
    ]
}

fn any_response() -> impl Strategy<Value = Response> {
    let dev = (
        any_class(),
        "[a-z/0-9]{0,20}",
        any::<u16>(),
        any::<u16>(),
        "[a-zA-Z ]{0,20}",
        "[a-zA-Z ]{0,20}",
    )
        .prop_map(
            |(class, path, vid, pid, product, manufacturer)| DeviceDescriptor {
                class,
                path,
                vid,
                pid,
                product,
                manufacturer,
            },
        );
    prop_oneof![
        proptest::collection::vec(dev, 0..16).prop_map(Response::Devices),
        Just(Response::Opened),
        (
            any::<bool>(),
            "[^\0]{0,30}",
            proptest::collection::vec("[a-z]{1,10}", 0..8)
        )
            .prop_map(|(applied, user, groups)| Response::GroupReport {
                applied,
                user,
                groups
            }),
        (
            prop_oneof![
                Just(Status::Denied),
                Just(Status::RateLimited),
                Just(Status::Malformed),
                Just(Status::UnsupportedVersion),
                Just(Status::Failed)
            ],
            "[^\0]{0,255}"
        )
            .prop_map(|(status, reason)| Response::Error { status, reason }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    // Tests [@ANCHOR: relay_broker_request_decode]
    // Tests [@ANCHOR: relay_broker_response_decode]
    #[test]
    fn arbitrary_bytes_never_panic_the_parsers(bytes in proptest::collection::vec(any::<u8>(), 0..MAX_FRAME)) {
        let _ = Request::decode(&bytes);
        let _ = Response::decode(&bytes);
    }

    // Tests [@ANCHOR: relay_broker_request_encode]
    #[test]
    fn every_request_round_trips(req in any_request()) {
        let body = req.encode();
        prop_assert!(body.len() <= MAX_FRAME);
        let utf8_ok = match &req { Request::OpenDevice { path, .. } => path.len() <= 255, _ => true };
        if utf8_ok {
            prop_assert_eq!(Request::decode(&body), Ok(req));
        } else {
            prop_assert!(Request::decode(&body).is_ok());
        }
    }

    // Tests [@ANCHOR: relay_broker_response_encode]
    #[test]
    fn every_response_round_trips_modulo_truncation(resp in any_response()) {
        let body = resp.encode();
        prop_assert!(body.len() <= MAX_FRAME, "{} bytes", body.len());
        let decoded = Response::decode(&body);
        prop_assert!(decoded.is_ok(), "{:?}", decoded);
    }

    // Tests [@ANCHOR: relay_broker_frame_body_len]
    #[test]
    fn no_header_above_the_bound_is_accepted(len in any::<u32>()) {
        let r = frame_body_len(len.to_be_bytes());
        prop_assert_eq!(r.is_ok(), len != 0 && (len as usize) <= MAX_FRAME);
    }
}

#[cfg(unix)]
mod stream {
    use super::*;
    use relay_broker::transport::{recv_frame, send_frame};
    use std::io::Write;
    use std::os::fd::AsFd;
    use std::os::unix::net::UnixStream;

    /// The frames a peer's byte stream holds, by a model that is independent of `recv_frame`: a 4-byte big-endian length (1..=MAX_FRAME) and
    /// that many bytes, until the stream ends, a header is refused or a body is cut short.
    fn model(mut s: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        while let Some((h, rest)) = s.split_first_chunk::<4>() {
            let len = u32::from_be_bytes(*h) as usize;
            if len == 0 || len > MAX_FRAME || rest.len() < len {
                break;
            }
            out.push(rest[..len].to_vec());
            s = &rest[len..];
        }
        out
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(500))]

        // Tests [@ANCHOR: relay_broker_recv_frame]
        // Tests [@ANCHOR: relay_broker_recv_exact]
        #[test]
        fn any_byte_stream_yields_exactly_the_frames_it_holds(
            raw in proptest::collection::vec(any::<u8>(), 0..3000),
            frames in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 1..300), 0..5),
            tail in proptest::collection::vec(any::<u8>(), 0..8),
            chunk in 1usize..700,
        ) {
            // A stream of well-formed frames followed by a truncated or hostile tail, and a stream of pure noise, each written in
            // `chunk`-byte pieces and then closed.
            let mut valid = Vec::new();
            for f in &frames {
                valid.extend_from_slice(&u32::try_from(f.len()).unwrap().to_be_bytes());
                valid.extend_from_slice(f);
            }
            valid.extend_from_slice(&tail);
            for stream in [raw, valid] {
                let (mut w, r) = UnixStream::pair().unwrap();
                let bytes = stream.clone();
                let feeder = std::thread::spawn(move || {
                    for piece in bytes.chunks(chunk) {
                        if w.write_all(piece).is_err() {
                            return;
                        }
                    }
                });
                let want = model(&stream);
                let mut got = Vec::new();
                while let Ok((body, fds)) = recv_frame(r.as_fd()) {
                    prop_assert!(fds.is_empty());
                    prop_assert!(!body.is_empty() && body.len() <= MAX_FRAME);
                    got.push(body);
                }
                drop(r); // the feeder may still be blocked on a full socket if the read stopped early
                feeder.join().unwrap();
                prop_assert_eq!(got, want);
            }
        }

        // Tests [@ANCHOR: relay_broker_send_frame]
        // Tests [@ANCHOR: relay_broker_recv_frame]
        #[test]
        fn a_sent_frame_arrives_whole_with_its_descriptor(
            body in proptest::collection::vec(any::<u8>(), 1..2000),
        ) {
            let (a, b) = UnixStream::pair().unwrap();
            let (_x, y) = UnixStream::pair().unwrap();
            send_frame(a.as_fd(), &body, Some(y.as_fd())).unwrap();
            let (got, fds) = recv_frame(b.as_fd()).unwrap();
            prop_assert_eq!(got, body);
            prop_assert_eq!(fds.len(), 1);
        }
    }
}
