//! A [`SessionHost`] that runs programs, on a pseudo-terminal when one is asked for and on pipes otherwise. Dropping a program kills
//! every process of its operating-system session, so a lost connection leaves nothing behind. A process that makes a session of
//! its own (a daemon) leaves that set, as it does under SSH. Linux; needs `setsid` from util-linux.

use ham_quac::session::{Exit, Kind, Open, Output, Program, SessionHost};
use rustix::fs::{fcntl_getfl, fcntl_setfl, Mode, OFlags};
use rustix::process::{kill_process, Pid, Signal};
use rustix::pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags};
use rustix::termios::{tcgetattr, tcsetattr, tcsetwinsize, LocalModes, OptionalActions, Winsize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, Stdio};

// [@ANCHOR: ham_quac_pty_host]
/// The shell and the programs registered by name (the command and its fixed arguments).
pub struct PtyHost {
    pub shell: String,
    pub programs: HashMap<String, Vec<String>>,
}

impl SessionHost for PtyHost {
    fn open(&mut self, callsign: &str, open: &Open) -> Result<Box<dyn Program>, String> {
        let argv = match &open.kind {
            Kind::Shell => vec![self.shell.clone(), "-i".into()],
            Kind::Exec => open.args.clone(),
            Kind::Program(name) => {
                let mut argv = self.programs.get(name).ok_or("no such program")?.clone();
                argv.extend(open.args.iter().cloned());
                argv
            }
        };
        Running::start(callsign, &argv, open)
            .map(|r| Box::new(r) as Box<dyn Program>)
            .map_err(|e| e.to_string())
    }
}

fn nonblocking(fd: impl AsFd) -> std::io::Result<()> {
    let flags = fcntl_getfl(&fd)?;
    fcntl_setfl(&fd, flags | OFlags::NONBLOCK)?;
    Ok(())
}

// [@ANCHOR: ham_quac_pty_running]
struct Running {
    child: Child,
    /// Where input goes: the terminal, or the program's standard input.
    input: Option<File>,
    /// The terminal, or standard output; then standard error.
    out: [Option<File>; 2],
    terminal: bool,
    unwritten: Vec<u8>,
    exit: Option<Exit>,
    reported: bool,
}

impl Running {
    fn start(callsign: &str, argv: &[String], open: &Open) -> std::io::Result<Running> {
        // `setsid` gives the program a session of its own, which is what `drop` kills
        let mut cmd = Command::new("setsid");
        if open.terminal {
            cmd.arg("--ctty");
        }
        cmd.arg("--").args(argv);
        cmd.env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("HAMS_CALLSIGN", callsign)
            .env(
                "TERM",
                if open.term.is_empty() {
                    "dumb"
                } else {
                    &open.term
                },
            );
        let mut master = None;
        if open.terminal {
            let m = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
            grantpt(&m)?;
            unlockpt(&m)?;
            let name = ptsname(&m, Vec::new())?;
            let slave: OwnedFd = rustix::fs::open(
                name,
                OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            // line mode echoes at the client, so the terminal must not echo again
            if !open.character {
                let mut t = tcgetattr(&slave)?;
                t.local_modes.remove(LocalModes::ECHO);
                tcsetattr(&slave, OptionalActions::Now, &t)?;
            }
            tcsetwinsize(&m, size(open.cols, open.rows))?;
            let slave = File::from(slave);
            cmd.stdin(slave.try_clone()?)
                .stdout(slave.try_clone()?)
                .stderr(slave);
            master = Some(File::from(m));
        } else {
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
        }
        let mut child = cmd.spawn()?;
        // the command holds the slave side until it is dropped
        drop(cmd);
        let (input, out) = match master {
            Some(m) => (Some(m.try_clone()?), [Some(m), None]),
            None => (
                child.stdin.take().map(|p| File::from(OwnedFd::from(p))),
                [
                    child.stdout.take().map(|p| File::from(OwnedFd::from(p))),
                    child.stderr.take().map(|p| File::from(OwnedFd::from(p))),
                ],
            ),
        };
        for f in input.iter().chain(out.iter().flatten()) {
            nonblocking(f)?;
        }
        Ok(Running {
            child,
            input,
            out,
            terminal: open.terminal,
            unwritten: Vec::new(),
            exit: None,
            reported: false,
        })
    }

    fn flush(&mut self) {
        let Some(f) = self.input.as_mut() else {
            return;
        };
        while !self.unwritten.is_empty() {
            match f.write(&self.unwritten) {
                Ok(n) if n > 0 => {
                    self.unwritten.drain(..n);
                }
                _ => break,
            }
        }
    }

    /// The processes of the program's session.
    pub fn members(leader: u32) -> Vec<i32> {
        let Ok(dir) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        dir.flatten()
            .filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok())
            .filter(|pid| {
                std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| {
                    // after the name in parentheses: state, parent, group, session
                    let mut after = s.rsplit(')').next().unwrap_or("").split_whitespace();
                    let zombie = after.next() == Some("Z");
                    !zombie && after.nth(2).and_then(|v| v.parse().ok()) == Some(leader)
                })
            })
            .collect()
    }

    fn signal(&self, signal: Signal) {
        for pid in Running::members(self.child.id()) {
            if let Some(pid) = Pid::from_raw(pid) {
                // one that has just ended is no error
                let _ = kill_process(pid, signal);
            }
        }
    }
}

fn size(cols: u16, rows: u16) -> Winsize {
    Winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

impl Program for Running {
    fn input(&mut self, text: &str) {
        self.unwritten.extend_from_slice(text.as_bytes());
        self.flush();
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        if let (true, Some(f)) = (self.terminal, self.input.as_ref()) {
            // the kernel signals the foreground program
            let _ = tcsetwinsize(f, size(cols, rows));
        }
    }

    fn interrupt(&mut self) {
        if self.terminal {
            // the terminal's interrupt character, which reaches the foreground job
            self.input("\u{3}");
        } else {
            self.signal(Signal::INT);
        }
    }

    fn end_of_input(&mut self) {
        if self.terminal {
            self.input("\u{4}");
        } else {
            self.flush();
            self.input = None;
        }
    }

    fn output(&mut self, max: usize) -> Option<Output> {
        self.flush();
        if self.exit.is_none() {
            if let Ok(Some(s)) = self.child.try_wait() {
                self.exit = Some(match s.code() {
                    Some(c) => Exit::Status(u32::try_from(c).unwrap_or(0)),
                    None => Exit::Signal(u32::try_from(s.signal().unwrap_or(0)).unwrap_or(0)),
                });
            }
        }
        let mut buf = vec![0u8; max.min(4096)];
        for (i, f) in self.out.iter_mut().enumerate() {
            let Some(file) = f.as_mut() else {
                continue;
            };
            match file.read(&mut buf) {
                Ok(n) if n > 0 => {
                    buf.truncate(n);
                    return Some(if i == 0 {
                        Output::Text(buf)
                    } else {
                        Output::Error(buf)
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                // closed; a terminal reports an error once no process holds it
                _ => *f = None,
            }
        }
        // after the exit everything written has been read, though a background job may still hold the terminal
        match (self.exit, self.reported) {
            (Some(e), false) => {
                self.reported = true;
                Some(Output::Exit(e))
            }
            _ => None,
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // twice, for a process started while the first pass was reading /proc
        self.signal(Signal::KILL);
        self.signal(Signal::KILL);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
