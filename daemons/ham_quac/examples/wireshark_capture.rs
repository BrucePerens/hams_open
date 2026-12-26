//! Writes the QUAC sample capture of `wireshark/samples/` from the real client and server, with throwaway certificates. No radio and no
//! socket. `cargo run --example wireshark_capture -- OUTPUT.pcapng`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[path = "../../../wireshark/samples/pcapng.rs"]
mod pcapng;
#[path = "support/pty_host.rs"]
mod pty_host;
#[path = "../tests/common/testkit.rs"]
mod testkit;

use ham_quac::peer::{Client, ClientConn, Event, Server};
use ham_quac::session::{Grant, Open};
use pcapng::Capture;

const NOW: u64 = 1_800_000_000;
const PORT: u16 = 8443;

/// Deliver flights both ways until both ends are quiet, recording every packet. `addr` is where the client is now.
fn carry(
    cap: &mut Capture,
    server: &mut Server,
    conn: &mut ClientConn,
    addr: u8,
    mut up: Vec<Vec<u8>>,
) {
    while !up.is_empty() {
        let mut down = Vec::new();
        for p in std::mem::take(&mut up) {
            cap.udp(addr, 50000, 2, PORT, &p);
            down.extend(server.handle_routed(u64::from(addr), &p, NOW).1);
        }
        for p in down {
            cap.udp(2, PORT, addr, 50000, &p);
            up.extend(
                conn.on_data(conn.peer().unwrap_or(2), &p)
                    .unwrap_or_default(),
            );
        }
    }
}

fn open(
    cap: &mut Capture,
    client: &mut Client,
    server: &mut Server,
    request: &[u8],
) -> Box<ClientConn> {
    let (mut pending, mut up) = client.open("w1xyz.ham", request, NOW);
    let mut conn: Option<Box<ClientConn>> = None;
    while !up.is_empty() {
        let mut down = Vec::new();
        for p in std::mem::take(&mut up) {
            cap.udp(1, 50000, 2, PORT, &p);
            down.extend(server.handle(1, &p, NOW));
        }
        for p in down {
            cap.udp(2, PORT, 1, 50000, &p);
            match conn.as_mut() {
                Some(c) => up.extend(c.on_data(2, &p).unwrap_or_default()),
                None => match client.on_packet(&mut pending, &p, NOW) {
                    Event::Established(c) => conn = Some(c),
                    Event::Resend(again) => up = again,
                    Event::Nothing => {}
                    Event::Refused(why) => panic!("{why}"),
                },
            }
        }
    }
    conn.expect("established")
}

fn main() {
    let out = std::env::args().nth(1).expect("output path");
    let pki = testkit::Pki::new();
    let cid = pki.issue("K1ABC", 1, NOW - 60, NOW + 86_400, Some(620));
    let sid = pki.issue("W1XYZ", 2, NOW - 60, NOW + 86_400, Some(620));
    let mut server = Server::new(sid, pki.trust(), &["w1xyz.ham"], NOW - 86_400, |_| {
        b"HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\n\r\n73 from W1XYZ".to_vec()
    });
    server.set_session_host(pty_host::PtyHost {
        shell: "/bin/sh".into(),
        programs: Default::default(),
    });
    server.allow("K1ABC", Grant::Shell);
    let mut client = Client::new(cid, pki.trust());
    let mut cap = Capture::new(
        "K1ABC-W1XYZ",
        "QUAC test traffic: K1ABC (10.0.0.1, then 10.0.0.3) and W1XYZ (10.0.0.2)",
    );

    let mut conn = open(
        &mut cap,
        &mut client,
        &mut server,
        b"GET /index HTTP/1.1\r\n\r\n",
    );
    client.keep_ticket(&conn, NOW);
    let (_, up) = conn.send_request(b"PUT /.ham/file/log.adi HTTP/1.1\r\nham-size: 3\r\n\r\nqso");
    carry(&mut cap, &mut server, &mut conn, 1, up);
    let (id, up) = conn.open_session(&Open::shell()).expect("session");
    carry(&mut cap, &mut server, &mut conn, 1, up);
    let up = conn.session_input(id, "echo CQ de K1ABC\n");
    carry(&mut cap, &mut server, &mut conn, 1, up);
    std::thread::sleep(std::time::Duration::from_millis(300));
    for (_, down) in server.poll(1000) {
        let mut up = Vec::new();
        for p in down {
            cap.udp(2, PORT, 1, 50000, &p);
            up.extend(conn.on_data(2, &p).unwrap_or_default());
        }
        carry(&mut cap, &mut server, &mut conn, 1, up);
    }
    // the client changes address: the server challenges the new one
    let up = conn.ping();
    carry(&mut cap, &mut server, &mut conn, 3, up);

    open(
        &mut cap,
        &mut client,
        &mut server,
        b"GET /again HTTP/1.1\r\n\r\n",
    );
    cap.save(&out).expect("write");
}
