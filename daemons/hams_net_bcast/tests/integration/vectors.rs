#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The shared wire test vectors (hams_shared docs/design/hams-net-bcast-vectors.json), also read by hams_com ham_net_bcast.
use hams_net_bcast::*;
use serde_json::Value;

fn vectors() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../hams_shared/docs/design/hams-net-bcast-vectors.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn unhex(v: &Value) -> Vec<u8> {
    let s = v.as_str().unwrap();
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn fixed<const N: usize>(v: &Value) -> [u8; N] {
    unhex(v).try_into().unwrap()
}

fn message(v: &Value) -> Message {
    Message {
        channel: fixed(&v["channel"]),
        namespace: v["namespace"].as_str().unwrap().into(),
        name: v["name"].as_str().unwrap().into(),
        seq: v["seq"].as_u64().unwrap(),
        issued_at: v["issued_at"].as_u64().unwrap(),
        pub_call: v["pub_call"].as_str().unwrap().into(),
        file_sha256: fixed(&v["file_sha256"]),
        delta_format: v["delta_format"].as_u64().unwrap() as u8,
        cert_fingerprint: fixed(&v["cert_fingerprint"]),
        payload: unhex(&v["payload"]),
        signature: unhex(&v["signature"]),
        chain: Vec::new(),
    }
}

// Tests [@ANCHOR: hams_net_bcast_channel_id]
#[test]
fn shared_vectors_channel_ids() {
    let v = vectors();
    for c in v["channel_ids"].as_array().unwrap() {
        let id = channel_id(
            c["namespace"].as_str().unwrap(),
            c["name"].as_str().unwrap(),
        );
        assert_eq!(id.to_vec(), unhex(&c["id"]));
    }
}

// Tests [@ANCHOR: hams_net_bcast_signing_bytes]
// Tests [@ANCHOR: hams_net_bcast_encode]
// Tests [@ANCHOR: hams_net_bcast_decode]
// Tests [@ANCHOR: hams_net_bcast_verify_envelope]
#[test]
fn shared_vectors_encode_decode_sign_and_verify_byte_for_byte() {
    let v = vectors();
    let signer = Signer {
        serial: vec![1],
        not_before: 0,
        not_after: u64::MAX / 2,
        public_key: unhex(&v["test_public_key_sec1"]),
        callsign: String::new(),
    };
    for mv in v["messages"].as_array().unwrap() {
        let m = message(mv);
        assert_eq!(
            signing_bytes(&m),
            unhex(&mv["signing_bytes"]),
            "{}",
            mv["label"]
        );
        assert_eq!(encode(&m), unhex(&mv["wire"]), "{}", mv["label"]);
        assert_eq!(
            decode(&unhex(&mv["wire"])),
            Some(m.clone()),
            "{}",
            mv["label"]
        );
        assert_eq!(
            verify_envelope(&m, &signer, None),
            Ok(()),
            "{}",
            mv["label"]
        );
    }
}

// Tests [@ANCHOR: hams_net_bcast_apply_delta]
// Tests [@ANCHOR: hams_net_bcast_file_matches]
#[test]
fn shared_vectors_zstd_delta_applies_to_the_new_file() {
    let v = vectors();
    let f = &v["file"];
    let new = apply_delta(&unhex(&f["old"]), &unhex(&f["zstd_patch_from_delta"])).unwrap();
    assert_eq!(new, unhex(&f["new"]));
    assert!(file_matches(&new, &fixed(&f["new_sha256"])));
}
