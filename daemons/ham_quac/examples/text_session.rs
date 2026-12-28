//! A text session (HAM-0029 section 17) with a shell on a pseudo-terminal, server and client in one process on the simulated band
//! with throwaway certificates. No radio and no socket. Type a line and press Enter; end of file ends the input.
//!
//! `cargo run --offline --example text_session`
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    clippy::print_stderr,
    dead_code
)]
#[path = "support/pty_host.rs"]
mod pty_host;
#[path = "../tests/common/testkit.rs"]
mod testkit;

use ham_quac::peer::{Client, ClientConn, Event, Server};
use ham_quac::session::{Grant, Open, SessionEvent};
use std::io::{BufRead, Write};
use std::sync::mpsc::{channel, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CLIENT: u64 = 1;
const SERVER: u64 = 2;

fn carry(server: &mut Server, conn: &mut ClientConn, mut up: Vec<Vec<u8>>, now: u64) {
    while !up.is_empty() {
        let down: Vec<_> = up
            .iter()
            .flat_map(|p| server.handle(CLIENT, p, now))
            .collect();
        up = down
            .iter()
            .flat_map(|p| conn.on_data(SERVER, p).unwrap_or_default())
            .collect();
    }
}

fn main() {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let pki = testkit::Pki::new();
    let cid = pki.issue("K1ABC", 1, now - 60, now + 86_400, None);
    let sid = pki.issue("W1XYZ", 2, now - 60, now + 86_400, None);
    let mut server = Server::new(sid, pki.trust(), &["w1xyz.ham"], now, |_| Vec::new());
    server.set_session_host(pty_host::PtyHost {
        shell: "/bin/sh".into(),
        programs: Default::default(),
    });
    // without this line nothing may be started
    server.allow("K1ABC", Grant::Shell);
    let mut client = Client::new(cid, pki.trust());

    let (mut pending, up) = client.open("w1xyz.ham", b"", now);
    let mut conn = None;
    for p in up {
        for d in server.handle(CLIENT, &p, now) {
            match conn.as_mut() {
                None => {
                    if let Event::Established(c) = client.on_packet(&mut pending, &d, now) {
                        conn = Some(c);
                    }
                }
                Some(c) => {
                    c.on_data(SERVER, &d).ok();
                }
            }
        }
    }
    let mut conn = conn.expect("connected");

    println!(
        "Everything in this session is public: it is sent in the clear. Never type a password."
    );
    let (id, up) = conn.open_session(&Open::shell()).expect("request");
    carry(&mut server, &mut conn, up, now);

    let (tx, lines) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let start = Instant::now();
    let mut more = true;
    loop {
        match lines.try_recv() {
            Ok(line) => {
                let up = conn.session_input(id, &format!("{line}\n"));
                carry(&mut server, &mut conn, up, now);
            }
            Err(TryRecvError::Disconnected) if more => {
                more = false;
                let up = conn.session_end_of_input(id);
                carry(&mut server, &mut conn, up, now);
            }
            Err(_) => {}
        }
        let ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let up = conn.poll(ms);
        carry(&mut server, &mut conn, up, now);
        for (_, down) in server.poll(ms) {
            let up = down
                .iter()
                .flat_map(|p| conn.on_data(SERVER, p).unwrap_or_default())
                .collect();
            carry(&mut server, &mut conn, up, now);
        }
        for event in conn.session_events(id) {
            match event {
                SessionEvent::Output(t) => print!("{t}"),
                SessionEvent::Error(t) => eprint!("{t}"),
                SessionEvent::Identified(t) => eprintln!("[{t}]"),
                SessionEvent::Refused(_, why) => eprintln!("refused: {why}"),
                SessionEvent::Exit(e) => eprintln!("[{e:?}]"),
                SessionEvent::Accepted { .. } => {}
                SessionEvent::Closed => return,
            }
            std::io::stdout().flush().ok();
        }
        if conn.is_dead() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
