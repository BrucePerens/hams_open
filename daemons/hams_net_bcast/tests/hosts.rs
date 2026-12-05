//! Host-table parser and merge tests.
#![allow(clippy::unwrap_used)]
use hams_net_bcast::hosts::*;
use std::net::IpAddr;

fn e(name: &str, a: &str) -> Entry {
    Entry {
        name: name.into(),
        addr: a.parse::<IpAddr>().unwrap(),
    }
}

// Tests [@ANCHOR: hams_net_hosts_owner_of]
#[test]
fn owner_is_label_left_of_ham() {
    assert_eq!(owner_of("gw.k6bp.ham"), Some("k6bp"));
    assert_eq!(owner_of("a.b.k6bp.ham"), Some("k6bp"));
    assert_eq!(owner_of("k6bp.ham"), Some("k6bp"));
    assert_eq!(owner_of("k6bp.com"), None);
}

// Tests [@ANCHOR: hams_net_hosts_owner_label]
#[test]
fn slashed_call_uses_base() {
    assert_eq!(owner_label("K6BP/M"), "k6bp");
    assert_eq!(owner_label("K6BP"), "k6bp");
}

// Tests [@ANCHOR: hams_net_hosts_parse]
// Tests [@ANCHOR: hams_net_hosts_entry]
// Tests [@ANCHOR: hams_net_hosts_parsed]
// Tests [@ANCHOR: hams_net_hosts_canonical]
#[test]
fn canonical_roundtrip_sorted_ipv4_first() {
    let src = b"2001:db8::1 gw.k6bp.ham\n10.0.0.2 gw.k6bp.ham\n10.0.0.1 gw.k6bp.ham\n10.0.0.9 a.k6bp.ham\n";
    let p = parse(src, Some("K6BP"));
    assert_eq!(p.dropped, 0);
    let c = canonical(&p.entries);
    assert_eq!(
        c,
        b"10.0.0.9 a.k6bp.ham\n10.0.0.1 gw.k6bp.ham\n10.0.0.2 gw.k6bp.ham\n2001:db8::1 gw.k6bp.ham\n"
    );
    assert_eq!(parse(&c, Some("k6bp")).entries, p.entries);
}

// Tests [@ANCHOR: hams_net_hosts_parse]
#[test]
fn owner_spoofing_dropped() {
    let p = parse(
        b"10.0.0.1 gw.n0call.ham\n10.0.0.2 gw.k6bp.ham\n10.0.0.3 k6bp.n0call.ham\n",
        Some("K6BP/P"),
    );
    assert_eq!(p.entries, vec![e("gw.k6bp.ham", "10.0.0.2")]);
    assert_eq!(p.dropped, 2);
}

// Tests [@ANCHOR: hams_net_hosts_parse_line]
#[test]
fn alias_and_junk_lines_dropped() {
    for bad in [
        "10.0.0.1 a.k6bp.ham b.k6bp.ham",
        "10.0.0.1",
        "",
        "# c",
        "10.0.0.1  a.k6bp.ham",
        "10.0.0.1\ta.k6bp.ham",
        "10.0.0.1 A.k6bp.ham",
        "10.0.0.1 a.k6bp.com",
        "10.0.0.1 .ham",
        "10.0.0.1 a..k6bp.ham",
        "10.0.0.1 a_b.k6bp.ham",
        "10.0.0.1 a.k6bp.ham\r",
    ] {
        let p = parse(format!("{bad}\n").as_bytes(), None);
        assert!(p.entries.is_empty(), "{bad:?}");
        assert_eq!(p.dropped, 1, "{bad:?}");
    }
    assert!(parse(b"10.0.0.1 \xff.k6bp.ham\n", None).entries.is_empty());
}

// Tests [@ANCHOR: hams_net_hosts_valid_name]
#[test]
fn name_length_limits() {
    let l63 = "a".repeat(63);
    let l64 = "a".repeat(64);
    assert_eq!(
        parse(format!("10.0.0.1 {l63}.k6bp.ham\n").as_bytes(), None)
            .entries
            .len(),
        1
    );
    assert!(parse(format!("10.0.0.1 {l64}.k6bp.ham\n").as_bytes(), None)
        .entries
        .is_empty());
    let long = format!("{0}.{0}.{0}.{0}.k6bp.ham", l63);
    assert!(long.len() > 253);
    assert!(parse(format!("10.0.0.1 {long}\n").as_bytes(), None)
        .entries
        .is_empty());
}

// Tests [@ANCHOR: hams_net_hosts_valid_addr]
#[test]
fn address_junk_dropped() {
    for a in [
        "0.0.0.0",
        "127.0.0.1",
        "169.254.1.1",
        "224.0.0.1",
        "::",
        "::1",
        "fe80::1",
        "febf::1",
        "ff02::1",
        "::ffff:10.0.0.1",
        "::10.0.0.1",
        "10.0.0.1/8",
        "10.0.0.256",
        "010.0.0.1",
        "fe80::1%eth0",
        "1.2.3",
        "",
    ] {
        let p = parse(format!("{a} a.k6bp.ham\n").as_bytes(), None);
        assert!(p.entries.is_empty(), "{a:?}");
    }
    for a in ["10.1.2.3", "44.0.0.1", "2001:db8::5", "fd00::1", "fec0::1"] {
        assert_eq!(
            parse(format!("{a} a.k6bp.ham\n").as_bytes(), None)
                .entries
                .len(),
            1,
            "{a}"
        );
    }
}

// Tests [@ANCHOR: hams_net_hosts_parse]
#[test]
fn aggregate_takes_any_ham_name_and_empty_file_is_empty() {
    let p = parse(
        b"10.0.0.1 www.hams.ham\n10.0.0.1 gw.k6bp.ham\n10.0.0.1 gw.k6bp.ham\n",
        None,
    );
    assert_eq!(p.entries.len(), 2);
    assert_eq!(
        parse(b"", Some("k6bp")),
        Parsed {
            entries: vec![],
            dropped: 0
        }
    );
}

// Tests [@ANCHOR: hams_net_hosts_merge]
#[test]
fn deletion_survives_a_stale_aggregate() {
    let owner = [e("gw.k6bp.ham", "10.0.0.2")];
    let agg = [
        e("gw.k6bp.ham", "10.0.0.2"),
        e("old.k6bp.ham", "10.0.0.7"),
        e("gw.w1aw.ham", "10.0.0.9"),
    ];
    let m = merge(&[("K6BP", &owner[..])], &agg);
    assert_eq!(
        m,
        vec![e("gw.k6bp.ham", "10.0.0.2"), e("gw.w1aw.ham", "10.0.0.9")]
    );
    // An owner whose channel is not followed comes from the aggregate; two channels of one owner are unioned.
    assert_eq!(merge(&[], &agg).len(), 3);
    let (a, b) = (
        [e("a.k6bp.ham", "10.0.0.1")],
        [e("a.k6bp.ham", "10.0.0.1"), e("b.k6bp.ham", "10.0.0.2")],
    );
    assert_eq!(
        merge(&[("K6BP", &a[..]), ("k6bp/m", &b[..])], &agg).len(),
        3
    );
}

// Tests [@ANCHOR: hams_net_hosts_parse]
// Tests [@ANCHOR: hams_net_hosts_merge]
#[test]
fn random_input_never_yields_a_foreign_or_invalid_entry() {
    let alphabet: &[&[u8]] = &[
        b"10.0.0.1",
        b"::1",
        b"2001:db8::1",
        b" ",
        b"\n",
        b"a",
        b"k6bp",
        b"w1aw",
        b".",
        b".ham",
        b"-",
        b"\xff",
        b"#",
        b"\r",
    ];
    let mut x: u64 = 0x9e3779b97f4a7c15;
    for _ in 0..20000 {
        let mut buf = Vec::new();
        for _ in 0..(x % 14) {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            buf.extend_from_slice(alphabet[(x % alphabet.len() as u64) as usize]);
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let p = parse(&buf, Some("k6bp"));
        for en in &p.entries {
            assert_eq!(owner_of(&en.name), Some("k6bp"));
            assert!(!en.addr.is_loopback() && !en.addr.is_unspecified());
        }
        let c = canonical(&p.entries);
        assert_eq!(
            parse(&c, Some("k6bp")),
            Parsed {
                entries: p.entries.clone(),
                dropped: 0
            }
        );
    }
}
