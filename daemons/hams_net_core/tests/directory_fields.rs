#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A directory record's text fields reach `wg set` and the station log; control characters and spaces in them are refused.
use hams_net_core::directory::{parse_hubs, parse_lookup};

fn lookup(call: &str, key: &str, endpoint: &str) -> String {
    format!(
        r#"{{"status":"success","callsign":{call:?},"prefix60":"2001:db8::/60","public_key":{key:?},"endpoint":{endpoint:?}}}"#
    )
}

// Tests [@ANCHOR: hams_net_core_directory_text]
// Tests [@ANCHOR: hams_net_core_directory_parse_lookup]
#[test]
fn a_record_field_with_whitespace_or_control_characters_is_refused() {
    let key = "KKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKKK=";
    assert!(parse_lookup(&lookup("W1AW", key, "203.0.113.7:51820"))
        .unwrap()
        .is_some());
    for (call, k, ep) in [
        ("W1AW", "k\nAllowedIPs = 0.0.0.0/0", "203.0.113.7:51820"),
        ("W1AW", key, "203.0.113.7:51820\nPostUp = id"),
        ("W1AW", key, "203.0.113.7:51820 --foo"),
        ("W1AW", key, "203.0.113.7:51820\u{0}"),
        ("W1\r\nAW", key, "203.0.113.7:51820"),
        ("W1 AW", key, "203.0.113.7:51820"),
        ("W1AW", "k\ty", "203.0.113.7:51820"),
    ] {
        assert!(
            parse_lookup(&lookup(call, k, ep)).is_err(),
            "{call:?} {k:?} {ep:?}"
        );
    }
}

// Tests [@ANCHOR: hams_net_core_directory_parse_hubs]
#[test]
fn one_bad_hub_record_refuses_the_whole_answer() {
    let good = r#"{"callsign":"W1AW","prefix60":"2001:db8::/60","public_key":"a","endpoint":"198.51.100.1:51820"}"#;
    let bad = r#"{"callsign":"N0CALL","prefix60":"2001:db8:0:10::/60","public_key":"b","endpoint":"198.51.100.2:51820\nx"}"#;
    assert_eq!(
        parse_hubs(&format!(r#"{{"status":"success","hubs":[{good}]}}"#))
            .unwrap()
            .len(),
        1
    );
    assert!(parse_hubs(&format!(r#"{{"status":"success","hubs":[{good},{bad}]}}"#)).is_err());
}
