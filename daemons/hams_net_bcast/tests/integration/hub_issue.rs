#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The hub operator tool (HAM-0026 section 4): signs a router certificate with the hub certificate key, grants the /60 and publishes the
//! revocation, all offline. A router applies `hub_cert::accept_hub_issued` to what `hub_issue::read_hub_issued` reads from the files.
//! The root and the hub certificate (policy .2.5, hub-callsign extension .1.7) are made with the openssl tool, independent of the tool.
use hams_net_bcast::hub_cert::*;
use hams_net_bcast::hub_issue::*;
use hams_net_bcast::routing::*;
use openssl::ec::{EcGroup, EcKey};
use openssl::nid::Nid;
use openssl::pkey::PKey;
use openssl::x509::{X509NameBuilder, X509ReqBuilder, X509};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Scratch directory removed when dropped.
pub(crate) struct Scratch(pub(crate) PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn scratch(n: &str) -> Scratch {
    // a counter too: two tests that pick the same name must not share (and delete) one directory
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let k = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // temp-dir-helper: the returned Scratch removes the directory when dropped
    let d = std::env::temp_dir().join(format!("hams_hub_issue_{n}_{}_{k}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Scratch(d)
}

fn openssl(d: &Path, args: &[&str]) {
    let o = Command::new("openssl")
        .args(args)
        .current_dir(d)
        .output()
        .unwrap();
    assert!(o.status.success(), "openssl {args:?}: {o:?}");
}

pub(crate) const BLOCK: &str = "2001:db8:ab00:4000::/56";
pub(crate) const NOW: u64 = 1_800_000_000;

/// A root and a hub certificate for `hub` (`<hub>.pem`, `<hub>.key`) with the policy and the extension; `policy` is the last arc.
pub(crate) fn make_hub(d: &Path, hub: &str, policy: &str) {
    make_hub_days(d, hub, policy, "3650");
}

/// The same, valid `days` days from the real clock.
fn make_hub_days(d: &Path, hub: &str, policy: &str, days: &str) {
    if !d.join("root.pem").exists() {
        openssl(
            d,
            &[
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:P-256",
                "-nodes",
                "-days",
                "3650",
                "-subj",
                "/CN=root",
                "-keyout",
                "root.key",
                "-out",
                "root.pem",
            ],
        );
    }
    let hex: String = std::iter::once(0x0c)
        .chain(std::iter::once(hub.len() as u8))
        .chain(hub.bytes())
        .map(|b| format!("{b:02X}"))
        .collect();
    std::fs::write(
        d.join(format!("{hub}.ext")),
        format!(
            "certificatePolicies=1.3.6.1.4.1.66926.2.{policy}\n1.3.6.1.4.1.66926.1.7=DER:{hex}\n"
        ),
    )
    .unwrap();
    let (key, csr, pem, ext) = (
        format!("{hub}.key"),
        format!("{hub}.csr"),
        format!("{hub}.pem"),
        format!("{hub}.ext"),
    );
    openssl(
        d,
        &[
            "genpkey",
            "-algorithm",
            "EC",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-out",
            &key,
        ],
    );
    openssl(
        d,
        &[
            "req",
            "-new",
            "-key",
            &key,
            "-subj",
            &format!("/CN={hub} hub"),
            "-out",
            &csr,
        ],
    );
    openssl(
        d,
        &[
            "x509",
            "-req",
            "-in",
            &csr,
            "-CA",
            "root.pem",
            "-CAkey",
            "root.key",
            "-CAcreateserial",
            "-days",
            days,
            "-extfile",
            &ext,
            "-out",
            &pem,
        ],
    );
}

/// A router key and its certificate request (`router.csr`); the Subject is whatever the router put, the hub does not read it.
pub(crate) fn make_router(d: &Path, name: &str) {
    let key = PKey::from_ec_key(
        EcKey::generate(&EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap()).unwrap(),
    )
    .unwrap();
    let mut n = X509NameBuilder::new().unwrap();
    n.append_entry_by_text("CN", "whatever").unwrap();
    let mut b = X509ReqBuilder::new().unwrap();
    b.set_subject_name(&n.build()).unwrap();
    b.set_pubkey(&key).unwrap();
    b.sign(&key, openssl::hash::MessageDigest::sha256())
        .unwrap();
    std::fs::write(d.join(format!("{name}.csr")), b.build().to_pem().unwrap()).unwrap();
    std::fs::write(
        d.join(format!("{name}.pub")),
        key.public_key_to_pem().unwrap(),
    )
    .unwrap();
}

pub(crate) fn tool(d: &Path, args: &[&str]) -> Result<String, String> {
    let o = Command::new(env!("CARGO_BIN_EXE_hams_hub_issue"))
        .args(args)
        .current_dir(d)
        .output()
        .unwrap();
    if o.status.success() {
        Ok(String::from_utf8(o.stdout).unwrap())
    } else {
        Err(String::from_utf8(o.stderr).unwrap())
    }
}

fn pem(d: &Path, f: &str) -> X509 {
    X509::from_pem(&std::fs::read(d.join(f)).unwrap()).unwrap()
}

/// What a router reads and holds: the hub list with K6BP and N0CALL, the grant list file as the router would hold it.
fn context_for<'a>(
    attached: &'a str,
    list: &'a HubList,
    grants: &'a Grants,
    revoked: Option<&'a BTreeSet<String>>,
    hub_time: u64,
) -> Context<'a> {
    Context {
        attached_hub: attached,
        list,
        grants,
        hub_revoked: revoked,
        relay_revoked: None,
        hub_time,
    }
}

fn held_grants(d: &Path, hub: &str) -> Grants {
    let mut g = Grants::default();
    let set = parse_grant_list(&std::fs::read(d.join("grants")).unwrap()).unwrap();
    g.hub
        .insert(hub.into(), set.into_iter().map(|(_, p, _)| p).collect());
    g
}

const HUBS: &str =
    "hamlink-hubs 1\nhub K6BP 2001:db8:ab00:4000::/56\nhub N0CALL 2001:db8:ab00:5000::/56\n";

// Tests [@ANCHOR: hams_net_hub_issue_router_cert]
// Tests [@ANCHOR: hams_net_hub_issue_read]
// Tests [@ANCHOR: hams_net_hub_issue_hub_callsign]
// Tests [@ANCHOR: hams_net_hub_issue_after_oid]
// Tests [@ANCHOR: hams_net_hub_cert_allocate_60]
#[test]
fn a_router_attached_to_the_issuing_hub_accepts_the_certificate_and_a_router_under_another_hub_refuses_it(
) {
    let s = scratch("accept");
    let d = &s.0;
    make_hub(d, "K6BP", "5");
    make_router(d, "router");
    let out = tool(
        d,
        &[
            "admit",
            "--hub-key",
            "K6BP.key",
            "--hub-cert",
            "K6BP.pem",
            "--csr",
            "router.csr",
            "--call",
            "KJ6NEW",
            "--block",
            BLOCK,
            "--grants",
            "grants",
            "--out",
            "router.pem",
            "--now",
            &NOW.to_string(),
        ],
    )
    .unwrap();
    // the first free /60 of the hub's own block is granted
    assert!(out.contains("2001:db8:ab00:4000::/60"), "{out}");
    let (router, hub, root) = (pem(d, "router.pem"), pem(d, "K6BP.pem"), pem(d, "root.pem"));
    let member = Prefix::parse("2001:db8:ab00:4000::/60").unwrap();
    let facts = read_hub_issued(&router, &hub, &[], &root, member).unwrap();
    assert_eq!(
        (
            facts.operator.as_str(),
            facts.router_hub.as_str(),
            facts.hub_names.as_str()
        ),
        ("KJ6NEW", "K6BP", "K6BP")
    );
    assert!(facts.hub_policy_issues && facts.chain_ok);
    assert_eq!(facts.router_not_after - NOW, 90 * 86_400);
    assert!(facts.router_not_before <= NOW);
    let list = parse_hub_list(HUBS.as_bytes()).unwrap();
    let grants = held_grants(d, "K6BP");
    assert_eq!(
        accept_hub_issued(&context_for("K6BP", &list, &grants, None, NOW), &facts),
        Ok(())
    );
    assert_eq!(
        accept_hub_issued(&context_for("N0CALL", &list, &grants, None, NOW), &facts),
        Err(Refusal::NotAttached)
    );
    // the same certificate 91 days later, by the hub's clock
    assert_eq!(
        accept_hub_issued(
            &context_for("K6BP", &list, &grants, None, NOW + 91 * 86_400),
            &facts
        ),
        Err(Refusal::NotValidAtHubTime)
    );
    // a second operator gets the next /60, not the same one
    make_router(d, "router2");
    let out = tool(
        d,
        &[
            "admit",
            "--hub-key",
            "K6BP.key",
            "--hub-cert",
            "K6BP.pem",
            "--pubkey",
            "router2.pub",
            "--call",
            "W1NEW",
            "--block",
            BLOCK,
            "--grants",
            "grants",
            "--out",
            "router2.pem",
            "--now",
            &NOW.to_string(),
        ],
    )
    .unwrap();
    assert!(out.contains("2001:db8:ab00:4010::/60"), "{out}");
}

// Tests [@ANCHOR: hams_net_hub_issue_read]
#[test]
fn a_certificate_from_a_key_that_is_not_the_hubs_or_a_hub_cert_that_may_not_issue_does_not_verify()
{
    let s = scratch("bad");
    let d = &s.0;
    make_hub(d, "K6BP", "5");
    make_hub(d, "N0CALL", "5");
    make_hub(d, "W1STN", "1"); // a plain station certificate policy
    make_router(d, "router");
    let member = Prefix::parse("2001:db8:ab00:4000::/60").unwrap();
    let args = |hub: &'static str| {
        [
            "admit",
            "--hub-key",
            Box::leak(format!("{hub}.key").into_boxed_str()),
            "--hub-cert",
            Box::leak(format!("{hub}.pem").into_boxed_str()),
            "--csr",
            "router.csr",
            "--call",
            "KJ6NEW",
            "--block",
            BLOCK,
            "--grants",
            "g",
            "--out",
            "r.pem",
            "--now",
            "1800000000",
        ]
    };
    // the tool refuses to sign with a certificate that does not carry the issuing policy
    assert!(tool(d, &args("W1STN")).unwrap_err().contains("policy"));
    assert!(!d.join("r.pem").exists() && !d.join("g").exists());
    // signed by K6BP, read against N0CALL's hub certificate: the signature does not verify
    tool(d, &args("K6BP")).unwrap();
    let (router, other, root) = (pem(d, "r.pem"), pem(d, "N0CALL.pem"), pem(d, "root.pem"));
    let facts = read_hub_issued(&router, &other, &[], &root, member).unwrap();
    assert!(!facts.chain_ok);
    // a hub certificate that does not chain to the pinned root
    let (hub, other_root) = (pem(d, "K6BP.pem"), pem(d, "W1STN.pem"));
    assert!(
        !read_hub_issued(&router, &hub, &[], &other_root, member)
            .unwrap()
            .chain_ok
    );
    // the policy flag is read from the certificate
    assert!(
        !read_hub_issued(&router, &pem(d, "W1STN.pem"), &[], &root, member)
            .unwrap()
            .hub_policy_issues
    );
}

// Tests [@ANCHOR: hams_net_hub_issue_admit]
// Tests [@ANCHOR: hams_net_hub_issue_flags]
#[test]
fn a_grant_outside_the_hubs_block_or_a_full_block_refuses_and_writes_nothing() {
    let s = scratch("block");
    let d = &s.0;
    make_hub(d, "K6BP", "5");
    make_router(d, "router");
    let base = [
        "admit",
        "--hub-key",
        "K6BP.key",
        "--hub-cert",
        "K6BP.pem",
        "--csr",
        "router.csr",
        "--call",
        "KJ6NEW",
        "--block",
        BLOCK,
        "--grants",
        "g",
        "--out",
        "r.pem",
        "--now",
        "1800000000",
    ];
    let mut out_of_block = base.to_vec();
    out_of_block.extend(["--prefix", "2001:db8:ab00:5000::/60"]);
    assert!(tool(d, &out_of_block).unwrap_err().contains("own block"));
    assert!(!d.join("r.pem").exists() && !d.join("g").exists());
    // a /56 holds sixteen /60s; the seventeenth is refused
    for i in 0..16 {
        let mut a = base.to_vec();
        let o = format!("r{i}.pem");
        let at = a.iter().position(|x| *x == "r.pem").unwrap();
        a[at] = &o;
        let call = format!("KJ6A{}", (b'A' + i as u8) as char);
        let at = a.iter().position(|x| *x == "KJ6NEW").unwrap();
        a[at] = &call;
        tool(d, &a).unwrap();
    }
    assert!(tool(d, &base).unwrap_err().contains("no free"));
    assert!(!d.join("r.pem").exists());
}

// Tests [@ANCHOR: hams_net_hub_issue_router_cert]
// Tests [@ANCHOR: hams_net_hub_issue_admit]
#[test]
fn an_expired_hub_certificate_issues_nothing_and_a_router_certificate_never_outlives_it() {
    let s = scratch("expiry");
    let d = &s.0;
    make_hub_days(d, "K6BP", "5", "30");
    make_router(d, "router");
    let args = |now: &'static str| {
        [
            "admit",
            "--hub-key",
            "K6BP.key",
            "--hub-cert",
            "K6BP.pem",
            "--csr",
            "router.csr",
            "--call",
            "KJ6NEW",
            "--block",
            BLOCK,
            "--grants",
            "grants",
            "--out",
            "router.pem",
            "--now",
            now,
        ]
    };
    // by the hub's clock the hub certificate ended 100 days before
    assert!(tool(d, &args("1900000000"))
        .unwrap_err()
        .contains("expired"));
    assert!(!d.join("router.pem").exists() && !d.join("grants").exists());
    // 10 days left: the router certificate ends with the hub certificate, not 90 days on
    let hub = pem(d, "K6BP.pem");
    let ends = hub_end(&hub);
    let now = (ends - 10 * 86_400).to_string();
    tool(d, &args(Box::leak(now.into_boxed_str()))).unwrap();
    let router = pem(d, "router.pem");
    let root = pem(d, "root.pem");
    let member = Prefix::parse("2001:db8:ab00:4000::/60").unwrap();
    let facts = read_hub_issued(&router, &hub, &[], &root, member).unwrap();
    assert_eq!(facts.router_not_after, ends);
}

/// `notAfter` of a certificate, Unix seconds.
fn hub_end(c: &X509) -> u64 {
    let epoch = openssl::asn1::Asn1Time::from_unix(0).unwrap();
    let d = epoch.diff(c.not_after()).unwrap();
    (i64::from(d.days) * 86_400 + i64::from(d.secs)) as u64
}

// Tests [@ANCHOR: hams_net_hub_issue_admit]
#[test]
fn admitting_a_callsign_that_already_has_a_60_renews_the_certificate_on_the_same_prefix() {
    let s = scratch("readmit");
    let d = &s.0;
    make_hub(d, "K6BP", "5");
    make_router(d, "router");
    let args = |now: &'static str| {
        [
            "admit",
            "--hub-key",
            "K6BP.key",
            "--hub-cert",
            "K6BP.pem",
            "--csr",
            "router.csr",
            "--call",
            "KJ6NEW",
            "--block",
            BLOCK,
            "--grants",
            "grants",
            "--out",
            "router.pem",
            "--now",
            now,
        ]
    };
    let first = tool(d, &args("1800000000")).unwrap();
    assert!(first.contains("2001:db8:ab00:4000::/60"), "{first}");
    let grants = std::fs::read(d.join("grants")).unwrap();
    let again = tool(d, &args("1807000000")).unwrap();
    assert!(again.contains("2001:db8:ab00:4000::/60"), "{again}");
    assert_eq!(
        std::fs::read(d.join("grants")).unwrap(),
        grants,
        "no second /60"
    );
    let router = pem(d, "router.pem");
    assert_eq!(hub_end(&router), 1_807_000_000 + 90 * 86_400);
}

// Tests [@ANCHOR: hams_net_hub_issue_revoke]
// Tests [@ANCHOR: hams_net_hub_issue_main]
// Tests [@ANCHOR: hams_net_hub_issue_publish_step]
// Tests [@ANCHOR: hams_net_hub_cert_sign_revoked_head]
// Tests [@ANCHOR: hams_net_hub_grants_publish]
#[test]
fn revoking_a_router_certificate_publishes_it_on_the_hub_revoked_channel_and_the_router_refuses_it()
{
    use std::io::{Read, Write};
    let s = scratch("revoke");
    let d = &s.0;
    make_hub(d, "K6BP", "5");
    make_router(d, "router");
    tool(
        d,
        &[
            "admit",
            "--hub-key",
            "K6BP.key",
            "--hub-cert",
            "K6BP.pem",
            "--csr",
            "router.csr",
            "--call",
            "KJ6NEW",
            "--block",
            BLOCK,
            "--grants",
            "grants",
            "--out",
            "router.pem",
            "--now",
            &NOW.to_string(),
        ],
    )
    .unwrap();
    let (router, hub, root) = (pem(d, "router.pem"), pem(d, "K6BP.pem"), pem(d, "root.pem"));
    let facts = read_hub_issued(
        &router,
        &hub,
        &[],
        &root,
        Prefix::parse("2001:db8:ab00:4000::/60").unwrap(),
    )
    .unwrap();
    // no internet: a one-shot local server answers 404 to the head request and 201 to the post
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let server = std::thread::spawn(move || {
        let mut seen = vec![];
        for status in ["404 Not Found", "201 Created"] {
            let (mut c, _) = l.accept().unwrap();
            let mut buf = vec![0u8; 65536];
            let mut n = 0;
            loop {
                n += c.read(&mut buf[n..]).unwrap();
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                if let Some(at) = text.find("\r\n\r\n") {
                    let want: usize = text
                        .lines()
                        .find_map(|l| l.strip_prefix("Content-Length: "))
                        .unwrap()
                        .parse()
                        .unwrap();
                    if n >= at + 4 + want {
                        break;
                    }
                }
            }
            seen.push(String::from_utf8_lossy(&buf[..n]).to_string());
            c.write_all(format!("HTTP/1.0 {status}\r\n\r\nok\n").as_bytes())
                .unwrap();
        }
        seen
    });
    // the member certificate chain and key that sign the channel: the hub's own here
    let key8 = d.join("K6BP.key");
    let out = tool(
        d,
        &[
            "revoke",
            "--revoked",
            "revoked",
            "--serial",
            &facts.router_serial,
            "--hub",
            "K6BP",
            "--key",
            key8.to_str().unwrap(),
            "--chain",
            "K6BP.pem",
            "--server",
            &addr,
        ],
    )
    .unwrap();
    assert!(out.contains("published seq 1"), "{out}");
    let seen = server.join().unwrap();
    let id: String = hams_net_bcast::channel_id("K6BP", "hamlink-hub-revoked")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert!(
        seen[0].starts_with(&format!("GET /bcast/{id}/head")),
        "{}",
        seen[0]
    );
    assert!(
        seen[1].starts_with(&format!("POST /bcast/{id} ")),
        "{}",
        seen[1]
    );
    let held = parse_hub_revoked(&std::fs::read(d.join("revoked")).unwrap()).unwrap();
    assert_eq!(held, BTreeSet::from([facts.router_serial.clone()]));
    let list = parse_hub_list(HUBS.as_bytes()).unwrap();
    let grants = held_grants(d, "K6BP");
    assert_eq!(
        accept_hub_issued(
            &context_for("K6BP", &list, &grants, Some(&held), NOW),
            &facts
        ),
        Err(Refusal::RouterRevoked)
    );
    // revoking twice is refused: the file is not changed
    assert!(tool(
        d,
        &[
            "revoke",
            "--revoked",
            "revoked",
            "--serial",
            &facts.router_serial
        ]
    )
    .unwrap_err()
    .contains("already"));
}

// Tests [@ANCHOR: hams_net_hub_issue_router_cert]
#[test]
fn the_issuing_function_refuses_an_operator_that_is_no_callsign_and_a_key_that_is_not_the_hubs() {
    let s = scratch("refuse_direct");
    let d = &s.0;
    make_hub(d, "K6BP", "5");
    make_router(d, "router");
    let hub_cert = pem(d, "K6BP.pem");
    let hub_key = PKey::private_key_from_pem(&std::fs::read(d.join("K6BP.key")).unwrap()).unwrap();
    let router_pub =
        PKey::public_key_from_pem(&std::fs::read(d.join("router.pub")).unwrap()).unwrap();
    let e = issue_router_cert(&hub_cert, &hub_key, &router_pub, "not a call!", NOW).unwrap_err();
    assert!(e.contains("not a callsign"), "{e}");
    // a private key that is not the hub certificate's own
    let other = PKey::from_ec_key(
        EcKey::generate(&EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap()).unwrap(),
    )
    .unwrap();
    let e = issue_router_cert(&hub_cert, &other, &router_pub, "W1AW", NOW).unwrap_err();
    assert!(e.contains("not the key of the hub certificate"), "{e}");
    // and the right key issues
    for _ in 0..2 {
        let r = issue_router_cert(&hub_cert, &hub_key, &router_pub, "W1AW", NOW);
        assert!(r.is_ok(), "a second issue in one process: {:?}", r.err());
    }
}

#[test]
fn two_scratch_directories_of_one_name_are_different() {
    let (a, b) = (scratch("same"), scratch("same"));
    assert_ne!(a.0, b.0);
}
