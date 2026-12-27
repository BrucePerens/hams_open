//! The built module inside a real nginx, over loopback. `NGINX_BIN` is an nginx built from the same source as the module;
//! run `cargo build --features module` first, so the shared object exists.
#![allow(clippy::expect_used, clippy::panic)]

#[path = "../../ham_quac/tests/common/testkit.rs"]
#[allow(dead_code)]
mod testkit;

use ham_quac::peer::{Client, Event};
use ham_quac::udp;
use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

struct Nginx {
    bin: String,
    dir: PathBuf,
}

impl Nginx {
    fn run(&self, more: &[&str]) -> bool {
        Command::new(&self.bin)
            .arg("-p")
            .arg(&self.dir)
            .args(["-c", "nginx.conf", "-e", "error.log"])
            .args(more)
            .status()
            .expect("NGINX_BIN runs")
            .success()
    }
}

impl Drop for Nginx {
    fn drop(&mut self) {
        self.run(&["-s", "stop"]);
    }
}

fn module() -> PathBuf {
    let exe = std::env::current_exe().expect("exe");
    let so = exe.parent().and_then(Path::parent).expect("target dir");
    so.join("libham_quac_nginx.so")
}

fn get(pki: &testkit::Pki, at: &str, path: &str) -> String {
    let now = udp::unix_now();
    let id = pki.issue("K1ABC", 2, now - 1000, now + 1000, None);
    let mut client = Client::new(id, pki.trust());
    let mine = UdpSocket::bind("127.0.0.1:0").expect("bind");
    mine.set_read_timeout(Some(Duration::from_secs(2)))
        .expect("timeout");
    let request = format!("GET {path} HTTP/1.1\r\n\r\n");
    // the thread that owns the port starts a moment after nginx does, so say hello again
    for _ in 0..10 {
        let (mut pending, packets) = client.open("w1xyz.ham", request.as_bytes(), udp::unix_now());
        udp::transmit(&mine, at.parse().expect("address"), &packets);
        let mut conn = None;
        let mut buf = [0u8; 2048];
        while let Ok((n, from)) = mine.recv_from(&mut buf) {
            match conn.as_mut() {
                None => {
                    if let Event::Established(c) =
                        client.on_packet(&mut pending, &buf[..n], udp::unix_now())
                    {
                        conn = Some(c);
                    }
                }
                Some(c) => {
                    let back = c.on_data(udp::id_of(from), &buf[..n]).expect("data");
                    udp::transmit(&mine, from, &back);
                }
            }
            if let Some(page) = conn.as_ref().and_then(|c| c.response(0)) {
                return String::from_utf8_lossy(page).into_owned();
            }
        }
    }
    panic!("no answer");
}

// Tests [@ANCHOR: quac_nginx_directive]
// Tests [@ANCHOR: quac_nginx_start]
// Tests [@ANCHOR: quac_nginx_words]
// Tests [@ANCHOR: quac_nginx_read]
// Tests [@ANCHOR: quac_nginx_serve]
#[test]
fn a_quac_client_gets_the_page_nginx_serves_also_after_a_reload() {
    let bin = std::env::var("NGINX_BIN").expect("set NGINX_BIN");
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("quac-nginx-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("html")).expect("dir");
    std::fs::write(dir.join("html/index.html"), "<p>hello</p>").expect("page");

    let pki = testkit::Pki::new();
    let now = udp::unix_now();
    let server = pki.issue("W1XYZ", 3, now - 1000, now + 1000, None);
    use p256::pkcs8::EncodePrivateKey;
    let key = server.key.to_pkcs8_der().expect("key");
    let key = openssl::pkey::PKey::private_key_from_der(key.as_bytes()).expect("key");
    let mut chain = Vec::new();
    for der in &server.chain {
        let cert = openssl::x509::X509::from_der(der).expect("cert");
        chain.extend(cert.to_pem().expect("pem"));
    }
    std::fs::write(dir.join("cert.pem"), chain).expect("cert");
    std::fs::write(
        dir.join("key.pem"),
        key.private_key_to_pem_pkcs8().expect("pem"),
    )
    .expect("key");
    std::fs::write(dir.join("ca.pem"), pki.root.to_pem().expect("pem")).expect("ca");

    let free = || {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        l.local_addr().expect("address").to_string()
    };
    let (http, quac) = (free(), free());
    // relative file names are taken from the directory of the configuration
    let conf = format!(
        "load_module {so};\npid nginx.pid;\nevents {{}}\nhttp {{\n  access_log off;\n  \
         quac_serve {quac} w1xyz.ham cert.pem key.pem ca.pem {http};\n  \
         server {{ listen {http}; root html; default_type text/html; }}\n}}\n",
        so = module().display()
    );
    std::fs::write(dir.join("nginx.conf"), conf).expect("conf");
    let nginx = Nginx { bin, dir };
    assert!(nginx.run(&[]), "nginx starts");

    let page = get(&pki, &quac, "/");
    assert!(page.starts_with("HTTP/1.1 200\r\ncontent-type: text/html"));
    assert!(page.ends_with("\r\n\r\n<p>hello</p>"));

    assert!(nginx.run(&["-s", "reload"]), "nginx reloads");
    std::thread::sleep(Duration::from_secs(2));
    assert!(get(&pki, &quac, "/none").starts_with("HTTP/1.1 404"));

    let log = std::fs::read_to_string(nginx.dir.join("error.log")).expect("log");
    assert!(!log.contains("exited on signal"), "{log}");
}
