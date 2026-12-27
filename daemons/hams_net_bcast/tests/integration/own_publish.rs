// SPDX-License-Identifier: AGPL-3.0-or-later
//! A hub's `hams_node_linkstate` publishes its own routing file (HAM-0024 sections 3 and 6).

use crate::certs::{make_leaf, make_root, scratch};
use hams_net_bcast::flood::{encode_frame, route_channel, Wire};
use hams_net_bcast::linkconf::parse;
use hams_net_bcast::routing::LinkKind;
use hams_net_bcast::{decode, sha256, Message};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BASE: &str = "me K6BP\nhubs /h\nroots /r\ncrls /c\ncerts /x\nissuer_keys /i\nneighbour K7XYZ 192.0.2.1 wg0\n";

// Tests [@ANCHOR: hams_net_linkconf_parse]
// Tests [@ANCHOR: hams_net_linkconf_own]
#[test]
fn the_publishing_settings_are_read_and_checked() {
    let c = parse(&format!(
        "{BASE}block 2001:db8:100::/56\nkey /k\nchain /chain\nlink k7xyz tunnel\n"
    ))
    .unwrap();
    let p = c.own.unwrap();
    assert_eq!(p.links, vec![("K7XYZ".to_string(), LinkKind::Tunnel, 100)]);
    assert!(parse(BASE).unwrap().own.is_none());
    let c = parse(&format!(
        "{BASE}block 2001:db8:100::/56\nkey /k\nchain /chain\nlink K7XYZ rf\n"
    ))
    .unwrap();
    assert_eq!(c.own.unwrap().links[0].2, 10);
    for bad in [
        "key /k\n",
        "block 2001:db8:100::/56\nchain /c\n",
        "block nonsense\nkey /k\nchain /c\n",
        "block 2001:db8:100::/56\nkey /k\nchain /c\nlink W1AW rf\n",
        "block 2001:db8:100::/56\nkey /k\nchain /c\nlink K7XYZ wire\n",
        "block 2001:db8:100::/56\nkey /k\nchain /c\nlink K7XYZ rf x\n",
    ] {
        assert!(parse(&format!("{BASE}{bad}")).is_err(), "{bad}");
    }
}

struct Stop(Child);
impl Drop for Stop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn head(port: u16) -> Option<Message> {
    let id: String = route_channel("K6BP")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut c = TcpStream::connect(("127.0.0.1", port)).ok()?;
    write!(c, "GET /bcast/{id}/head HTTP/1.0\r\n\r\n").ok()?;
    let mut r = Vec::new();
    c.read_to_end(&mut r).ok()?;
    let at = r.windows(4).position(|w| w == b"\r\n\r\n")?;
    r.starts_with(b"HTTP/1.0 200")
        .then(|| decode(&r[at + 4..]))?
}

fn wait_for(port: u16, file: &str) -> Message {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        match head(port) {
            Some(m) if m.file_sha256 == sha256(file.as_bytes()) => return m,
            m => assert!(
                Instant::now() < end,
                "{file:?} not published, head {:?}",
                m.map(|m| m.seq)
            ),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

// Tests [@ANCHOR: hams_net_own_publish]
// Tests [@ANCHOR: hams_net_own_publish_step]
// Tests [@ANCHOR: hams_net_own_publish_sign]
// Tests [@ANCHOR: hams_net_routing_sign_route_head]
// Tests [@ANCHOR: hams_net_daemon_live_links]
// Tests [@ANCHOR: hams_node_linkstate_run]
// Tests [@ANCHOR: hams_node_linkstate_unix_now]
#[test]
fn the_node_publishes_its_routing_file_and_again_when_a_neighbour_is_heard() {
    let s = scratch("own_publish");
    let d = &s.0;
    make_root(d, "root");
    make_leaf(d, "root", "hub", "K6BP");
    std::fs::write(
        d.join("hubs"),
        "hamlink-hubs 1\nhub K6BP 2001:db8:100::/56\nhub K7XYZ 2001:db8:200::/56\n",
    )
    .unwrap();
    std::fs::write(d.join("issuer_keys"), "").unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let nbr = UdpSocket::bind("127.0.0.1:0").unwrap();
    nbr.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let na = nbr.local_addr().unwrap();
    let p = d.display();
    std::fs::write(
        d.join("conf"),
        format!("me K6BP\nbind 127.0.0.1:0\nhubs {p}/hubs\nroots {p}/root.pem\ncrls {p}/none\ncerts {p}/root.pem\nissuer_keys {p}/issuer_keys\nneighbour K7XYZ {na} lo\npublish 127.0.0.1:{port}\nblock 2001:db8:100::/56\nkey {p}/hub.key\nchain {p}/hub.pem\nlink K7XYZ rf\n"),
    )
    .unwrap();
    let _node = Stop(
        Command::new(env!("CARGO_BIN_EXE_hams_node_linkstate"))
            .arg(d.join("conf"))
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut buf = [0u8; 2048];
    let (_, node) = nbr.recv_from(&mut buf).unwrap();
    let first = wait_for(port, "hub K6BP 2001:db8:100::/56\n");
    nbr.send_to(&encode_frame("K7XYZ", &Wire::Hello { root: [0; 32] }), node)
        .unwrap();
    let second = wait_for(port, "hub K6BP 2001:db8:100::/56\nlink K7XYZ rf 10\n");
    assert!(second.seq > first.seq);
}
