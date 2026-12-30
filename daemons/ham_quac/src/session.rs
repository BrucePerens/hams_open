//! The text session of HAM-0029 section 17: a program started on one QUAC stream, with text both ways. It is carried directly on
//! streams, with no HTTP and no WebTransport. Nothing here starts a process: the server hands an authorized request to a
//! [`SessionHost`], and dropping the [`Program`] it gets back must end everything the program started.

use crate::recovery::Flow;

/// The first two bytes a client writes on a session stream: the class byte of section 11.1 and the stream type "text session".
pub const PREFIX: [u8; 2] = [2, 0];
/// The most sessions one connection holds at once.
pub const MAX_SESSIONS: usize = 4;
/// The longest text in one record, so that a record is delivered soon on a slow link.
pub const MAX_TEXT: usize = 512;

const OPEN: u8 = 0x01;
const INPUT: u8 = 0x02;
const RESIZE: u8 = 0x03;
const INTERRUPT: u8 = 0x04;
const END_OF_INPUT: u8 = 0x05;
const ACCEPT: u8 = 0x81;
const REFUSE: u8 = 0x82;
const OUTPUT: u8 = 0x83;
const ERROR: u8 = 0x84;
const EXIT: u8 = 0x85;
/// The station identification record, sent by either end.
pub(crate) const IDENT: u8 = 0x06;

// [@ANCHOR: ham_quac_session_kind]
/// What a session is to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The login shell of the account the server gives this callsign.
    Shell,
    /// The command whose name and arguments are [`Open::args`].
    Exec,
    /// A program the server has registered under this name.
    Program(String),
}

// [@ANCHOR: ham_quac_session_open]
/// The open request.
#[derive(Clone, Debug)]
pub struct Open {
    /// What to start.
    pub kind: Kind,
    /// The arguments.
    pub args: Vec<String>,
    /// The terminal type, such as `vt100`; empty for none.
    pub term: String,
    /// Terminal columns.
    pub cols: u16,
    /// Terminal rows.
    pub rows: u16,
    /// Ask for character mode; line mode otherwise.
    pub character: bool,
    /// Ask for a terminal. Without one, error output is sent apart.
    pub terminal: bool,
}

impl Open {
    /// A shell on a terminal in line mode.
    pub fn shell() -> Open {
        Open {
            kind: Kind::Shell,
            args: Vec::new(),
            term: "dumb".into(),
            cols: 80,
            rows: 24,
            character: false,
            terminal: true,
        }
    }

    // [@ANCHOR: quac_session_open_encode]
    fn encode(&self) -> Option<Vec<u8>> {
        let (kind, name) = match &self.kind {
            Kind::Shell => (0, ""),
            Kind::Exec => (1, ""),
            Kind::Program(n) => (2, n.as_str()),
        };
        let flags = u8::from(self.character) | (u8::from(self.terminal) << 1);
        let mut b = vec![kind, flags];
        b.extend_from_slice(&self.cols.to_be_bytes());
        b.extend_from_slice(&self.rows.to_be_bytes());
        for s in [self.term.as_str(), name] {
            b.push(u8::try_from(s.len()).ok()?);
            b.extend_from_slice(s.as_bytes());
        }
        b.push(u8::try_from(self.args.len()).ok()?);
        for a in &self.args {
            b.extend_from_slice(&u16::try_from(a.len()).ok()?.to_be_bytes());
            b.extend_from_slice(a.as_bytes());
        }
        (b.len() <= usize::from(u16::MAX)).then_some(b)
    }

    // [@ANCHOR: quac_session_open_decode]
    fn decode(b: &[u8]) -> Option<Open> {
        fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
            let (head, rest) = b.split_at_checked(n)?;
            *b = rest;
            Some(head)
        }
        fn word(b: &mut &[u8]) -> Option<u16> {
            take(b, 2).map(|s| u16::from_be_bytes([s[0], s[1]]))
        }
        fn text(b: &mut &[u8], n: usize) -> Option<String> {
            String::from_utf8(take(b, n)?.to_vec()).ok()
        }
        let mut b = b;
        let head = take(&mut b, 2)?;
        let (kind, flags) = (head[0], head[1]);
        let cols = word(&mut b)?;
        let rows = word(&mut b)?;
        let n = take(&mut b, 1)?[0];
        let term = text(&mut b, n.into())?;
        let n = take(&mut b, 1)?[0];
        let name = text(&mut b, n.into())?;
        let mut args = Vec::new();
        for _ in 0..take(&mut b, 1)?[0] {
            let n = word(&mut b)?;
            args.push(text(&mut b, n.into())?);
        }
        let kind = match kind {
            0 if name.is_empty() => Kind::Shell,
            1 if name.is_empty() && !args.is_empty() => Kind::Exec,
            2 if !name.is_empty() => Kind::Program(name),
            _ => return None,
        };
        (b.is_empty() && flags < 4).then_some(Open {
            kind,
            args,
            term,
            cols,
            rows,
            character: flags & 1 != 0,
            terminal: flags & 2 != 0,
        })
    }
}

// [@ANCHOR: ham_quac_session_grant]
/// What a callsign may start. A callsign with no grant may start nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Grant {
    /// The login shell.
    Shell,
    /// Any command.
    Exec,
    /// One registered program.
    Program(String),
}

impl Grant {
    // [@ANCHOR: quac_session_grant_allows]
    pub(crate) fn allows(&self, kind: &Kind) -> bool {
        match (self, kind) {
            (Grant::Shell, Kind::Shell) | (Grant::Exec, Kind::Exec) => true,
            (Grant::Program(a), Kind::Program(b)) => a == b,
            _ => false,
        }
    }
}

// [@ANCHOR: ham_quac_session_refusal]
/// Why a session was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// This callsign may not start that.
    NotAuthorized = 1,
    /// It could not be started.
    Failed = 2,
    /// Too many sessions on this connection.
    Busy = 3,
}

// [@ANCHOR: ham_quac_session_exit]
/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// Its exit status.
    Status(u32),
    /// The signal that ended it.
    Signal(u32),
}

// [@ANCHOR: ham_quac_session_output]
/// What a running program has to say.
pub enum Output {
    /// Output, or everything a terminal shows.
    Text(Vec<u8>),
    /// Error output, when there is no terminal.
    Error(Vec<u8>),
    /// The program has ended and all its output has been taken.
    Exit(Exit),
}

/// A running program. Dropping it MUST end it and everything it started.
pub trait Program {
    /// Text typed by the user.
    fn input(&mut self, text: &str);
    /// The terminal changed size.
    fn resize(&mut self, cols: u16, rows: u16);
    /// The user asks the program to stop what it is doing.
    fn interrupt(&mut self);
    /// The user has no more input.
    fn end_of_input(&mut self);
    /// The next output, at most `max` bytes of it, without waiting; none when there is none now.
    fn output(&mut self, max: usize) -> Option<Output>;
}

/// What starts programs for a server.
pub trait SessionHost {
    /// Start what `open` asks for, for the verified callsign `callsign`, which the server has already found authorized. Returns
    /// the program, or the reason in words.
    fn open(&mut self, callsign: &str, open: &Open) -> Result<Box<dyn Program>, String>;
}

// [@ANCHOR: ham_quac_session_started]
/// How the server's decision on an open request comes back: the program, or why not.
pub(crate) type Started = Result<Box<dyn Program>, (Refusal, String)>;

// [@ANCHOR: ham_quac_session_event]
/// What a client learns about its session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// The program runs.
    Accepted {
        /// Character mode was granted.
        character: bool,
        /// It runs on a terminal.
        terminal: bool,
    },
    /// Nothing was started.
    Refused(Refusal, String),
    /// Output.
    Output(String),
    /// Error output.
    Error(String),
    /// The program ended.
    Exit(Exit),
    /// The other station's identification.
    Identified(String),
    /// The other end has closed the stream.
    Closed,
}

// [@ANCHOR: quac_session_record]
fn record(ty: u8, body: &[u8]) -> Vec<u8> {
    let n = u16::try_from(body.len()).unwrap_or(u16::MAX);
    let mut r = vec![ty];
    r.extend_from_slice(&n.to_be_bytes());
    r.extend_from_slice(&body[..usize::from(n)]);
    r
}

pub(crate) fn ident_record(callsign: &str) -> Vec<u8> {
    record(IDENT, format!("DE {callsign}").as_bytes())
}

// [@ANCHOR: quac_session_text_records]
/// Records of `text`, cut between characters.
fn text_records(ty: u8, mut text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    while !text.is_empty() {
        let mut n = text.len().min(MAX_TEXT);
        while !text.is_char_boundary(n) {
            n -= 1;
        }
        out.extend(record(ty, &text.as_bytes()[..n]));
        text = &text[n..];
    }
    out
}

// [@ANCHOR: ham_quac_session_records]
/// The bytes of a stream, cut into records.
#[derive(Default)]
struct Records(Vec<u8>);

impl Records {
    // [@ANCHOR: quac_session_records_next]
    fn next(&mut self) -> Option<(u8, Vec<u8>)> {
        let head = self.0.get(..3)?;
        let (ty, n) = (head[0], u16::from_be_bytes([head[1], head[2]]));
        let body = self.0.get(3..3 + usize::from(n))?.to_vec();
        self.0.drain(..3 + body.len());
        Some((ty, body))
    }
}

// [@ANCHOR: ham_quac_server_session]
/// The server's side of one session stream.
pub(crate) struct ServerSession {
    records: Records,
    prefix: bool,
    program: Option<Box<dyn Program>>,
    /// The first bytes of a character the program has not finished writing, for output and error output.
    partial: [Vec<u8>; 2],
    closed: bool,
}

// [@ANCHOR: quac_session_utf8]
/// The text of `bytes` after what `held` holds: an unfinished last character waits, other bytes that are not UTF-8 are replaced.
fn utf8(held: &mut Vec<u8>, bytes: &[u8]) -> String {
    held.extend_from_slice(bytes);
    let unfinished = match std::str::from_utf8(held) {
        Ok(_) => 0,
        Err(_) => (1..=held.len().min(3))
            .find(|n| {
                std::str::from_utf8(&held[held.len() - n..])
                    .is_err_and(|e| e.valid_up_to() == 0 && e.error_len().is_none())
            })
            .unwrap_or(0),
    };
    let rest = held.split_off(held.len() - unfinished);
    let text = String::from_utf8_lossy(held).into_owned();
    *held = rest;
    text
}

impl ServerSession {
    pub(crate) fn new() -> ServerSession {
        ServerSession {
            records: Records::default(),
            prefix: false,
            program: None,
            partial: [Vec::new(), Vec::new()],
            closed: false,
        }
    }

    pub(crate) fn running(&self) -> bool {
        self.program.is_some()
    }

    // [@ANCHOR: quac_session_server_close]
    /// End the program and close the stream, with this station's identification.
    fn close(&mut self, flow: &mut Flow, id: u64, mut last: Vec<u8>) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.program = None;
        let mut bytes = ident_record(&flow.callsign);
        bytes.append(&mut last);
        flow.send_live(id, bytes, true);
    }

    // [@ANCHOR: quac_session_server_refuse]
    fn refuse(&mut self, flow: &mut Flow, id: u64, why: Refusal, words: &str) {
        let mut body = vec![why as u8];
        body.extend_from_slice(words.as_bytes());
        self.close(flow, id, record(REFUSE, &body));
    }

    // [@ANCHOR: quac_session_server_input]
    /// Take in bytes of the client's side of the stream. `start` decides an open request.
    pub(crate) fn input(
        &mut self,
        flow: &mut Flow,
        id: u64,
        bytes: &[u8],
        fin: bool,
        start: &mut dyn FnMut(&Open) -> Started,
    ) {
        if self.closed {
            return;
        }
        self.records.0.extend_from_slice(bytes);
        if !self.prefix && self.records.0.len() >= PREFIX.len() {
            self.records.0.drain(..PREFIX.len());
            self.prefix = true;
        }
        while self.prefix && !self.closed {
            let Some((ty, body)) = self.records.next() else {
                break;
            };
            match (ty, self.program.as_mut()) {
                (OPEN, None) => match Open::decode(&body) {
                    Some(open) => match start(&open) {
                        Ok(p) => {
                            self.program = Some(p);
                            let flags = u8::from(open.character) | (u8::from(open.terminal) << 1);
                            let mut out = ident_record(&flow.callsign);
                            out.extend(record(ACCEPT, &[flags]));
                            flow.send_live(id, out, false);
                        }
                        Err((why, words)) => self.refuse(flow, id, why, &words),
                    },
                    None => self.refuse(flow, id, Refusal::Failed, "bad open request"),
                },
                (INPUT, Some(p)) => match std::str::from_utf8(&body) {
                    Ok(t) => p.input(t),
                    Err(_) => self.close(flow, id, Vec::new()),
                },
                (RESIZE, Some(p)) if body.len() == 4 => p.resize(
                    u16::from_be_bytes([body[0], body[1]]),
                    u16::from_be_bytes([body[2], body[3]]),
                ),
                (INTERRUPT, Some(p)) => p.interrupt(),
                (END_OF_INPUT, Some(p)) => p.end_of_input(),
                (IDENT, _) => {}
                _ => self.close(flow, id, Vec::new()),
            }
        }
        if fin {
            self.close(flow, id, Vec::new());
        }
    }

    // [@ANCHOR: quac_session_server_pump]
    /// Queue what the program has to say, about one flight of it. The rest stays in the program, which so has to wait: a program
    /// that writes without end fills neither the server's memory nor the channel beyond one flight.
    pub(crate) fn pump(&mut self, flow: &mut Flow, id: u64) {
        let mut budget = flow.window() * 1000;
        while budget > 0 {
            let Some(out) = self.program.as_mut().and_then(|p| p.output(budget)) else {
                break;
            };
            match out {
                Output::Text(b) => {
                    budget = budget.saturating_sub(b.len().max(1));
                    let t = utf8(&mut self.partial[0], &b);
                    flow.send_live(id, text_records(OUTPUT, &t), false);
                }
                Output::Error(b) => {
                    budget = budget.saturating_sub(b.len().max(1));
                    let t = utf8(&mut self.partial[1], &b);
                    flow.send_live(id, text_records(ERROR, &t), false);
                }
                Output::Exit(e) => {
                    let (kind, n) = match e {
                        Exit::Status(n) => (0, n),
                        Exit::Signal(n) => (1, n),
                    };
                    let mut body = vec![kind];
                    body.extend_from_slice(&n.to_be_bytes());
                    self.close(flow, id, record(EXIT, &body));
                }
            }
        }
    }
}

// [@ANCHOR: ham_quac_client_session]
/// The client's side of one session stream.
#[derive(Default)]
pub(crate) struct ClientSession {
    records: Records,
    pub(crate) events: Vec<SessionEvent>,
    closed: bool,
}

impl ClientSession {
    // [@ANCHOR: quac_session_client_open]
    pub(crate) fn open(flow: &mut Flow, id: u64, open: &Open) -> Option<ClientSession> {
        let mut bytes = PREFIX.to_vec();
        bytes.extend(record(OPEN, &open.encode()?));
        flow.live.insert(id);
        flow.send_live(id, bytes, false);
        Some(ClientSession::default())
    }

    pub(crate) fn running(&self) -> bool {
        !self.closed
    }

    // [@ANCHOR: quac_session_client_text]
    pub(crate) fn text(&self, flow: &mut Flow, id: u64, text: &str) {
        if !self.closed {
            flow.send_live(id, text_records(INPUT, text), false);
        }
    }

    // [@ANCHOR: quac_session_client_resize]
    pub(crate) fn resize(&self, flow: &mut Flow, id: u64, cols: u16, rows: u16) {
        if !self.closed {
            let mut body = cols.to_be_bytes().to_vec();
            body.extend_from_slice(&rows.to_be_bytes());
            flow.send_live(id, record(RESIZE, &body), false);
        }
    }

    // [@ANCHOR: quac_session_client_interrupt]
    pub(crate) fn interrupt(&self, flow: &mut Flow, id: u64) {
        if !self.closed {
            flow.send_live(id, record(INTERRUPT, &[]), false);
        }
    }

    // [@ANCHOR: quac_session_client_end_of_input]
    pub(crate) fn end_of_input(&self, flow: &mut Flow, id: u64) {
        if !self.closed {
            flow.send_live(id, record(END_OF_INPUT, &[]), false);
        }
    }

    // [@ANCHOR: quac_session_client_close]
    /// Close the stream, with this station's identification; the server ends the program.
    pub(crate) fn close(&mut self, flow: &mut Flow, id: u64) {
        if !self.closed {
            self.closed = true;
            flow.send_live(id, ident_record(&flow.callsign.clone()), true);
        }
    }

    // [@ANCHOR: quac_session_client_input]
    /// Take in bytes of the server's side of the stream.
    pub(crate) fn input(&mut self, flow: &mut Flow, id: u64, bytes: &[u8], fin: bool) {
        self.records.0.extend_from_slice(bytes);
        while let Some((ty, body)) = self.records.next() {
            let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
            let event = match (ty, body.as_slice()) {
                (ACCEPT, [f]) => SessionEvent::Accepted {
                    character: f & 1 != 0,
                    terminal: f & 2 != 0,
                },
                (REFUSE, [why, words @ ..]) => SessionEvent::Refused(
                    match why {
                        1 => Refusal::NotAuthorized,
                        3 => Refusal::Busy,
                        _ => Refusal::Failed,
                    },
                    text(words),
                ),
                (OUTPUT, b) => SessionEvent::Output(text(b)),
                (ERROR, b) => SessionEvent::Error(text(b)),
                (EXIT, &[kind, a, b, c, d]) => {
                    let n = u32::from_be_bytes([a, b, c, d]);
                    SessionEvent::Exit(if kind == 0 {
                        Exit::Status(n)
                    } else {
                        Exit::Signal(n)
                    })
                }
                (IDENT, b) => SessionEvent::Identified(text(b)),
                _ => continue,
            };
            self.events.push(event);
        }
        if fin {
            self.events.push(SessionEvent::Closed);
            self.close(flow, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: quac_session_utf8]
    // Tests [@ANCHOR: quac_session_record]
    // Tests [@ANCHOR: quac_session_text_records]
    // Tests [@ANCHOR: quac_session_records_next]
    #[test]
    fn text_is_cut_between_characters_and_a_split_character_waits() {
        let text = "\u{e9}".repeat(MAX_TEXT);
        let mut records = Records(text_records(OUTPUT, &text));
        let mut back = String::new();
        while let Some((ty, body)) = records.next() {
            assert!(ty == OUTPUT && body.len() <= MAX_TEXT);
            back.push_str(std::str::from_utf8(&body).unwrap_or("cut"));
        }
        assert_eq!(back, text);
        let mut held = Vec::new();
        assert_eq!(utf8(&mut held, b"a\xe2\x82"), "a");
        assert_eq!(utf8(&mut held, b"\xac\xffb"), "\u{20ac}\u{fffd}b");
        assert!(held.is_empty());
    }

    // Tests [@ANCHOR: quac_session_open_encode]
    // Tests [@ANCHOR: quac_session_open_decode]
    // Tests [@ANCHOR: quac_session_grant_allows]
    #[test]
    fn an_open_request_survives_the_wire_and_a_bad_one_is_refused() {
        let open = Open {
            kind: Kind::Program("bbs".into()),
            args: vec!["-n".into()],
            character: true,
            ..Open::shell()
        };
        let Some(mut bytes) = open.encode() else {
            return assert!(open.args.is_empty(), "not encoded");
        };
        let back = Open::decode(&bytes);
        assert!(back.is_some_and(|b| b.kind == open.kind && b.args == open.args && b.character));
        bytes.push(0);
        assert!(Open::decode(&bytes).is_none());
        assert!(Grant::Program("bbs".into()).allows(&open.kind));
        assert!(!Grant::Program("sh".into()).allows(&open.kind));
        assert!(!Grant::Shell.allows(&Kind::Exec));
    }
}
