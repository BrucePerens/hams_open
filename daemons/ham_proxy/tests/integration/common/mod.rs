#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]
//! Test certificates that carry (or lack) the callsign and the ham policy of HAM-0008 section 9, made with the openssl tool.
use std::path::{Path, PathBuf};
use std::process::Command;

pub const STATION: &str = "1.3.6.1.4.1.66926.2.1";
pub const LICENSED: &str = "1.3.6.1.4.1.66926.2.2";
pub const LISTENER: &str = "1.3.6.1.4.1.66926.2.3";

pub fn run(cmd: &mut Command) {
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A test certificate authority: (certificate, key).
pub fn make_ca(d: &Path) -> (PathBuf, PathBuf) {
    let (c, k) = (d.join("ca.pem"), d.join("ca.key"));
    run(Command::new("openssl")
        .args([
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
        ])
        .args(["-subj", "/CN=test ham ca"])
        .arg("-keyout")
        .arg(&k)
        .arg("-out")
        .arg(&c));
    (c, k)
}

/// A test certificate authority whose extended key usage is serverAuth only, as the relay operating CA's is: (certificate, key).
pub fn make_server_only_ca(d: &Path) -> (PathBuf, PathBuf) {
    let (c, k) = (d.join("ca.pem"), d.join("ca.key"));
    run(Command::new("openssl")
        .args([
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
        ])
        .args(["-subj", "/CN=server only ca"])
        .args(["-addext", "extendedKeyUsage=serverAuth"])
        .arg("-keyout")
        .arg(&k)
        .arg("-out")
        .arg(&c));
    (c, k)
}

/// A leaf signed by `ca` for `localhost` with the given policy and callsign (either may be absent); usage serverAuth and clientAuth.
pub fn make_leaf(
    d: &Path,
    ca: &(PathBuf, PathBuf),
    name: &str,
    policy: Option<&str>,
    callsign: Option<&str>,
) -> (PathBuf, PathBuf) {
    make_leaf_eku(d, ca, name, policy, callsign, "serverAuth,clientAuth")
}

/// [`make_leaf`] with the given extendedKeyUsage list (for example `serverAuth` as the relay issues, `clientAuth` as a member identity has).
pub fn make_leaf_eku(
    d: &Path,
    ca: &(PathBuf, PathBuf),
    name: &str,
    policy: Option<&str>,
    callsign: Option<&str>,
    eku: &str,
) -> (PathBuf, PathBuf) {
    make_leaf_window(d, ca, name, policy, callsign, eku, None)
}

/// [`make_leaf_eku`] with a validity window `(not_before, not_after)` as `YYYYMMDDHHMMSSZ` (default: now for two days); a window in the past
/// makes an expired certificate.
pub fn make_leaf_window(
    d: &Path,
    ca: &(PathBuf, PathBuf),
    name: &str,
    policy: Option<&str>,
    callsign: Option<&str>,
    eku: &str,
    window: Option<(&str, &str)>,
) -> (PathBuf, PathBuf) {
    let (c, k, r) = (
        d.join(format!("{name}.pem")),
        d.join(format!("{name}.key")),
        d.join(format!("{name}.csr")),
    );
    // `openssl req -subj` drops an attribute it has no name for, so the callsign OID is named in a config file.
    let cf = d.join(format!("{name}.cnf"));
    let call_line = callsign
        .map(|cs| format!("callsign={cs}\n"))
        .unwrap_or_default();
    std::fs::write(
        &cf,
        format!(
            "oid_section=oids\n[oids]\ncallsign=1.3.6.1.4.1.66926.1.1\n[req]\ndistinguished_name=dn\nprompt=no\n[dn]\n{call_line}CN=localhost\n"
        ),
    )
    .unwrap();
    run(Command::new("openssl")
        .args(["req", "-new", "-newkey", "rsa:2048", "-nodes"])
        .arg("-config")
        .arg(&cf)
        .arg("-keyout")
        .arg(&k)
        .arg("-out")
        .arg(&r));
    let mut ext = format!("subjectAltName=DNS:localhost\nextendedKeyUsage={eku}\n");
    if let Some(p) = policy {
        ext.push_str(&format!("certificatePolicies={p}\n"));
    }
    let ef = d.join(format!("{name}.ext"));
    std::fs::write(&ef, ext).unwrap();
    let mut sign = Command::new("openssl");
    sign.args(["x509", "-req", "-CAcreateserial"]);
    match window {
        Some((from, to)) => sign.args(["-not_before", from, "-not_after", to]),
        None => sign.args(["-days", "2"]),
    };
    run(sign
        .arg("-in")
        .arg(&r)
        .arg("-CA")
        .arg(&ca.0)
        .arg("-CAkey")
        .arg(&ca.1)
        .arg("-extfile")
        .arg(&ef)
        .arg("-out")
        .arg(&c));
    (c, k)
}

/// A self-signed station certificate for `localhost` with callsign `call` (usable as its own trust anchor): (certificate, key).
pub fn station_cert(dir: &Path, name: &str, call: &str) -> (PathBuf, PathBuf) {
    let (c, k) = (
        dir.join(format!("{name}.pem")),
        dir.join(format!("{name}.key")),
    );
    let cf = dir.join(format!("{name}.cnf"));
    std::fs::write(
        &cf,
        format!(
            "oid_section=oids\n[oids]\ncallsign=1.3.6.1.4.1.66926.1.1\n[req]\ndistinguished_name=dn\nprompt=no\nx509_extensions=ext\n[dn]\ncallsign={call}\nCN=localhost\n[ext]\nsubjectAltName=DNS:localhost\ncertificatePolicies={STATION}\n"
        ),
    )
    .unwrap();
    run(Command::new("openssl")
        .args([
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
        ])
        .arg("-config")
        .arg(&cf)
        .arg("-keyout")
        .arg(&k)
        .arg("-out")
        .arg(&c));
    (c, k)
}

/// As [`station_cert`] but as the relay operating CA issues a station certificate: no subjectAltName, and a CN that is not a host
/// name. Peers on the RF leg are identified by callsign, not by address.
pub fn station_cert_without_san(dir: &Path, name: &str, call: &str) -> (PathBuf, PathBuf) {
    let (c, k) = (
        dir.join(format!("{name}.pem")),
        dir.join(format!("{name}.key")),
    );
    let cf = dir.join(format!("{name}.cnf"));
    std::fs::write(
        &cf,
        format!(
            "oid_section=oids\n[oids]\ncallsign=1.3.6.1.4.1.66926.1.1\n[req]\ndistinguished_name=dn\nprompt=no\nx509_extensions=ext\n[dn]\ncallsign={call}\nCN={call} station\n[ext]\ncertificatePolicies={STATION}\n"
        ),
    )
    .unwrap();
    run(Command::new("openssl")
        .args([
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
        ])
        .arg("-config")
        .arg(&cf)
        .arg("-keyout")
        .arg(&k)
        .arg("-out")
        .arg(&c));
    (c, k)
}

/// A spawned `ham_proxy` binary that is killed and reaped when dropped, also when the test panics (a failed assert used to leave it running).
pub struct Killed(pub std::process::Child);
impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
