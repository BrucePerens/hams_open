#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The configuration of `hams_node_linkstate`.
use hams_net_bcast::linkconf::*;

const GOOD: &str = "# a node\nme k6bp\nbind 0.0.0.0:7374\nhubs /h\nroots /r\ncrls /c\ncerts /x\nissuer_keys /i # keys\nmetric 40\nneighbour k7xyz 192.0.2.1:7374 wg0 fe80::2\nneighbour W1AW [2001:db8::1]:7374 tun0\n";

// Tests [@ANCHOR: hams_net_linkconf]
// Tests [@ANCHOR: hams_net_linkconf_parse]
#[test]
fn a_configuration_is_read_and_a_bad_line_is_named() {
    let c = parse(GOOD).unwrap();
    assert_eq!(
        (c.me.as_str(), c.metric, c.neighbours.len()),
        ("K6BP", 40, 2)
    );
    assert_eq!(c.neighbours[0].call, "K7XYZ");
    assert_eq!(c.hops["K7XYZ"].via.unwrap().to_string(), "fe80::2");
    assert!(c.hops["W1AW"].via.is_none() && c.interest.is_none());
    assert_eq!(parse(&GOOD.replace("metric 40\n", "")).unwrap().metric, 50);
    // hub-issued admission settings (HAM-0026)
    let c = parse(&format!("{GOOD}attached k6bp\npresent /p\n")).unwrap();
    assert_eq!(c.attached.as_deref(), Some("K6BP"));
    assert_eq!(c.present, Some("/p".into()));
    assert!(parse(GOOD).unwrap().attached.is_none());
    // the hub's own publish endpoint is loopback only
    let c = parse(&format!("{GOOD}publish 127.0.0.1:7375\n")).unwrap();
    assert_eq!(c.publish.unwrap().port(), 7375);
    assert!(parse(&format!("{GOOD}publish 0.0.0.0:7375\n")).is_err());
    assert!(parse(GOOD).unwrap().publish.is_none());
    for (bad, why) in [
        (
            GOOD.replace("bind 0.0.0.0:7374", "bind nowhere"),
            "bad bind",
        ),
        (GOOD.replace("me k6bp\n", ""), "missing setting me"),
        (format!("{GOOD}me W1AW\n"), "line 12: setting given twice"),
        (format!("{GOOD}colour red\n"), "line 12: not a setting"),
        (GOOD.replace("fe80::2", "fe80::zz"), "line 10: bad gateway"),
        (
            GOOD.lines().take(9).collect::<Vec<_>>().join("\n"),
            "no neighbour",
        ),
    ] {
        let e = parse(&bad).unwrap_err();
        assert!(e.contains(why), "{e} should contain {why}");
    }
}

#[test]
fn roots_and_certs_may_be_given_more_than_once_and_are_required() {
    let c = parse(
        &GOOD
            .replace("roots /r\n", "roots /r\nroots /r2\n")
            .replace("certs /x\n", "certs /x\ncerts /dir\n"),
    )
    .unwrap();
    let names = |v: &[std::path::PathBuf]| {
        v.iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&c.roots), ["/r", "/r2"]);
    assert_eq!(names(&c.certs), ["/x", "/dir"]);
    assert!(parse(&GOOD.replace("roots /r\n", ""))
        .unwrap_err()
        .contains("missing setting roots"));
    assert!(parse(&GOOD.replace("certs /x\n", ""))
        .unwrap_err()
        .contains("missing setting certs"));
}

// Tests [@ANCHOR: hams_net_linkconf_issuer_keys]
// Tests [@ANCHOR: hams_net_linkconf_interest]
#[test]
fn issuer_keys_and_the_interest_set_are_read() {
    let key = format!("04{}", "ab".repeat(64));
    assert_eq!(
        issuer_keys(&format!("# keys\n{key} # relay\n\n")).unwrap()[0][0],
        4
    );
    assert!(issuer_keys("04ab").is_err());
    assert!(issuer_keys(&"zz".repeat(65)).is_err());
    let i = interest("2001:db8:1:10::/60\n# none\n\n2001:db8:1:20::/60\n").unwrap();
    assert_eq!(i.len(), 2);
    assert!(interest("2001:db8::1\n").is_err());
}

/// Scratch directory removed when dropped.
struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// Tests [@ANCHOR: hams_node_linkstate_main]
// Tests [@ANCHOR: hams_node_linkstate_run]
// Tests [@ANCHOR: hams_node_linkstate_store]
// Tests [@ANCHOR: hams_node_linkstate_read_pem]
#[test]
fn the_binary_refuses_a_bad_configuration_and_otherwise_keeps_running() {
    let bin = env!("CARGO_BIN_EXE_hams_node_linkstate");
    // temp-dir-helper: the Scratch removes the directory when dropped
    let s =
        Scratch(std::env::temp_dir().join(format!("hams_node_linkstate_{}", std::process::id())));
    std::fs::create_dir_all(&s.0).unwrap();
    let bad = std::process::Command::new(bin)
        .arg(s.0.join("none"))
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("none"));
    for f in ["roots", "crls", "issuer_keys"] {
        std::fs::write(s.0.join(f), "").unwrap();
    }
    std::fs::write(s.0.join("certs"), "").unwrap();
    std::fs::write(
        s.0.join("hubs"),
        "hamlink-hubs 1\nhub K6BP 2001:db8:100::/56\n",
    )
    .unwrap();
    let d = s.0.display();
    std::fs::write(
        s.0.join("conf"),
        format!("me K6BP\nbind 127.0.0.1:0\nhubs {d}/hubs\nroots {d}/roots\nroots {d}/roots\ncrls {d}/crls\ncerts {d}/certs\nissuer_keys {d}/issuer_keys\nneighbour W1AW 127.0.0.1:9 lo\n"),
    )
    .unwrap();
    let mut child = std::process::Command::new(bin)
        .arg(s.0.join("conf"))
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(800));
    let running = child.try_wait().unwrap().is_none();
    child.kill().unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        running,
        "exited early: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

// Tests [@ANCHOR: hams_node_linkstate_store]
#[test]
fn the_binary_starts_with_no_crl_file_present() {
    let bin = env!("CARGO_BIN_EXE_hams_node_linkstate");
    // temp-dir-helper: the Scratch removes the directory when dropped
    let s = Scratch(
        std::env::temp_dir().join(format!("hams_node_linkstate_nocrl_{}", std::process::id())),
    );
    std::fs::create_dir_all(&s.0).unwrap();
    for f in ["roots", "certs", "issuer_keys"] {
        std::fs::write(s.0.join(f), "").unwrap();
    }
    std::fs::write(
        s.0.join("hubs"),
        "hamlink-hubs 1\nhub K6BP 2001:db8:100::/56\n",
    )
    .unwrap();
    let d = s.0.display();
    std::fs::write(
        s.0.join("conf"),
        format!("me K6BP\nbind 127.0.0.1:0\nhubs {d}/hubs\nroots {d}/roots\ncrls {d}/no-such-crl.pem\ncerts {d}/certs\nissuer_keys {d}/issuer_keys\nneighbour W1AW 127.0.0.1:9 lo\n"),
    )
    .unwrap();
    let mut child = std::process::Command::new(bin)
        .arg(s.0.join("conf"))
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(800));
    let running = child.try_wait().unwrap().is_none();
    child.kill().unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        running,
        "exited early: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

// Tests [@ANCHOR: hams_node_linkstate_store]
#[test]
fn the_binary_starts_with_no_crl_and_no_intermediates_file_present() {
    let bin = env!("CARGO_BIN_EXE_hams_node_linkstate");
    // temp-dir-helper: the Scratch removes the directory when dropped
    let s = Scratch(std::env::temp_dir().join(format!(
        "hams_node_linkstate_nofetch_{}",
        std::process::id()
    )));
    std::fs::create_dir_all(&s.0).unwrap();
    for f in ["roots", "issuer_keys"] {
        std::fs::write(s.0.join(f), "").unwrap();
    }
    std::fs::write(
        s.0.join("hubs"),
        "hamlink-hubs 1\nhub K6BP 2001:db8:100::/56\n",
    )
    .unwrap();
    let d = s.0.display();
    std::fs::write(
        s.0.join("conf"),
        format!("me K6BP\nbind 127.0.0.1:0\nhubs {d}/hubs\nroots {d}/roots\ncrls {d}/no-such-crl.pem\ncerts {d}/no-such-intermediates.pem\nissuer_keys {d}/issuer_keys\nneighbour W1AW 127.0.0.1:9 lo\n"),
    )
    .unwrap();
    let mut child = std::process::Command::new(bin)
        .arg(s.0.join("conf"))
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(800));
    let running = child.try_wait().unwrap().is_none();
    child.kill().unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        running,
        "exited early: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

// Tests [@ANCHOR: hams_net_linkconf_parse]
#[test]
fn gossip_uses_port_8444_unless_a_port_is_written() {
    assert_eq!(GOSSIP_PORT, 8444);
    let t = "me k6bp\nhubs /h\nroots /r\ncrls /c\ncerts /x\nissuer_keys /i\nneighbour k7xyz 192.0.2.1 wg0\nneighbour W1AW 2001:db8::1 tun0\nneighbour N0CALL [2001:db8::2]:9000 tun1\n";
    let c = parse(t).unwrap();
    assert_eq!(c.bind.to_string(), "0.0.0.0:8444");
    assert_eq!(c.neighbours[0].addr.to_string(), "192.0.2.1:8444");
    assert_eq!(c.neighbours[1].addr.to_string(), "[2001:db8::1]:8444");
    assert_eq!(c.neighbours[2].addr.port(), 9000);
    assert!(parse(&t.replace("192.0.2.1", "192.0.2.300")).is_err());
}

// Tests [@ANCHOR: hams_net_local_publish_field]
// Tests [@ANCHOR: hams_net_local_publish_chain]
#[test]
fn the_publish_body_is_read_field_by_field_and_a_pem_chain_in_order() {
    use hams_net_bcast::local_publish::{field, pem_chain};
    let body = "{\"chain_pem\":\"a\\nb\",\"head\":\"AAEC\",\"file\":\"\"}";
    assert_eq!(field(body, "head"), Some("AAEC"));
    assert_eq!(field(body, "file"), Some(""));
    assert_eq!(field(body, "nope"), None);
    let pem = "-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n-----BEGIN CERTIFICATE-----\nBAUG\n-----END CERTIFICATE-----\n";
    assert_eq!(pem_chain(pem), vec![vec![1, 2, 3], vec![4, 5, 6]]);
    assert!(pem_chain("nothing").is_empty());
}

// Tests [@ANCHOR: hams_net_local_publish_channel_of]
#[test]
fn a_publish_path_names_a_channel_by_32_hex_digits() {
    use hams_net_bcast::local_publish::channel_of;
    assert_eq!(
        channel_of("/bcast/000102030405060708090a0b0c0d0e0f/head"),
        Some([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15])
    );
    assert_eq!(channel_of("/bcast/0001/head"), None);
    assert_eq!(channel_of("/other/000102030405060708090a0b0c0d0e0f"), None);
    assert_eq!(channel_of("/bcast/zz0102030405060708090a0b0c0d0e0f"), None);
}

// Tests [@ANCHOR: hams_net_daemon_inject]
// Tests [@ANCHOR: hams_net_daemon_head]
// Tests [@ANCHOR: hams_net_local_publish_serve_one]
// Tests [@ANCHOR: hams_net_local_publish_serve]
// the hub's publish endpoint end to end (a real hub, a real router, published and revoked, then cut off) is openwrt/image/tools/hub_offline_test.py in QEMU

// Tests [@ANCHOR: hams_net_linkconf_parse]
#[test]
fn shadow_is_off_unless_the_file_says_on() {
    assert!(!parse(GOOD).unwrap().shadow);
    assert!(parse(&format!("{GOOD}shadow on\n")).unwrap().shadow);
    assert!(!parse(&format!("{GOOD}shadow off\n")).unwrap().shadow);
    assert!(parse(&format!("{GOOD}shadow maybe\n")).is_err());
}

// Tests [@ANCHOR: hams_net_linkconf_parse]
#[test]
fn every_neighbour_not_listed_as_a_tunnel_link_is_rf() {
    assert_eq!(parse(GOOD).unwrap().rf, [0, 1]);
    // a router that publishes nothing may still say which links are tunnels
    let c = parse(&format!("{GOOD}link w1aw tunnel\nlink k7xyz rf\n")).unwrap();
    assert_eq!(c.rf, [0]);
    assert!(c.own.is_none());
}
