//! The text session of HAM-0029 section 17 on a simulated half-duplex band, with real programs on a pseudo-terminal. No radio.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout
)]
mod common;
#[path = "../examples/support/pty_host.rs"]
mod pty_host;
use common::*;
use ham_quac::band::{Band, Dir, CLIENT_ADDR, SERVER_ADDR};
use ham_quac::peer::{ClientConn, Event, Server};
use ham_quac::recovery::{idle_ms, ID_MS};
use ham_quac::session::{Exit, Grant, Kind, Open, Refusal, SessionEvent, PREFIX};
use std::time::Duration;

/// A connected client and server, and what has crossed the band.
struct Link {
    server: Server,
    conn: Box<ClientConn>,
    /// Milliseconds of the simulated clock.
    now: u64,
    addr: u64,
    /// Bytes sent, both directions.
    bytes: usize,
    /// Changes of direction.
    transmissions: usize,
    /// The chance in a hundred that a packet is lost, and the seeded generator that decides.
    lose: u64,
    seed: u64,
    events: Vec<SessionEvent>,
    stream: u64,
    band: Band,
}

impl Link {
    fn new(grants: &[Grant]) -> Link {
        let mut w = world();
        let mut server = Server::new(
            w.sid.clone(),
            w.pki.trust(),
            &[SERVER_NAME],
            NOW - 86400,
            |r| r.to_vec(),
        );
        server.set_session_host(pty_host::PtyHost {
            shell: "/bin/sh".into(),
            programs: [("cat".to_string(), vec!["/bin/cat".to_string()])].into(),
        });
        let call = w.cid.callsign.clone();
        for g in grants {
            server.allow(&call, g.clone());
        }
        let (mut p, up) = w.client.open(SERVER_NAME, b"", NOW);
        let mut conn = None;
        for packet in up {
            for d in server.handle(CLIENT_ADDR, &packet, NOW) {
                match (&mut conn, w.client.on_packet(&mut p, &d, NOW)) {
                    (None, Event::Established(c)) => conn = Some(c),
                    (Some(c), _) => {
                        let c: &mut Box<ClientConn> = c;
                        c.on_data(SERVER_ADDR, &d).ok();
                    }
                    _ => {}
                }
            }
        }
        Link {
            server,
            conn: conn.expect("connected"),
            now: 0,
            addr: CLIENT_ADDR,
            bytes: 0,
            transmissions: 0,
            lose: 0,
            seed: 1,
            events: Vec::new(),
            stream: 0,
            band: Band::new(),
        }
    }

    fn count(&mut self, dir: Dir, packets: &[Vec<u8>]) -> Vec<Vec<u8>> {
        if !packets.is_empty() {
            self.transmissions += 1;
        }
        self.band.send(dir, packets);
        packets
            .iter()
            .filter(|p| {
                self.bytes += p.len();
                self.seed ^= self.seed << 13;
                self.seed ^= self.seed >> 7;
                self.seed ^= self.seed << 17;
                self.seed % 100 >= self.lose
            })
            .cloned()
            .collect()
    }

    /// Carry `up` to the server and whatever follows until both are silent.
    fn carry(&mut self, mut up: Vec<Vec<u8>>) {
        while !up.is_empty() {
            let mut down = Vec::new();
            for p in self.count(Dir::Up, &up) {
                down.extend(self.server.handle(self.addr, &p, NOW));
            }
            up = self.deliver(down);
        }
    }

    fn deliver(&mut self, down: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
        let mut up = Vec::new();
        for p in self.count(Dir::Down, &down) {
            up.extend(self.conn.on_data(SERVER_ADDR, &p).unwrap_or_default());
        }
        self.events.extend(self.conn.session_events(self.stream));
        up
    }

    /// Let `ms` of simulated time pass, running both ends' timers, and give the programs real time to work.
    fn run(&mut self, ms: u64) {
        let end = self.now + ms;
        while self.now < end {
            std::thread::sleep(Duration::from_millis(2));
            let up = self.conn.poll(self.now);
            self.carry(up);
            for (_, down) in self.server.poll(self.now) {
                let up = self.deliver(down);
                self.carry(up);
            }
            self.now += 100;
        }
    }

    fn open(&mut self, open: &Open) {
        let (id, up) = self.conn.open_session(open).unwrap();
        self.stream = id;
        self.carry(up);
        self.run(2_000);
    }

    fn input(&mut self, text: &str) {
        let up = self.conn.session_input(self.stream, text);
        self.carry(up);
    }

    fn output(&self) -> String {
        self.events
            .iter()
            .filter_map(|e| match e {
                SessionEvent::Output(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    /// Run until `done`, for at most 200 steps of a second.
    fn until(&mut self, done: impl Fn(&Link) -> bool) {
        for _ in 0..200 {
            if done(self) {
                return;
            }
            self.run(1_000);
        }
        panic!("not reached: {:?}", self.events);
    }

    fn exit(&self) -> Option<Exit> {
        self.events.iter().find_map(|e| match e {
            SessionEvent::Exit(x) => Some(*x),
            _ => None,
        })
    }
}

fn exec(script: &str, terminal: bool) -> Open {
    Open {
        kind: Kind::Exec,
        args: vec!["/bin/sh".into(), "-c".into(), script.into()],
        terminal,
        ..Open::shell()
    }
}

/// Whether the process `pid` is still running.
fn alive(pid: &str) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|s| !s.rsplit(')').next().unwrap_or("").starts_with(" Z"))
}

/// A shell with a background job: the pids of both.
fn shell_with_job(l: &mut Link) -> Vec<String> {
    l.open(&Open::shell());
    l.input("sleep 300 & echo pids $$ $!.\n");
    l.until(|l| l.output().contains('.') && l.output().contains("pids "));
    let out = l.output();
    let line = out
        .split("pids ")
        .nth(1)
        .unwrap()
        .split('.')
        .next()
        .unwrap();
    let pids: Vec<String> = line.split(' ').map(str::to_string).collect();
    assert_eq!(pids.len(), 2, "{out}");
    assert!(pids.iter().all(|p| alive(p)));
    pids
}

fn gone(pids: &[String]) {
    for _ in 0..200 {
        if !pids.iter().any(|p| alive(p)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("orphaned: {pids:?}");
}

// Tests [@ANCHOR: quac_start_program]
// Tests [@ANCHOR: quac_session_server_refuse]
#[test]
fn nothing_is_started_without_a_grant() {
    for (grants, open) in [
        (vec![], Open::shell()),
        (vec![Grant::Program("cat".into())], Open::shell()),
        (vec![Grant::Shell], exec("true", true)),
    ] {
        let mut l = Link::new(&grants);
        l.open(&open);
        assert!(
            l.events
                .iter()
                .any(|e| matches!(e, SessionEvent::Refused(Refusal::NotAuthorized, _))),
            "{:?}",
            l.events
        );
        assert!(!l
            .events
            .iter()
            .any(|e| matches!(e, SessionEvent::Accepted { .. })));
    }
}

// Tests [@ANCHOR: quac_peer_server_accept]
#[test]
fn a_session_start_in_a_hello_is_not_acted_on() {
    let mut w = world();
    let acted = Acted::default();
    let mut server = server_of(&w.pki, &w.sid, &acted);
    let mut request = PREFIX.to_vec();
    request.extend_from_slice(b"anything\r\n\r\n");
    let (_, up) = w.client.open(SERVER_NAME, &request, NOW);
    for p in up {
        server.handle(CLIENT_ADDR, &p, NOW);
    }
    assert!(acted.borrow().is_empty());
}

// Tests [@ANCHOR: quac_client_conn_open_session]
// Tests [@ANCHOR: quac_session_client_open]
// Tests [@ANCHOR: quac_session_server_input]
// Tests [@ANCHOR: quac_session_client_input]
// Tests [@ANCHOR: quac_session_server_close]
// Tests [@ANCHOR: quac_session_client_text]
// Tests [@ANCHOR: quac_flow_send_live]
// Tests [@ANCHOR: quac_flow_offer]
#[test]
fn a_shell_runs_and_reports_its_exit_status_and_both_stations_identify() {
    let mut l = Link::new(&[Grant::Shell]);
    l.open(&Open::shell());
    assert!(l.events.contains(&SessionEvent::Accepted {
        character: false,
        terminal: true
    }));
    l.input("echo hello w\u{f6}rld; exit 3\n");
    l.until(|l| l.events.contains(&SessionEvent::Closed));
    assert!(l.output().contains("hello w\u{f6}rld"), "{}", l.output());
    // line mode: the terminal does not echo what was typed
    assert!(!l.output().contains("echo hello"), "{}", l.output());
    assert_eq!(l.exit(), Some(Exit::Status(3)));
    let ids = l
        .events
        .iter()
        .filter(|e| matches!(e, SessionEvent::Identified(t) if t.starts_with("DE ")))
        .count();
    assert_eq!(ids, 2, "at the start and at the end: {:?}", l.events);
}

// Tests [@ANCHOR: quac_session_client_end_of_input]
// Tests [@ANCHOR: quac_client_conn_session]
#[test]
fn error_output_is_apart_without_a_terminal_and_end_of_input_ends_the_program() {
    let mut l = Link::new(&[Grant::Exec]);
    l.open(&exec("echo out; echo err >&2; cat", false));
    l.input("typed\n");
    l.run(3_000);
    let up = l.conn.session_end_of_input(l.stream);
    l.carry(up);
    l.until(|l| l.exit().is_some());
    assert_eq!(l.exit(), Some(Exit::Status(0)));
    assert_eq!(l.output(), "out\ntyped\n");
    assert!(l.events.contains(&SessionEvent::Error("err\n".into())));
}

// Tests [@ANCHOR: quac_session_client_resize]
// Tests [@ANCHOR: quac_session_client_interrupt]
#[test]
fn resize_and_interrupt_reach_the_program() {
    let mut l = Link::new(&[Grant::Exec]);
    l.open(&exec(
        "trap 'stty size; exit 7' INT; echo up; while :; do sleep 0.02; done",
        true,
    ));
    l.until(|l| l.output().contains("up"));
    let up = l.conn.session_resize(l.stream, 132, 43);
    l.carry(up);
    l.run(3_000);
    let up = l.conn.session_interrupt(l.stream);
    l.carry(up);
    l.until(|l| l.exit().is_some());
    assert!(l.output().contains("43 132"), "{}", l.output());
    assert_eq!(l.exit(), Some(Exit::Status(7)));
}

// Tests [@ANCHOR: quac_stream_drain]
// Tests [@ANCHOR: quac_session_server_pump]
// Tests [@ANCHOR: quac_server_conn_pump]
#[test]
fn lost_packets_lose_no_text() {
    for (lose, seed) in [(10, 3), (10, 5), (25, 7), (25, 11), (35, 13), (35, 17)] {
        let mut l = Link::new(&[Grant::Program("cat".into())]);
        l.open(&Open {
            kind: Kind::Program("cat".into()),
            ..Open::shell()
        });
        (l.lose, l.seed) = (lose, seed);
        let mut want = String::new();
        for i in 0..8 {
            let line = format!("line {i} {}\n", "x".repeat(300 * i));
            want.push_str(&line);
            l.input(&line);
            l.run(1_000);
        }
        let want = want.replace('\n', "\r\n");
        l.until(|l| l.output().len() >= want.len());
        assert_eq!(l.output(), want, "losing {lose} in 100, seed {seed}");
    }
}

// Tests [@ANCHOR: quac_flow_session_timers]
// Tests [@ANCHOR: quac_flow_ping_after]
// Tests [@ANCHOR: quac_flow_deadline]
#[test]
fn an_idle_session_is_kept_by_ping_and_identifies_every_nine_minutes() {
    let mut l = Link::new(&[Grant::Shell]);
    l.open(&Open::shell());
    // the shell starts in real time: on a loaded machine its prompt must not arrive inside the idle period below
    l.until(|l| !l.output().is_empty());
    let before = l.events.len();
    // a PING only, well inside nine minutes: no identification with it
    l.run(idle_ms(9600) * 2);
    assert!(!l.conn.is_dead());
    assert_eq!(l.events.len(), before, "{:?}", &l.events[before..]);
    l.run(ID_MS);
    assert!(!l.conn.is_dead());
    let ids = l.events[before..]
        .iter()
        .filter(|e| matches!(e, SessionEvent::Identified(_)))
        .count();
    assert_eq!(ids, 1, "{:?}", &l.events[before..]);
    l.input("echo still here\n");
    l.until(|l| l.output().contains("still here"));
}

// Tests [@ANCHOR: quac_flow_last_words]
#[test]
fn a_dropped_connection_leaves_no_process() {
    let mut l = Link::new(&[Grant::Shell]);
    let pids = shell_with_job(&mut l);
    // the client is never heard again: the idle timeout ends the connection
    let mut now = l.now;
    let mut last = Vec::new();
    for _ in 0..2_000 {
        for (_, flight) in l.server.poll(now) {
            last = flight;
        }
        now += 500;
    }
    assert_eq!(l.server.connections(CLIENT_ADDR), 0);
    gone(&pids);
    // and the server's last transmission names its station
    for p in &last {
        l.conn.on_data(SERVER_ADDR, p).unwrap();
    }
    assert!(l
        .conn
        .session_events(l.stream)
        .iter()
        .any(|e| matches!(e, SessionEvent::Identified(_))));
}

// Tests [@ANCHOR: quac_session_client_close]
// Tests [@ANCHOR: quac_server_revoke]
#[test]
fn closing_revoking_and_stopping_the_server_leave_no_process() {
    for how in 0..3 {
        let mut l = Link::new(&[Grant::Shell]);
        let pids = shell_with_job(&mut l);
        match how {
            0 => {
                let up = l.conn.session_close(l.stream);
                l.carry(up);
                l.run(3_000);
            }
            1 => l.server.revoke(&world().cid.callsign),
            _ => {
                drop(l);
                gone(&pids);
                continue;
            }
        }
        gone(&pids);
    }
}

#[test]
fn a_session_follows_a_change_of_address() {
    let mut l = Link::new(&[Grant::Shell]);
    let pids = shell_with_job(&mut l);
    l.addr = 77;
    let up = l.conn.ping();
    l.carry(up);
    l.run(5_000);
    assert_eq!(l.server.connections(77), 1);
    l.input("echo moved $$.\n");
    let shell = pids[0].clone();
    l.until(|l| l.output().contains(&format!("moved {shell}.")));
    let up = l.conn.session_close(l.stream);
    l.carry(up);
    l.run(3_000);
    gone(&pids);
}

#[test]
fn line_and_character_mode_airtime() {
    let command = "echo 0123456789\n";
    for character in [false, true] {
        let mut l = Link::new(&[Grant::Shell]);
        l.open(&Open {
            character,
            ..Open::shell()
        });
        l.run(5_000);
        let (bytes, turns) = (l.bytes, l.transmissions);
        if character {
            for c in command.chars() {
                l.input(&c.to_string());
                l.run(500);
            }
        } else {
            l.input(command);
        }
        l.run(5_000);
        assert!(l.output().contains("0123456789"));
        let (bytes, turns) = (l.bytes - bytes, l.transmissions - turns);
        println!(
            "character {character}: {bytes} bytes, {turns} transmissions, {:.1} s at 300, {:.1} s at 1200, {:.2} s at 9600",
            Band::airtime(bytes, 300),
            Band::airtime(bytes, 1200),
            Band::airtime(bytes, 9600)
        );
    }
}
