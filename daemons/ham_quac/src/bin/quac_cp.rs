//! `quac_cp`: copy files like `scp` over QUAC (HAM-0029 section 18), and serve them. This is the only part of the crate that opens a
//! socket. Everything that goes over QUAC is readable by anyone who hears it.

use ham_quac::files::{hex, FileGrant, FileService};
use ham_quac::peer::{Client, Identity, Server};
use ham_quac::recovery::Addr;
use ham_quac::transfer::{put_headers, Port, Remote};
use ham_quac::trust::Trust;
use std::collections::hash_map::{DefaultHasher, HashMap};
use std::hash::{Hash, Hasher};
use std::io::{Seek, SeekFrom, Write};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const USAGE: &str = "usage:
  quac_cp OPTIONS SOURCE TARGET          one of them is NAME:/PATH on a server
  quac_cp OPTIONS ls NAME:/DIR/
  quac_cp OPTIONS rm NAME:/PATH
  quac_cp OPTIONS serve NAME --root DIR --allow CALL:/PREFIX/:ro|rw ... [--listen ADDR] [--max BYTES]
options:
  --cert FILE  your certificate chain (PEM)     --key FILE  its private key (PEM)
  --ca FILE    the pinned authorities (PEM)     --crl FILE  a revocation list (PEM)
  --peer CALL  the callsign the server must have (not for serve)
  --addr HOST:PORT  where the server is (default NAME:8443)
  --bps N      the speed of the link in bits per second (default 9600)";

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

#[derive(Default)]
struct Options {
    one: HashMap<String, String>,
    allow: Vec<String>,
    rest: Vec<String>,
}

impl Options {
    // [@ANCHOR: quac_cp_options_parse]
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
        let mut o = Options::default();
        while let Some(a) = args.next() {
            match a.strip_prefix("--") {
                Some(name) => {
                    let value = args.next().ok_or_else(|| format!("{a} needs a value"))?;
                    match name {
                        "allow" => o.allow.push(value),
                        "cert" | "key" | "ca" | "crl" | "peer" | "addr" | "bps" | "root"
                        | "listen" | "max" => {
                            o.one.insert(name.into(), value);
                        }
                        _ => return Err(format!("unknown option {a}")),
                    }
                }
                None => o.rest.push(a),
            }
        }
        Ok(o)
    }

    fn need(&self, name: &str) -> Result<&str, String> {
        self.one
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| format!("--{name} is needed"))
    }

    // [@ANCHOR: quac_cp_options_number]
    fn number(&self, name: &str, or: u64) -> Result<u64, String> {
        match self.one.get(name) {
            Some(v) => v.parse().map_err(|_| format!("--{name}: not a number")),
            None => Ok(or),
        }
    }
}

// [@ANCHOR: quac_cp_identity]
fn identity(o: &Options) -> Result<(Identity, Trust), String> {
    let ssl = |e: openssl::error::ErrorStack| e.to_string();
    let mut trust = Trust::new(&read(o.need("ca")?)?, b"")?;
    if let Some(crl) = o.one.get("crl") {
        if !trust.add_crl_pem(&read(crl)?) {
            return Err("the revocation list is not signed by these authorities".into());
        }
    }
    let chain = openssl::x509::X509::stack_from_pem(&read(o.need("cert")?)?)
        .map_err(ssl)?
        .iter()
        .map(|c| c.to_der())
        .collect::<Result<Vec<_>, _>>()
        .map_err(ssl)?;
    let scalar = openssl::pkey::PKey::private_key_from_pem(&read(o.need("key")?)?)
        .and_then(|k| k.ec_key())
        .and_then(|k| k.private_key().to_vec_padded(32))
        .map_err(ssl)?;
    let key = p256::ecdsa::SigningKey::from_slice(&scalar).map_err(|_| "not a P-256 key")?;
    let callsign = trust
        .verify(&chain, unix_now())
        .map_err(|e| format!("your certificate: {e:?}"))?
        .callsign;
    Ok((
        Identity {
            callsign,
            chain,
            key,
        },
        trust,
    ))
}

struct Udp {
    socket: UdpSocket,
    server: SocketAddr,
    started: Instant,
}

// [@ANCHOR: quac_cp_id_of]
fn id_of(a: SocketAddr) -> Addr {
    let mut h = DefaultHasher::new();
    a.hash(&mut h);
    h.finish()
}

// [@ANCHOR: quac_cp_receive]
fn receive(socket: &UdpSocket, wait_ms: u64) -> Option<(SocketAddr, Vec<u8>)> {
    let wait = Duration::from_millis(wait_ms.max(1));
    if socket.set_read_timeout(Some(wait)).is_err() {
        return None;
    }
    let mut buf = [0u8; 2048];
    socket
        .recv_from(&mut buf)
        .ok()
        .map(|(n, from)| (from, buf[..n].to_vec()))
}

// [@ANCHOR: quac_cp_transmit]
fn transmit(socket: &UdpSocket, to: SocketAddr, packets: &[Vec<u8>]) {
    for p in packets {
        // a packet that does not leave is a lost packet, which the protocol recovers
        if let Err(e) = socket.send_to(p, to) {
            eprintln!("quac_cp: send: {e}");
        }
    }
}

impl Port for Udp {
    fn send(&mut self, packets: Vec<Vec<u8>>) {
        transmit(&self.socket, self.server, &packets);
    }

    fn recv(&mut self, wait_ms: u64) -> Option<(Addr, Vec<u8>)> {
        receive(&self.socket, wait_ms).map(|(from, p)| (id_of(from), p))
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn unix(&self) -> u64 {
        unix_now()
    }
}

// [@ANCHOR: quac_cp_remote]
/// `NAME:/PATH`, when the argument is one.
fn remote(arg: &str) -> Option<(&str, &str)> {
    arg.split_once(":/")
        .map(|(name, _)| (name, &arg[name.len() + 1..]))
}

// [@ANCHOR: quac_cp_copy]
fn client_command(o: &Options) -> Result<(), String> {
    let (command, source, target) = match o.rest.as_slice() {
        [c, r] if c == "ls" || c == "rm" => (c.as_str(), r.as_str(), ""),
        [s, t] => ("cp", s.as_str(), t.as_str()),
        _ => return Err(USAGE.into()),
    };
    let up = command == "cp" && remote(source).is_none();
    let (name, path) = remote(if up { target } else { source }).ok_or(USAGE)?;
    let at = o.one.get("addr").cloned().unwrap_or(format!("{name}:8443"));
    let server = at
        .to_socket_addrs()
        .map_err(|e| format!("{at}: {e}"))?
        .next()
        .ok_or_else(|| format!("{at}: no address"))?;
    let local = if server.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let mut port = Udp {
        socket: UdpSocket::bind(local).map_err(|e| e.to_string())?,
        server,
        started: Instant::now(),
    };
    let (id, trust) = identity(o)?;
    let mut client = Client::new(id, trust);
    client.link_bps = u32::try_from(o.number("bps", 9600)?).map_err(|_| "--bps: too large")?;
    let data = if up { read(source)? } else { Vec::new() };
    let headers = if up { put_headers(&data) } else { Vec::new() };
    let mut r = Remote::connect(
        &mut client,
        &mut port,
        name,
        o.need("peer")?,
        path,
        &headers,
    )?;
    if up {
        return r.put(path, &data);
    }
    match command {
        "ls" => {
            print!("{}", r.list(path)?);
            Ok(())
        }
        "rm" => r.delete(path),
        _ => download(&mut r, path, target),
    }
}

// [@ANCHOR: quac_cp_download]
/// Fetch into `target`, keeping what has arrived in `target.quac-part-HASH` until the whole file has been checked.
fn download<P: Port>(r: &mut Remote<P>, path: &str, target: &str) -> Result<(), String> {
    let part = |hash: &str| format!("{target}.quac-part-{}", &hash[..hash.len().min(16)]);
    let (mut kept, mut failed) = (None, None);
    let data = r.get(
        path,
        &mut |hash| std::fs::read(part(hash)).unwrap_or_default(),
        &mut |hash, at, bytes| {
            let name = part(hash);
            let write = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&name)
                .and_then(|mut f| {
                    f.set_len(at as u64)?;
                    f.seek(SeekFrom::Start(at as u64))?;
                    f.write_all(bytes)
                });
            if let Err(e) = write {
                failed = Some(format!("{name}: {e}"));
            }
            kept = Some(name);
        },
    );
    if let Some(e) = failed {
        eprintln!("quac_cp: the part cannot be kept: {e}");
    }
    let data = data?;
    std::fs::write(target, &data).map_err(|e| format!("{target}: {e}"))?;
    if let Some(name) = kept {
        std::fs::remove_file(&name).map_err(|e| format!("{name}: {e}"))?;
    }
    println!("{target}: {} bytes, {}", data.len(), sha(&data));
    Ok(())
}

fn sha(data: &[u8]) -> String {
    hex(&ham_quac::crypto::sha256(data))
}

// [@ANCHOR: quac_cp_grant]
/// `CALL:/PREFIX/:ro` or `:rw`.
fn grant(text: &str) -> Result<(String, FileGrant), String> {
    let bad = || format!("--allow {text}: not CALL:/PREFIX/:ro or :rw");
    let (call, rest) = text.split_once(':').ok_or_else(bad)?;
    let (prefix, mode) = rest.rsplit_once(':').ok_or_else(bad)?;
    if !prefix.starts_with('/') || !prefix.ends_with('/') || !matches!(mode, "ro" | "rw") {
        return Err(bad());
    }
    Ok((
        call.to_ascii_uppercase(),
        FileGrant {
            prefix: prefix.into(),
            write: mode == "rw",
        },
    ))
}

// [@ANCHOR: quac_cp_serve]
fn serve(o: &Options, name: &str) -> Result<(), String> {
    let mut files = FileService::new(o.need("root")?);
    files.max_size = o.number("max", files.max_size)?;
    for a in &o.allow {
        let (call, g) = grant(a)?;
        files.allow(&call, g);
    }
    let (id, trust) = identity(o)?;
    let mut server = Server::new(id, trust, &[name], unix_now(), |_| {
        b"HTTP/1.1 404\r\n\r\n".to_vec()
    });
    server.set_file_service(files);
    server.link_bps = u32::try_from(o.number("bps", 9600)?).map_err(|_| "--bps: too large")?;
    let listen = o.one.get("listen").map_or("0.0.0.0:8443", String::as_str);
    let socket = UdpSocket::bind(listen).map_err(|e| format!("{listen}: {e}"))?;
    let started = Instant::now();
    let now_ms = move || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    // only addresses that were answered are remembered
    let mut addresses: HashMap<Addr, SocketAddr> = HashMap::new();
    loop {
        let wait = server
            .deadline()
            .map_or(1000, |d| d.saturating_sub(now_ms()).clamp(200, 1000));
        match receive(&socket, wait) {
            Some((from, packet)) => {
                server.carrier();
                let (to, out) = server.handle_routed(id_of(from), &packet, unix_now());
                if !out.is_empty() {
                    if to == id_of(from) {
                        addresses.insert(to, from);
                    }
                    if let Some(a) = addresses.get(&to) {
                        transmit(&socket, *a, &out);
                    }
                }
            }
            None => {
                for (to, out) in server.poll(now_ms()) {
                    if let Some(a) = addresses.get(&to) {
                        transmit(&socket, *a, &out);
                    }
                }
            }
        }
    }
}

// [@ANCHOR: quac_cp_run]
fn run() -> Result<(), String> {
    let o = Options::parse(std::env::args().skip(1))?;
    match o.rest.as_slice() {
        [c, name] if c == "serve" => serve(&o, name),
        _ => client_command(&o),
    }
}

// [@ANCHOR: quac_cp_main]
fn main() {
    if let Err(e) = run() {
        eprintln!("quac_cp: {e}");
        std::process::exit(1);
    }
}

/// Test certificates, shared with the tests of the library.
#[cfg(test)]
#[path = "../../tests/common/testkit.rs"]
#[allow(clippy::expect_used, dead_code)]
mod testkit;

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::testkit;
    use super::*;
    use std::collections::VecDeque;

    /// A server in memory, with no loss.
    struct Memory {
        server: Server,
        down: VecDeque<Vec<u8>>,
        now: u64,
    }

    impl Port for Memory {
        fn send(&mut self, packets: Vec<Vec<u8>>) {
            for p in packets {
                self.down.extend(self.server.handle(1, &p, unix_now()));
            }
        }
        fn recv(&mut self, wait_ms: u64) -> Option<(Addr, Vec<u8>)> {
            if self.down.is_empty() {
                self.now += wait_ms;
                for (_, flight) in self.server.poll(self.now) {
                    self.down.extend(flight);
                }
            }
            self.down.pop_front().map(|p| (2, p))
        }
        fn now_ms(&self) -> u64 {
            self.now
        }
        fn unix(&self) -> u64 {
            unix_now()
        }
    }

    fn options(text: &[&str]) -> Options {
        Options::parse(text.iter().map(|s| (*s).to_string())).expect("options")
    }

    // Tests [@ANCHOR: quac_cp_remote]
    // Tests [@ANCHOR: quac_cp_grant]
    #[test]
    fn remote_names_and_grants_are_read_as_written() {
        assert_eq!(remote("w1xyz.ham:/a/b"), Some(("w1xyz.ham", "/a/b")));
        assert_eq!(remote("./a:b"), None);
        let (call, g) = grant("k1abc:/in/:rw").expect("grant");
        assert_eq!(
            (call.as_str(), g.prefix.as_str(), g.write),
            ("K1ABC", "/in/", true)
        );
        assert!(grant("K1ABC:/in:rw").is_err());
        assert!(grant("K1ABC:/:x").is_err());
    }

    // Tests [@ANCHOR: quac_cp_copy]
    // Tests [@ANCHOR: quac_cp_serve]
    // Tests [@ANCHOR: quac_cp_options_parse]
    // Tests [@ANCHOR: quac_cp_options_number]
    // Tests [@ANCHOR: quac_cp_run]
    // Tests [@ANCHOR: quac_cp_main]
    #[test]
    fn a_command_without_what_it_needs_stops_before_any_socket() {
        let e = client_command(&options(&["ls"])).expect_err("usage");
        assert!(e.starts_with("usage"));
        let e = serve(&options(&[]), "w1xyz.ham").expect_err("root");
        assert_eq!(e, "--root is needed");
    }

    // Tests [@ANCHOR: quac_cp_identity]
    // Tests [@ANCHOR: quac_cp_download]
    // Tests [@ANCHOR: quac_cp_id_of]
    // Tests [@ANCHOR: quac_cp_receive]
    // Tests [@ANCHOR: quac_cp_transmit]
    #[test]
    fn pem_files_give_an_identity_and_a_fetch_leaves_the_file_and_no_part() {
        use openssl::{bn, ec, nid::Nid, x509::X509};
        let pki = testkit::Pki::new();
        let now = unix_now();
        let cid = pki.issue("K1ABC", 2, now - 1000, now + 1000, None);
        let sid = pki.issue("W1XYZ", 3, now - 1000, now + 1000, None);
        let scratch = tempfile::tempdir().expect("dir");
        let dir = scratch.path();
        std::fs::create_dir_all(dir.join("root")).expect("dir");
        let at = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let cert = X509::from_der(&cid.chain[0]).expect("der");
        let group = ec::EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).expect("group");
        let mut ctx = bn::BigNumContext::new().expect("ctx");
        let scalar = bn::BigNum::from_slice(&cid.key.to_bytes()).expect("scalar");
        let mut public = ec::EcPoint::new(&group).expect("point");
        public
            .mul_generator2(&group, &scalar, &mut ctx)
            .expect("public");
        let key = ec::EcKey::from_private_components(&group, &scalar, &public).expect("key");
        std::fs::write(at("cert"), cert.to_pem().expect("pem")).expect("write");
        std::fs::write(at("key"), key.private_key_to_pem().expect("pem")).expect("write");
        std::fs::write(at("ca"), pki.root.to_pem().expect("pem")).expect("write");
        let o = options(&[
            "--cert",
            &at("cert"),
            "--key",
            &at("key"),
            "--ca",
            &at("ca"),
        ]);
        let (id, trust) = identity(&o).expect("identity");
        assert_eq!(id.callsign, "K1ABC");

        std::fs::write(at("root/a"), vec![7u8; 30_000]).expect("write");
        let mut server = Server::new(sid, pki.trust(), &["w1xyz.ham"], now, |_| Vec::new());
        let mut files = FileService::new(dir.join("root"));
        let (call, g) = grant("K1ABC:/:ro").expect("grant");
        files.allow(&call, g);
        server.set_file_service(files);
        let mut port = Memory {
            server,
            down: VecDeque::new(),
            now: 0,
        };
        let mut client = Client::new(id, trust);
        let mut r = Remote::connect(&mut client, &mut port, "w1xyz.ham", "W1XYZ", "/a", &[])
            .expect("connect");
        download(&mut r, "/a", &at("copy")).expect("fetch");
        assert_eq!(std::fs::read(at("copy")).expect("copy"), vec![7u8; 30_000]);
        let left = std::fs::read_dir(dir).expect("dir").flatten();
        assert!(!left
            .into_iter()
            .any(|e| e.file_name().to_string_lossy().contains("part")));
    }
}
