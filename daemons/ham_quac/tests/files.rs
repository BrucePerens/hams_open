//! The file-transfer profile (HAM-0029 section 18) on a simulated half-duplex band with a clock. No socket, no radio.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout
)]
mod common;
use common::*;
use ham_quac::band::{CLIENT_ADDR, SERVER_ADDR};
use ham_quac::files::{FileGrant, FileService};
use ham_quac::peer::{Event, Server};
use ham_quac::recovery::{Addr, MAX_BUFFERED};
use ham_quac::transfer::{put_headers, Port, Remote};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// A half-duplex band with the server at its far end.
struct Band {
    server: Server,
    down: VecDeque<Vec<u8>>,
    now: u64,
    bps: u64,
    percent: u64,
    state: u64,
    /// Every packet after this many is lost: the link has gone.
    cut: usize,
    sent: usize,
    up_bytes: usize,
    down_bytes: usize,
    most_buffered: usize,
}

impl Band {
    fn lost(&mut self, len: usize) -> bool {
        self.sent += 1;
        self.now += len as u64 * 8000 / self.bps;
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.sent > self.cut || self.state % 100 < self.percent
    }

    fn back(&mut self, packets: Vec<Vec<u8>>) {
        for p in packets {
            if !self.lost(p.len()) {
                self.down_bytes += p.len();
                self.down.push_back(p);
            }
        }
    }
}

impl Port for Band {
    fn send(&mut self, packets: Vec<Vec<u8>>) {
        for p in packets {
            self.up_bytes += p.len();
            if !self.lost(p.len()) {
                self.server.carrier();
                let back = self.server.handle(CLIENT_ADDR, &p, NOW);
                self.most_buffered = self.most_buffered.max(self.server.buffered());
                self.back(back);
            }
        }
    }

    fn recv(&mut self, wait_ms: u64) -> Option<(Addr, Vec<u8>)> {
        if self.down.is_empty() {
            let until = self.now + wait_ms;
            loop {
                for (_, flight) in self.server.poll(self.now) {
                    self.back(flight);
                }
                if !self.down.is_empty() || self.now >= until {
                    break;
                }
                self.now = self
                    .server
                    .deadline()
                    .map_or(until, |d| d.clamp(self.now + 1, until));
            }
        }
        self.down.pop_front().map(|p| (SERVER_ADDR, p))
    }

    fn now_ms(&self) -> u64 {
        self.now
    }

    fn unix(&self) -> u64 {
        NOW
    }
}

// temp-dir-helper: removed when the value is dropped
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        // temp-dir-ignore: inside the helper that removes it
        let d = std::env::temp_dir().join(format!("ham_quac-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).expect("test directory");
        Dir(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        // a directory left in the temporary folder does no harm
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn service(root: &Path, write: bool) -> FileService {
    let mut f = FileService::new(root);
    f.max_size = 200_000;
    f.allow(
        "K1ABC",
        FileGrant {
            prefix: "/".into(),
            write,
        },
    );
    f
}

fn setup(name: &str) -> (World, Band, Dir) {
    let w = world();
    let dir = Dir::new(name);
    let mut server = server_of(&w.pki, &w.sid, &w.acted);
    server.set_file_service(service(&dir.0, true));
    (
        w,
        Band {
            server,
            down: VecDeque::new(),
            now: 0,
            bps: 9600,
            percent: 0,
            state: 0x9E37_79B9_7F4A_7C15,
            cut: usize::MAX,
            sent: 0,
            up_bytes: 0,
            down_bytes: 0,
            most_buffered: 0,
        },
        dir,
    )
}

fn data(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 % 251) as u8).collect()
}

fn connect<'a>(
    w: &mut World,
    band: &'a mut Band,
    path: &str,
    headers: &[(&str, String)],
) -> Remote<'a, Band> {
    Remote::connect(&mut w.client, band, SERVER_NAME, "W1XYZ", path, headers).expect("connect")
}

fn put(w: &mut World, band: &mut Band, path: &str, d: &[u8]) -> Result<(), String> {
    connect(w, band, path, &put_headers(d)).put(path, d)
}

fn get(w: &mut World, band: &mut Band, path: &str, part: &mut Vec<u8>) -> Result<Vec<u8>, String> {
    let held = part.clone();
    connect(w, band, path, &[]).get(path, &mut |_| held.clone(), &mut |_, at, b| {
        part.truncate(at);
        part.extend_from_slice(b);
    })
}

// Tests [@ANCHOR: quac_transfer_connect]
// Tests [@ANCHOR: quac_transfer_wait]
// Tests [@ANCHOR: quac_transfer_put]
// Tests [@ANCHOR: quac_transfer_put_headers]
// Tests [@ANCHOR: quac_transfer_get]
// Tests [@ANCHOR: quac_transfer_list]
// Tests [@ANCHOR: quac_transfer_delete]
// Tests [@ANCHOR: quac_transfer_response]
// Tests [@ANCHOR: quac_files_answer]
// Tests [@ANCHOR: quac_files_head]
// Tests [@ANCHOR: quac_files_get]
// Tests [@ANCHOR: quac_files_list]
// Tests [@ANCHOR: quac_files_delete]
// Tests [@ANCHOR: quac_files_feed]
// Tests [@ANCHOR: quac_files_begin]
// Tests [@ANCHOR: quac_files_commit]
// Tests [@ANCHOR: quac_files_message_parse]
// Tests [@ANCHOR: quac_files_escape]
// Tests [@ANCHOR: quac_stream_peek]
// Tests [@ANCHOR: quac_client_conn_partial]
// Tests [@ANCHOR: quac_flow_partial_stream]
// Tests [@ANCHOR: quac_flow_close_inbound]
// Tests [@ANCHOR: quac_files_reply]
// Tests [@ANCHOR: quac_files_try_answer]
// Tests [@ANCHOR: quac_files_try_feed]
// Tests [@ANCHOR: quac_files_drop_partials]
// Tests [@ANCHOR: quac_files_check_version]
// Tests [@ANCHOR: quac_flow_push]
// Tests [@ANCHOR: quac_transfer_request]
// Tests [@ANCHOR: quac_transfer_refused]
// Tests [@ANCHOR: quac_transfer_first]
// Tests [@ANCHOR: quac_transfer_send_request]
#[test]
fn put_list_get_and_delete_with_one_packet_in_ten_lost() {
    let (mut w, mut band, dir) = setup("roundtrip");
    band.percent = 10;
    let d = data(60_000);
    put(&mut w, &mut band, "/in/a b.bin", &d).expect("put");
    assert_eq!(std::fs::read(dir.0.join("in/a b.bin")).unwrap(), d);
    let list = connect(&mut w, &mut band, "/in/", &[]).list("/in/");
    assert_eq!(list.unwrap(), "60000 a b.bin\n");
    let got = get(&mut w, &mut band, "/in/a b.bin", &mut Vec::new());
    assert_eq!(got.unwrap(), d);
    // a new version replaces the old one
    put(&mut w, &mut band, "/in/a b.bin", b"new").expect("replace");
    assert_eq!(std::fs::read(dir.0.join("in/a b.bin")).unwrap(), b"new");
    connect(&mut w, &mut band, "/in/a b.bin", &[])
        .delete("/in/a b.bin")
        .expect("delete");
    assert!(!dir.0.join("in/a b.bin").exists());
    // none of it went to the ordinary request handler
    assert!(w.acted.borrow().is_empty());
}

// Tests [@ANCHOR: quac_files_feed]
// Tests [@ANCHOR: quac_files_head]
#[test]
fn an_interrupted_put_continues_from_what_the_server_holds() {
    let (mut w, mut band, dir) = setup("put-resume");
    let d = data(100_000);
    band.cut = 50;
    assert!(put(&mut w, &mut band, "/a", &d).is_err());
    assert!(!dir.0.join("a").exists(), "nothing is accepted in part");
    (band.cut, band.up_bytes) = (usize::MAX, 0);
    put(&mut w, &mut band, "/a", &d).expect("second run");
    assert_eq!(std::fs::read(dir.0.join("a")).unwrap(), d);
    assert!(band.up_bytes < 70_000, "sent {} again", band.up_bytes);
}

// Tests [@ANCHOR: quac_transfer_get]
#[test]
fn an_interrupted_get_continues_from_what_the_client_holds() {
    let (mut w, mut band, dir) = setup("get-resume");
    let d = data(100_000);
    std::fs::write(dir.0.join("a"), &d).unwrap();
    let mut part = Vec::new();
    band.cut = 60;
    assert!(get(&mut w, &mut band, "/a", &mut part).is_err());
    assert!(
        part.len() > 30_000 && part.len() < d.len(),
        "{}",
        part.len()
    );
    assert_eq!(part, d[..part.len()]);
    (band.cut, band.down_bytes) = (usize::MAX, 0);
    let held = part.len();
    assert_eq!(get(&mut w, &mut band, "/a", &mut part).unwrap(), d);
    assert!(
        band.down_bytes < d.len() - held + 5000,
        "{}",
        band.down_bytes
    );
    // a damaged part is caught by the SHA-256 before the file is accepted
    let mut bad = vec![0; 10];
    assert!(get(&mut w, &mut band, "/a", &mut bad)
        .unwrap_err()
        .contains("SHA-256"));
}

// Tests [@ANCHOR: quac_files_locate]
// Tests [@ANCHOR: quac_server_revoke]
#[test]
fn nothing_is_reachable_without_a_grant_and_a_reader_cannot_write() {
    let (mut w, mut band, dir) = setup("grants");
    std::fs::write(dir.0.join("a"), b"x").unwrap();
    band.server.set_file_service(FileService::new(&dir.0));
    let e = get(&mut w, &mut band, "/a", &mut Vec::new()).unwrap_err();
    assert!(e.contains("403"), "{e}");
    band.server.set_file_service(service(&dir.0, false));
    assert_eq!(get(&mut w, &mut band, "/a", &mut Vec::new()).unwrap(), b"x");
    assert!(put(&mut w, &mut band, "/a", b"y")
        .unwrap_err()
        .contains("403"));
    assert_eq!(std::fs::read(dir.0.join("a")).unwrap(), b"x");
    band.server.revoke("K1ABC");
    assert!(get(&mut w, &mut band, "/a", &mut Vec::new()).is_err());
}

// Tests [@ANCHOR: quac_files_head]
#[test]
fn a_file_over_the_limit_is_refused_before_its_data_is_sent() {
    let (mut w, mut band, _dir) = setup("limit");
    let d = data(200_001);
    let e = put(&mut w, &mut band, "/big", &d).unwrap_err();
    assert!(e.contains("413"), "{e}");
    assert!(band.up_bytes < 2000, "{}", band.up_bytes);
}

// Tests [@ANCHOR: quac_flow_buffered]
#[test]
fn a_fast_sender_leaves_no_more_than_a_flight_waiting_and_a_dishonest_one_is_dropped() {
    let (mut w, mut band, dir) = setup("flow");
    band.bps = 10_000_000;
    let d = data(200_000);
    put(&mut w, &mut band, "/a", &d).expect("put");
    assert_eq!(std::fs::read(dir.0.join("a")).unwrap(), d);
    // data is written out as it arrives: in order, nothing stays in memory
    assert!(band.most_buffered <= 16 * 1200, "{}", band.most_buffered);
    // parts that never join up are held only to the cap, then the connection goes
    w.client = ham_quac::peer::Client::new(w.cid.clone(), w.pki.trust());
    let (mut pending, packets) = w.client.open(SERVER_NAME, GET, NOW);
    let mut server = server_of(&w.pki, &w.sid, &w.acted);
    let mut back = Vec::new();
    for p in &packets {
        back.extend(server.handle(CLIENT_ADDR, p, NOW));
    }
    let mut conn = None;
    for p in &back {
        if let Event::Established(c) = w.client.on_packet(&mut pending, p, NOW) {
            conn = Some(c);
        }
    }
    let mut conn = conn.expect("open");
    let mut most = 0;
    for i in 0..2000u64 {
        for p in conn.send_stream(4, 1 + i * 2000, false, &[0; 1000]) {
            server.handle(CLIENT_ADDR, &p, NOW);
        }
        most = most.max(server.buffered());
    }
    assert!(most <= MAX_BUFFERED, "{most}");
    assert_eq!(server.connections(CLIENT_ADDR), 0);
}

// Tests [@ANCHOR: quac_server_respond]
#[test]
fn a_resumed_hello_carries_head_and_put_follows_and_no_hello_carries_a_put() {
    let (mut w, mut band, dir) = setup("resumed");
    band.server.ticket_minutes = 60;
    let d = data(3000);
    let mut r = connect(&mut w, &mut band, "/a", &put_headers(&d));
    r.put("/a", &d).expect("first");
    r.keep_ticket(&mut w.client);
    assert_eq!(w.client.ticket_count(), 1);
    band.up_bytes = 0;
    put(&mut w, &mut band, "/b", &d).expect("resumed");
    assert_eq!(std::fs::read(dir.0.join("b")).unwrap(), d);
    assert!(band.up_bytes < 3000 + 600, "not resumed: {}", band.up_bytes);
    // a full hello that carries a PUT, with every other check passed, is not acted on
    let req = format!(
        "PUT /.ham/file/c HTTP/1.1\r\nham-sha256: {}\r\nham-size: 0\r\nif-none-match: *\r\n\r\n",
        "0".repeat(64)
    );
    w.client = ham_quac::peer::Client::new(w.cid.clone(), w.pki.trust());
    let (_, packets) = w.client.open(SERVER_NAME, req.as_bytes(), NOW);
    for p in packets {
        band.server.handle(CLIENT_ADDR, &p, NOW);
    }
    assert!(!dir.0.join("c").exists());
}
