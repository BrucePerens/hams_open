#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The two binaries run as processes: argument and configuration errors, start with no CRL and with no network, and the hub
//! operator's offline `admit` / `revoke` refusals. Each test uses its own temporary directory.
use super::hub_issue::{make_hub, make_router, scratch, tool, BLOCK};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

const LINKSTATE: &str = env!("CARGO_BIN_EXE_hams_node_linkstate");

/// A directory of the files a minimal node configuration names; returns the path of the configuration.
fn node_files(d: &Path, extra: &str) -> std::path::PathBuf {
    for f in ["roots", "certs", "issuer_keys", "crls"] {
        std::fs::write(d.join(f), "").unwrap();
    }
    std::fs::write(
        d.join("hubs"),
        "hamlink-hubs 1\nhub K6BP 2001:db8:100::/56\n",
    )
    .unwrap();
    let p = d.display();
    let conf = d.join("conf");
    std::fs::write(
        &conf,
        format!("me K6BP\nbind 127.0.0.1:0\nhubs {p}/hubs\nroots {p}/roots\ncrls {p}/crls\ncerts {p}/certs\nissuer_keys {p}/issuer_keys\nneighbour W1AW 127.0.0.1:9 lo\n{extra}"),
    )
    .unwrap();
    conf
}

/// Runs the node binary on `conf`; a process that is still alive after a second is stopped and reported as `None`.
fn node(conf: &Path) -> (Option<i32>, String) {
    let mut c = Command::new(LINKSTATE)
        .arg(conf)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(1000));
    let code = match c.try_wait().unwrap() {
        Some(s) => Some(s.code().unwrap_or(-1)),
        None => {
            c.kill().unwrap();
            None
        }
    };
    let o: Output = c.wait_with_output().unwrap();
    (code, String::from_utf8_lossy(&o.stderr).into_owned())
}

/// Runs the node binary on `conf` expecting it to refuse and exit: waits for the exit up to a minute (a loaded machine can take
/// seconds to start the process) instead of a fixed second; `None` only when it is still running after that.
fn node_exits(conf: &Path) -> (Option<i32>, String) {
    let mut c = Command::new(LINKSTATE)
        .arg(conf)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let end = std::time::Instant::now() + Duration::from_secs(60);
    let code = loop {
        if let Some(s) = c.try_wait().unwrap() {
            break Some(s.code().unwrap_or(-1));
        }
        if std::time::Instant::now() > end {
            c.kill().unwrap();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let o: Output = c.wait_with_output().unwrap();
    (code, String::from_utf8_lossy(&o.stderr).into_owned())
}

// Tests [@ANCHOR: hams_node_linkstate_main]
#[test]
fn the_node_binary_without_a_configuration_argument_prints_usage_and_exits_2() {
    let o = Command::new(LINKSTATE).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("usage: hams_node_linkstate CONFIG"));
}

// Tests [@ANCHOR: hams_node_linkstate_run]
#[test]
fn the_node_binary_names_the_bad_setting_or_file_and_exits_1() {
    let s = scratch("node_bad");
    let d = &s.0;
    let conf = node_files(d, "");
    let good = std::fs::read_to_string(&conf).unwrap();
    let p = d.display().to_string();
    let cases: Vec<(String, &str)> = vec![
        (good.replace("me K6BP\n", ""), "missing setting me"),
        (
            good.replace("neighbour W1AW 127.0.0.1:9 lo\n", ""),
            "no neighbour",
        ),
        (format!("{good}metric fast\n"), "bad metric"),
        (format!("{good}me W1AW\n"), "given twice"),
        (format!("{good}bogus line here\n"), "not a setting"),
        (format!("{good}publish 192.0.2.1:7375\n"), "loopback"),
        (
            good.replace(&format!("{p}/hubs"), &format!("{p}/no-hubs")),
            "no-hubs",
        ),
        (
            good.replace(&format!("{p}/roots"), &format!("{p}/no-roots")),
            "no-roots",
        ),
        (
            good.replace(&format!("{p}/issuer_keys"), &format!("{p}/no-keys")),
            "no-keys",
        ),
        // a CRL path that exists but cannot be read as a file is an error, unlike one that does not exist
        (good.replace(&format!("{p}/crls"), &p), &p),
        (format!("{good}present {p}/no-chain.pem\n"), "no-chain.pem"),
    ];
    for (text, want) in cases {
        let c = d.join("case");
        std::fs::write(&c, &text).unwrap();
        let (code, err) = node_exits(&c);
        assert_eq!(code, Some(1), "{want}: {err}");
        assert!(err.contains(want), "{want} not in {err}");
    }
    std::fs::write(d.join("hubs"), "hamlink-hubs 1\nhub K6BP not-a-prefix\n").unwrap();
    let (code, err) = node_exits(&conf);
    assert_eq!(code, Some(1));
    assert!(err.contains("hub list line 2"), "{err}");
    std::fs::write(
        d.join("hubs"),
        "hamlink-hubs 1\nhub K6BP 2001:db8:100::/56\n",
    )
    .unwrap();
    std::fs::write(d.join("issuer_keys"), "04ab\n").unwrap();
    let (code, err) = node_exits(&conf);
    assert_eq!(code, Some(1));
    assert!(err.contains("130 hex"), "{err}");
}

// Tests [@ANCHOR: hams_node_linkstate_store]
#[test]
fn the_node_binary_refuses_a_garbage_root_file_but_starts_on_an_empty_one() {
    let s = scratch("node_roots");
    let d = &s.0;
    let conf = node_files(d, "");
    assert_eq!(
        node(&conf).0,
        None,
        "empty roots, no CRL, no intermediates: runs"
    );
    std::fs::write(
        d.join("roots"),
        "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
    )
    .unwrap();
    let (code, err) = node_exits(&conf);
    assert_eq!(code, Some(1), "{err}");
}

// Tests [@ANCHOR: hams_node_linkstate_run]
#[test]
fn the_node_binary_runs_with_no_internet_and_nothing_to_reach_and_keeps_a_bad_interest_file_out() {
    let s = scratch("node_offline");
    let d = &s.0;
    // every neighbour is unreachable (a documentation address) and the only link is the local one: the daemon must still run
    let conf = node_files(d, "neighbour N0CALL 192.0.2.77 wg0 fe80::2\nmetric 70\n");
    let (code, err) = node(&conf);
    assert_eq!(code, None, "{err}");
    std::fs::write(d.join("interest"), "not a prefix\n").unwrap();
    let conf = node_files(d, &format!("interest {}/interest\n", d.display()));
    let (code, err) = node(&conf);
    assert_eq!(code, None, "{err}");
    assert!(err.contains("keeping the old interest set"), "{err}");
    // the interest file may also be missing
    let conf = node_files(d, &format!("interest {}/none\n", d.display()));
    let (code, err) = node(&conf);
    assert_eq!(code, None, "{err}");
    assert!(err.contains("keeping the old interest set"), "{err}");
}

// Tests [@ANCHOR: hams_node_linkstate_run]
#[test]
fn the_node_binary_refuses_a_bind_address_that_is_taken_and_presents_a_certificate_when_attached() {
    let s = scratch("node_bind");
    let d = &s.0;
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let conf = node_files(d, "");
    let text = std::fs::read_to_string(&conf).unwrap();
    std::fs::write(
        &conf,
        text.replace("127.0.0.1:0", &taken.local_addr().unwrap().to_string()),
    )
    .unwrap();
    let (code, err) = node_exits(&conf);
    assert_eq!(code, Some(1));
    assert!(err.contains("bind"), "{err}");
    // attached to the hub, presenting a chain, writing the revoked list out and serving the loopback publish endpoint
    let pem = d.join("chain.pem");
    let o = Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=x",
            "-keyout",
        ])
        .arg(d.join("x.key"))
        .arg("-out")
        .arg(&pem)
        .output()
        .unwrap();
    assert!(o.status.success());
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let conf = node_files(
        d,
        &format!(
            "attached K6BP\npresent {}\nhub_revoked_out {}/revoked\npublish {free}\n",
            pem.display(),
            d.display()
        ),
    );
    let (code, err) = node(&conf);
    assert_eq!(code, None, "{err}");
    // the publish port is taken: the endpoint is the one thing the node will not run without
    let _held = std::net::TcpListener::bind(free).unwrap();
    let (code, err) = node_exits(&conf);
    assert_eq!(code, Some(1));
    assert!(err.contains("publish"), "{err}");
}

fn issue(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hams_hub_issue"))
        .args(args)
        .output()
        .unwrap()
}

// Tests [@ANCHOR: hams_net_hub_issue_main]
// Tests [@ANCHOR: hams_net_hub_issue_flags]
#[test]
fn the_hub_tool_refuses_an_unknown_command_a_repeated_or_valueless_flag_and_exits_2() {
    for args in [
        vec![],
        vec!["frobnicate"],
        vec!["revoke", "--revoked"],
        vec![
            "revoke",
            "--revoked",
            "a",
            "--revoked",
            "b",
            "--serial",
            "1",
        ],
        vec!["revoke", "--nope", "a"],
        vec!["admit", "--call"],
    ] {
        let o = issue(&args);
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        assert!(
            String::from_utf8_lossy(&o.stderr).contains("usage: hams_hub_issue"),
            "{args:?}"
        );
        assert!(o.stdout.is_empty());
    }
}

// Tests [@ANCHOR: hams_net_hub_issue_revoke]
// Tests [@ANCHOR: hams_net_hub_issue_publish_step]
#[test]
fn the_hub_tool_revokes_offline_once_and_refuses_a_bad_serial_a_bad_file_or_half_a_publish() {
    let s = scratch("revoke");
    let d = &s.0;
    assert!(tool(d, &["revoke", "--serial", "ab"])
        .unwrap_err()
        .contains("--revoked is required"));
    assert!(tool(d, &["revoke", "--revoked", "r"])
        .unwrap_err()
        .contains("--serial is required"));
    let out = tool(d, &["revoke", "--revoked", "r", "--serial", "0a1b"]).unwrap();
    assert!(out.starts_with("revoked 0a1b"));
    assert!(std::fs::read_to_string(d.join("r"))
        .unwrap()
        .contains("0a1b"));
    assert!(tool(d, &["revoke", "--revoked", "r", "--serial", "0a1b"])
        .unwrap_err()
        .contains("already revoked"));
    let before = std::fs::read(d.join("r")).unwrap();
    assert!(tool(d, &["revoke", "--revoked", "r", "--serial", "XYZ"]).is_err());
    assert_eq!(
        std::fs::read(d.join("r")).unwrap(),
        before,
        "a refused serial writes nothing"
    );
    // half a publish: the file is written (offline first), the error says what is missing
    assert!(tool(
        d,
        &[
            "revoke",
            "--revoked",
            "r",
            "--serial",
            "ff",
            "--hub",
            "K6BP"
        ]
    )
    .unwrap_err()
    .contains("together"));
    // a revoked file that is garbage is named, with its line
    std::fs::write(d.join("bad"), "not hex at all\n").unwrap();
    assert!(tool(d, &["revoke", "--revoked", "bad", "--serial", "ff"])
        .unwrap_err()
        .contains("bad: line"));
    // a revoked path that is a directory is not "missing"
    assert!(tool(d, &["revoke", "--revoked", ".", "--serial", "ff"]).is_err());
    // publishing with the hub unreachable fails but leaves the offline edit in place
    let e = tool(
        d,
        &[
            "revoke",
            "--revoked",
            "r",
            "--serial",
            "ee",
            "--hub",
            "K6BP",
            "--key",
            "none.pem",
            "--chain",
            "none.pem",
            "--server",
            "127.0.0.1:1",
        ],
    )
    .unwrap_err();
    assert!(!e.is_empty());
    assert!(std::fs::read_to_string(d.join("r")).unwrap().contains("ee"));
}

// Tests [@ANCHOR: hams_net_hub_issue_admit]
#[test]
fn the_hub_tool_admit_names_each_missing_or_bad_input_and_issues_offline_with_no_network() {
    let s = scratch("admit");
    let d = &s.0;
    make_hub(d, "K6BP", "5");
    make_router(d, "r1");
    fn base<'a>(extra: &[&'a str]) -> Vec<&'a str> {
        let mut v = vec![
            "admit",
            "--hub-key",
            "K6BP.key",
            "--hub-cert",
            "K6BP.pem",
            "--pubkey",
            "r1.pub",
            "--call",
            "W1AW",
            "--block",
            BLOCK,
            "--grants",
            "g",
            "--out",
            "r1.pem",
        ];
        v.extend_from_slice(extra);
        v
    }
    let missing = |flag: &str| {
        let mut a = base(&[]);
        let i = a.iter().position(|x| *x == flag).unwrap();
        a.drain(i..i + 2);
        tool(d, &a).unwrap_err()
    };
    for f in [
        "--call",
        "--grants",
        "--out",
        "--block",
        "--hub-cert",
        "--hub-key",
    ] {
        let e = missing(f);
        assert!(e.contains(f) || e.contains("usage"), "{f}: {e}");
    }
    assert!(missing("--pubkey").contains("exactly one of --csr and --pubkey"));
    let both = base(&["--csr", "r1.csr"]);
    assert!(tool(d, &both).unwrap_err().contains("exactly one"));
    let nowhere = |a: &[&str]| tool(d, a).unwrap_err();
    assert!(nowhere(&base(&["--now", "yesterday"])).contains("--now"));
    assert!(nowhere(&base(&["--prefix", "nonsense"])).contains("not a prefix"));
    std::fs::write(d.join("junk.pem"), "junk").unwrap();
    let mut a = base(&[]);
    let i = a.iter().position(|x| *x == "K6BP.pem").unwrap();
    a[i] = "junk.pem";
    assert!(nowhere(&a).contains("--hub-cert"));
    let mut a = base(&[]);
    let i = a.iter().position(|x| *x == "K6BP.key").unwrap();
    a[i] = "no-such.key";
    assert!(nowhere(&a).contains("no-such.key"));
    let mut a = base(&[]);
    let i = a.iter().position(|x| *x == "r1.pub").unwrap();
    a[i] = "junk.pem";
    assert!(nowhere(&a).contains("junk.pem"));
    // a request whose signature does not verify is refused
    let csr = std::fs::read_to_string(d.join("r1.csr")).unwrap();
    let mut lines: Vec<String> = csr.lines().map(String::from).collect();
    let n = lines.len() - 2;
    lines[n] = lines[n].chars().rev().collect();
    std::fs::write(d.join("tampered.csr"), lines.join("\n") + "\n").unwrap();
    let mut a = base(&[]);
    let i = a.iter().position(|x| *x == "--pubkey").unwrap();
    a[i] = "--csr";
    a[i + 1] = "tampered.csr";
    assert!(tool(d, &a).is_err());
    assert!(
        !d.join("r1.pem").exists() && !d.join("g").exists(),
        "a refusal writes nothing"
    );
    // a damaged grant list is named with its line and not overwritten
    std::fs::write(d.join("g"), "garbage\n").unwrap();
    let e = nowhere(&base(&[]));
    assert!(e.contains("g: line"), "{e}");
    assert_eq!(std::fs::read_to_string(d.join("g")).unwrap(), "garbage\n");
    std::fs::remove_file(d.join("g")).unwrap();
    // the happy path needs no network: both files appear, the serial is printed
    let out = tool(d, &base(&["--now", &super::hub_issue::NOW.to_string()])).unwrap();
    assert!(out.contains("signed W1AW's router certificate"), "{out}");
    assert!(d.join("r1.pem").exists() && !std::fs::read(d.join("g")).unwrap().is_empty());
    // a different prefix for a callsign that already holds one is refused
    let e = nowhere(&base(&["--prefix", "2001:db8:ab00:4010::/60"]));
    assert!(e.contains("already holds"), "{e}");
    // a publish that names only part of its inputs fails after the offline files are written
    let e = nowhere(&base(&["--hub", "K6BP"]));
    assert!(e.contains("together"), "{e}");
}
