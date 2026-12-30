// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Mercury session layer at the MFSK floor (step 10 of the native replacement): what sits between the VARA host interface
//! (`vara_host.rs`) and the carousel ARQ (`mercury_arq.rs`). It places a call (CALL, with retries), answers one (ACCEPT, with
//! retries and the late-connect fallback), hands a connected session to the carousel, ends it (DISCONNECT and its answer, the
//! drain of what is queued), and ends it alone when the peer has been silent for 240 s. Written from
//! `docs/references/MERCURY_SPEC_CAROUSEL.md` section 9 and `MERCURY_SPEC_SESSION.md`; the live check against Mercury is
//! `tools/mercury_oracle/live_diff.py`.
//!
//! Pure state: no audio, no sockets, no clock of its own. The caller feeds it decoded frames, heard patterns, "transmit
//! finished" and the time, and takes [`Act`]s (what to put on the air) and [`Host`] events (what to tell the host). By default it
//! transmits MFSK only: every frame is one 98 byte floor frame, CALL and ACCEPT say "transmits only MFSK", and the session bandwidth
//! is the 1 kHz floor's whatever the host asked for. With `set_mfsk_only(false)` (a modem that sends and decodes the OFDM modes) it
//! is the session of `MERCURY_SPEC_LADDER.md` section 9: CALLs on DATAC16 first, the start level and deafness in the ACCEPT, the
//! carousel's control on DATAC16 and its rounds on the level in use.

#![allow(dead_code)]

use crate::mercury::arq::{
    drain_budget_for, drain_estimate_ms, start_level, Carousel, Config, Mode, Out, DEAF_MFSK_TX,
    DEAF_SNR,
};
use crate::mercury::connect::{
    build_accept, build_call, callsign_crc, parse_any_minor, Connect, MINOR, TYPE_CALL2,
};
use crate::mercury::patterns::session_seed;

/// A station we call that was just heard taking another caller is left alone this long past the last proof of it (Mercury 1.9.27;
/// `MERCURY_SPEC_CONNECT.md`, "CALL held for a busy callee"), at most `RIVAL_MAX_MS` into the call, plus a spread of 0 to
/// `RIVAL_SPREAD_MS` so two callers released by the same exchange do not key together.
const RIVAL_HOLD_MS: u64 = 180_000;
const RIVAL_SPREAD_MS: u64 = 30_000;
const RIVAL_MAX_MS: u64 = 600_000;
const RIVAL_ROWS: usize = 8;

// [@ANCHOR: ham_digital_modes_mercury_rival_row]
/// One connect exchange between other stations: an ACCEPT (called station to caller) or a CALL (to the called station from the
/// caller; `caller` is 0 when its callsign could not be read). A CALL's row keeps the first frame of its run.
#[derive(Clone, Copy, Default)]
struct RivalRow {
    used: bool,
    accept: bool,
    called: u16,
    caller: u16,
    first: u64,
    last: u64,
}

/// The eight most recent such exchanges.
// [@ANCHOR: mercury_session_rivals]
#[derive(Default)]
struct Rivals {
    rows: [RivalRow; RIVAL_ROWS],
}

impl Rivals {
    // [@ANCHOR: mercury_session_rivals_heard]
    /// Remember a frame heard at `now`; the oldest row goes when a new exchange needs its place.
    fn heard(&mut self, accept: bool, called: u16, caller: u16, now: u64) {
        let mut found = None;
        let mut oldest = 0;
        for (i, r) in self.rows.iter().enumerate() {
            if r.used && r.accept == accept && r.called == called && r.caller == caller {
                found = Some(i);
                break;
            }
            if !r.used || (self.rows[oldest].used && r.last < self.rows[oldest].last) {
                oldest = i;
            }
        }
        let i = found.unwrap_or(oldest);
        if found.is_none() {
            self.rows[i] = RivalRow {
                used: true,
                accept,
                called,
                caller,
                ..RivalRow::default()
            };
        }
        let r = &mut self.rows[i];
        if r.first == 0 || now >= r.last + RIVAL_HOLD_MS {
            r.first = now;
        }
        r.last = now;
    }

    // [@ANCHOR: mercury_session_rivals_seen]
    /// The latest proof that the station with this check is taking another caller (0: none): its own exchange (it ACCEPTs, CALLs or
    /// is ACCEPTed) at its latest frame, or a third station's CALL to it at the first CALL of that run.
    fn seen(&self, crc: u16) -> u64 {
        let mut best = 0;
        for r in self.rows.iter().filter(|r| r.used) {
            let own = if r.accept {
                r.called == crc || r.caller == crc
            } else {
                r.caller != 0 && r.caller == crc
            };
            let called = !r.accept && r.called == crc && !own;
            let at = if own {
                r.last
            } else if called {
                r.first
            } else {
                0
            };
            if at != 0 && at > best {
                best = at;
            }
        }
        best
    }
}

/// Air time of one floor frame, ms.
const FLOOR_AIR_MS: u64 = 13_500;
/// A reply goes out this long after what it answers (the peer's keydown has ended and its radio is back on receive).
const GUARD_MS: u64 = 700;
/// Silence, ms, after which a CALL is repeated: one floor frame and 10.5 s for the answer.
const CALL_INTERVAL_MS: u64 = FLOOR_AIR_MS + 10_500;
/// ...after a CALL whose ACCEPT comes on DATAC16.
const CALL_INTERVAL_CTL_MS: u64 = 8_000;
/// How long the called station listens after an ACCEPT on DATAC16 for the caller's first frame.
const ACCEPT_WINDOW_CTL_MS: u64 = 9_000;
/// The SNR below which a station is taken to hear its peer below the control mode, dB.
const DEAF_BELOW_DB: f32 = -7.0;
/// The top level of a 2300 Hz session.
const TOP_LEVEL: usize = 6;
/// How long the called station listens after an ACCEPT for the caller's first frame.
const ACCEPT_WINDOW_MS: u64 = 26_000;
/// The wait between the called station's ACCEPT retries once the window has closed.
const ACCEPT_REPEAT_MS: u64 = 8_000;
/// How long after its last ACCEPT the called station still holds the host's attention (PENDING) for a late caller.
const ACCEPT_HOLD_MS: u64 = 90_000;
/// Nothing decoded from the peer for this long ends the session locally.
const PEER_LOST_MS: u64 = 240_000;
/// Silence after which a DISCONNECT is not worth repeating.
const PEER_QUIET_MS: u64 = 120_000;
/// No new CALL after this long of calling.
const CALL_MAX_MS: u64 = 300_000;
/// The least a held-back DISCONNECT waits for what is queued to be delivered.
const DRAIN_MIN_MS: u64 = 45_000;
/// The callee's wait for its DISCONNECT to get out in a slot and be answered.
const END_WAIT_MS: u64 = 180_000;
/// A DISCONNECT is repeated after this long without an answer, twice at most.
const DISC_INTERVAL_MS: u64 = 18_000;
/// The DISCONNECT's repeat interval on the 500 Hz MFSK (its frame is 27 000 on the air).
const DISC_INTERVAL_N32_MS: u64 = 32_000;
/// Wider than 500 Hz, the 500 Hz MFSK also carries CALLs (Mercury's `arq:call_mfsk500`, on by default; `MERCURY_SPEC_SESSION.md`).
const CALL_MFSK500: bool = true;

/// A bandwidth as the session uses it: 500, 2300 or 2750 Hz (anything else is 2300).
// [@ANCHOR: mercury_session_norm_bw]
fn norm_bw(bw: u32) -> u32 {
    if bw == 500 || bw == 2750 {
        bw
    } else {
        2300
    }
}

/// The MFSK floor of a bandwidth: the 500 Hz MFSK at 500 Hz, else the 1 kHz floor.
// [@ANCHOR: mercury_session_floor_of]
fn floor_of(bw: u32) -> Mode {
    if norm_bw(bw) == 500 {
        Mode::MfskN32
    } else {
        Mode::Mfsk
    }
}
const DISC_RETRIES: u32 = 2;
/// How long a hang-up takes in the mode in use: the held-back wait for what is queued (the carousel's estimate of the time to deliver
/// `queued` bytes at rung `level`, at most the session's own drain deadline), the guard, the DISCONNECT frame (a floor frame) and the
/// wait for its answer before a repeat. A rung or a queue that is not known counts as the slowest case: the whole drain deadline.
/// The relay's host waits at least this long for DISCONNECTED (`vara_stream.rs`).
// [@ANCHOR: mercury_session_hangup_ms]
pub fn hangup_ms(level: Option<usize>, queued: Option<usize>) -> u64 {
    let deadline = DRAIN_MIN_MS.max(drain_budget_for(FLOOR_AIR_MS));
    let drain = match (level.filter(|l| *l < 7), queued) {
        (Some(lv), Some(q)) => drain_estimate_ms(FLOOR_AIR_MS, lv, q).min(deadline),
        _ => deadline,
    };
    drain + GUARD_MS + FLOOR_AIR_MS + DISC_INTERVAL_MS
}
const CALL_RETRIES: u32 = 4;
const ACCEPT_RETRIES: u32 = 4;
/// A CALL decoded later than this after it ended is too old to answer.
const CALL_LATE_MS: u64 = 4_500;
/// The longest a DISCONNECT is held back for a busy channel or the peer's slots.
const DEFER_STEP_MS: u64 = 500;
const DEFER_MAX: u32 = 90;

/// A frame to send: its payload bytes (the mode's payload size), the CRC seed it goes under (0: plain), the silence before it and
/// its mode.
// [@ANCHOR: mercury_session_tx_frame]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TxFrame {
    pub bytes: Vec<u8>,
    pub seed: u16,
    pub gap_ms: u32,
    pub mode: Mode,
}

/// How a CALL or ACCEPT was heard: its carrier, my SNR reading of it, and whether its sender transmits only MFSK.
// [@ANCHOR: mercury_session_heard]
#[derive(Clone, Copy, Debug)]
struct Heard {
    mode: Mode,
    snr: Option<f32>,
    tx_mfsk_only: bool,
    /// The bandwidth the CALL or ACCEPT carries.
    bw: u32,
}

/// What an ACCEPT says of the session: the level the caller's rounds start on, whether the callee hears the caller below the
/// control mode, and the callee's reading of the CALL.
// [@ANCHOR: mercury_session_peer]
#[derive(Clone, Copy, Debug)]
struct Peer {
    start_rung: u8,
    control_deaf: bool,
    snr_db: Option<f32>,
}

/// What the session wants put on the air. The caller reports `on_tx_done` when it has been sent.
// [@ANCHOR: mercury_session_act]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Key and send these frames back to back.
    Tx(Vec<TxFrame>),
    /// Key and send an ACK (0) or BREAK (1) pattern of the session's.
    Pattern(u8),
}

/// What the session tells the host.
// [@ANCHOR: mercury_session_host]
#[derive(Clone, Debug, PartialEq)]
pub enum Host {
    Connected {
        caller: String,
        called: String,
        /// The session bandwidth (Hz), what `CONNECTED` reports.
        bw: u32,
        /// The signal to noise ratio of the call heard (the answerer only), what `SN` reports.
        snr: Option<f32>,
    },
    Disconnected,
    Pending,
    CancelPending,
    /// Bytes received in the session.
    Rx(Vec<u8>),
    /// Bytes of the host's the peer has not yet confirmed.
    Buffer(usize),
    /// A `BITRATE` line while calling, for a CALL on `mode`: `keyed` the modem's own line as an MFSK CALL goes on the air, else the
    /// progress line (first CALL, then every `CALL_PROGRESS_MS`).
    CallBitrate {
        mode: Mode,
        keyed: bool,
    },
}

/// While calling, the host hears a line at least this often (Mercury's `ARQ_CALL_PROGRESS_MS`), so its idle timer does not run out.
const CALL_PROGRESS_MS: u64 = 20_000;

/// The session's state: idle, calling, answering a call, listening on after the ACCEPTs, connected, ending, or answering the peer's DISCONNECT.
// [@ANCHOR: mercury_session_state]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum St {
    Idle,
    Calling,
    Accepting,
    /// ACCEPTs spent, still listening for a caller that took one.
    Fallback,
    Connected,
    /// Our DISCONNECT is going out or waiting for its answer.
    Disconnecting,
    /// The peer's DISCONNECT is being answered with a pattern.
    Replying,
}

/// What is on the air: a CALL, an ACCEPT, a DISCONNECT, the pattern answering a DISCONNECT, or the carousel's keydown or pattern.
// [@ANCHOR: mercury_session_tx_kind]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tx {
    Call,
    Accept,
    Disc,
    Reply,
    Car,
}

/// The settings the host can change that the session uses.
// [@ANCHOR: mercury_session_settings]
#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub mycall: String,
    pub secondary: Vec<String>,
    pub listen: bool,
    /// CALL retries (0: the default, 4).
    pub retries: u32,
    /// The station's bandwidth (Hz): 500, 2300 or 2750; 0 or anything else is 2300.
    pub bw: u32,
}

/// One end of a Mercury session at the floor.
// [@ANCHOR: mercury_session_session]
pub struct Session {
    cfg: Settings,
    st: St,
    remote: String,
    local: String,
    session: u8,
    nonce: u16,
    seed: u16,
    caller: bool,
    car: Option<Carousel>,
    retries_left: u32,
    deadline: u64,
    started: u64,
    tx: Option<Tx>,
    accept_pending: bool,
    last_accept_end: u64,
    hold_until: u64,
    last_rx: u64,
    keyed: u8,
    defer: u32,
    /// Bytes the host wrote that the peer has not confirmed.
    unconfirmed: usize,
    /// Bytes written before a session was up.
    held: Vec<u8>,
    /// The host hung up and what is queued is being delivered first; the end of the wait.
    draining: Option<u64>,
    abort: bool,
    disc_sent: bool,
    /// The callee's DISCONNECT waits for a slot until this time.
    end_deadline: u64,
    /// The session we gave up calling, to answer a late ACCEPT with a DISCONNECT.
    stale: Option<u8>,
    /// The reply being sent is a DISCONNECT frame to a stale ACCEPT, not a pattern.
    stale_reply: bool,
    rng: u64,
    /// The connect exchanges of other stations heard (the CALL hold).
    rivals: Rivals,
    /// When our last transmission ended.
    tx_end: u64,
    acts: Vec<Act>,
    host: Vec<Host>,
    /// This station transmits only MFSK (the default).
    mfsk_only: bool,
    /// CALLs sent in this call, and the carrier of the last one.
    calls_sent: u32,
    call_mode: Mode,
    /// When the next calling progress line is due (0: none).
    progress_due: u64,
    /// The callee: the carrier the CALL came on (its ACCEPT goes there).
    call_rx_mode: Mode,
    /// The callee: the start level it names in its ACCEPT, how it hears the caller's control, and its reading of the CALL.
    car_level: usize,
    car_deaf: u8,
    car_snr: Option<f32>,
    /// The mode the carousel listens on for the peer's data.
    listen: Mode,
    /// The session bandwidth (Hz) once a CALL or ACCEPT has set it, and the session's floor (the 500 Hz MFSK at 500 Hz or when the
    /// ACCEPT went on it, else the 1 kHz floor).
    bw: u32,
    floor: Mode,
}

impl Session {
    /// A session with no settings; `entropy` seeds the session ids and nonces.
    // [@ANCHOR: mercury_session_new]
    pub fn new(entropy: u64) -> Session {
        Session {
            cfg: Settings::default(),
            st: St::Idle,
            remote: String::new(),
            local: String::new(),
            session: 0,
            nonce: 0,
            seed: 0,
            caller: false,
            car: None,
            retries_left: 0,
            deadline: 0,
            started: 0,
            tx: None,
            accept_pending: false,
            last_accept_end: 0,
            hold_until: 0,
            last_rx: 0,
            keyed: 0,
            defer: 0,
            unconfirmed: 0,
            held: Vec::new(),
            draining: None,
            abort: false,
            disc_sent: false,
            end_deadline: 0,
            stale: None,
            stale_reply: false,
            rng: entropy | 1,
            rivals: Rivals::default(),
            tx_end: 0,
            acts: Vec::new(),
            host: Vec::new(),
            mfsk_only: true,
            calls_sent: 0,
            call_mode: Mode::Mfsk,
            progress_due: 0,
            call_rx_mode: Mode::Mfsk,
            car_level: 0,
            car_deaf: 0,
            car_snr: None,
            listen: Mode::Mfsk,
            bw: 2300,
            floor: Mode::Mfsk,
        }
    }

    /// Whether this station transmits only MFSK (the default) or also the OFDM modes (a modem that sends and decodes them).
    // [@ANCHOR: mercury_session_set_mfsk_only]
    pub fn set_mfsk_only(&mut self, on: bool) {
        self.mfsk_only = on;
    }

    /// The session's MFSK floor: the 500 Hz MFSK in a session on it (its patterns go in that geometry), else the 1 kHz floor.
    // [@ANCHOR: mercury_session_floor]
    pub fn floor(&self) -> Mode {
        self.floor
    }

    /// The mode the payload decoder should listen on for the peer's data (control frames come on DATAC16 as well).
    // [@ANCHOR: mercury_session_listen_mode]
    pub fn listen_mode(&self) -> Mode {
        self.listen
    }

    /// The next pseudo-random number (xorshift64).
    // [@ANCHOR: mercury_session_rand]
    fn rand(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    /// The host's settings.
    // [@ANCHOR: mercury_session_set]
    pub fn set(&mut self, s: Settings) {
        self.cfg = s;
    }

    /// The CRC seed frames of this session carry, 0 when there is none (the receiver tries it, and the plain check as well).
    // [@ANCHOR: mercury_session_seed]
    pub fn seed(&self) -> u16 {
        self.seed
    }

    /// Whether a session is up.
    // [@ANCHOR: mercury_session_is_connected]
    pub fn is_connected(&self) -> bool {
        self.st == St::Connected
    }

    /// Whether nothing is going on: no call, no session, no teardown.
    // [@ANCHOR: mercury_session_is_idle]
    pub fn is_idle(&self) -> bool {
        self.st == St::Idle
    }

    /// Whether the transmitter is in use for the session.
    // [@ANCHOR: mercury_session_transmitting]
    pub fn transmitting(&self) -> bool {
        self.tx.is_some()
    }

    /// Takes what the session wants done since the last call.
    // [@ANCHOR: mercury_session_take]
    pub fn take(&mut self) -> (Vec<Act>, Vec<Host>) {
        (
            std::mem::take(&mut self.acts),
            std::mem::take(&mut self.host),
        )
    }

    /// Whether a pattern can come now (the detector runs only then).
    // [@ANCHOR: mercury_session_expect_pattern]
    pub fn expect_pattern(&self) -> bool {
        if self.tx.is_some() {
            return false;
        }
        match self.st {
            St::Disconnecting => self.disc_sent,
            St::Connected => self.car.as_ref().is_some_and(|c| c.expect_pattern()),
            _ => false,
        }
    }

    /// The earliest time the session wants `tick` called.
    // [@ANCHOR: mercury_session_next_deadline]
    pub fn next_deadline(&self) -> Option<u64> {
        let mut d = (self.deadline != 0).then_some(self.deadline);
        let mut min = |t: Option<u64>| {
            if let Some(t) = t {
                d = Some(d.map_or(t, |x| x.min(t)));
            }
        };
        if let Some(c) = &self.car {
            min(c.next_deadline());
        }
        if self.st == St::Connected {
            min(Some(self.last_rx + PEER_LOST_MS));
            min(self.draining);
        }
        d
    }

    /// What the channel carries now (0 nothing, 1 sync, 2 preamble, 3 NAV, 4 busy), for the carousel's carrier sense.
    // [@ANCHOR: mercury_session_carrier]
    pub fn carrier(&mut self, keyed: u8) {
        self.keyed = keyed;
        if let Some(c) = self.car.as_mut() {
            c.keyed = keyed;
        }
    }

    /// A frame padded with zeros to the payload of `mode` (98 bytes on MFSK, 14 on DATAC16).
    // [@ANCHOR: mercury_session_pad]
    fn pad(frame: &[u8], mode: Mode) -> Vec<u8> {
        let mut v = frame.to_vec();
        v.resize(mode.payload().max(v.len()), 0);
        v
    }

    /// Sends one frame with the plain check (CALL, ACCEPT, DISCONNECT) on `mode`, padded to its payload.
    // [@ANCHOR: mercury_session_send_plain]
    fn send_plain(&mut self, kind: Tx, frame: &[u8], mode: Mode) {
        self.tx = Some(kind);
        self.acts.push(Act::Tx(vec![TxFrame {
            bytes: Session::pad(frame, mode),
            seed: 0,
            gap_ms: 0,
            mode,
        }]));
    }

    /// The mode of the session's own control frames (DISCONNECT): the floor when I transmit only MFSK or the peer hears me below
    /// the control mode, else DATAC16; after the lost-peer watchdog always DATAC16, where the peer always listens.
    // [@ANCHOR: mercury_session_ctl_mode]
    fn ctl_mode(&self, lost: bool) -> Mode {
        if self.mfsk_only {
            return self.floor;
        }
        if lost {
            return Mode::Datac16;
        }
        if self.car.as_ref().is_some_and(|c| c.peer_ctl_deaf()) {
            self.floor
        } else {
            Mode::Datac16
        }
    }

    /// The DISCONNECT's repeat interval on the mode it goes on.
    // [@ANCHOR: mercury_session_disc_interval]
    fn disc_interval(&self) -> u64 {
        if self.ctl_mode(false) == Mode::MfskN32 {
            DISC_INTERVAL_N32_MS
        } else {
            DISC_INTERVAL_MS
        }
    }

    /// The 8 byte DISCONNECT: type 0, subtype 4, our session id; byte 6 is the SNR (not measured: 0).
    // [@ANCHOR: mercury_session_disconnect_frame]
    fn disconnect_frame(&self) -> [u8; 8] {
        let mut f = [0u8; 8];
        f[1] = 4;
        f[3] = self.session;
        f
    }

    /// Sends the session's DISCONNECT frame.
    // [@ANCHOR: mercury_session_send_disconnect]
    fn send_disconnect(&mut self) {
        self.send_disconnect_on(false);
    }

    /// Sends the session's DISCONNECT frame; `lost`: after the lost-peer watchdog.
    // [@ANCHOR: mercury_session_send_disconnect_on]
    fn send_disconnect_on(&mut self, lost: bool) {
        let f = self.disconnect_frame();
        self.disc_sent = true;
        let mode = self.ctl_mode(lost);
        self.send_plain(Tx::Disc, &f, mode);
    }

    /// Back to idle; the host hears it ended unless `quiet`.
    // [@ANCHOR: mercury_session_ended]
    fn ended(&mut self, quiet: bool) {
        if !quiet {
            self.host.push(Host::Disconnected);
        }
        self.st = St::Idle;
        self.car = None;
        self.seed = 0;
        self.listen = Mode::Mfsk;
        self.bw = 2300;
        self.floor = Mode::Mfsk;
        self.deadline = 0;
        self.progress_due = 0;
        self.draining = None;
        self.abort = false;
        self.disc_sent = false;
        self.accept_pending = false;
        self.stale_reply = false;
        self.unconfirmed = 0;
        self.held.clear();
        self.defer = 0;
    }

    /// Whether `crc` is the check of one of our callsigns; the one it is.
    // [@ANCHOR: mercury_session_dialed]
    fn dialed(&self, crc: u16) -> Option<String> {
        std::iter::once(&self.cfg.mycall)
            .chain(self.cfg.secondary.iter())
            .find(|c| !c.is_empty() && callsign_crc(c) == crc)
            .cloned()
    }

    // ---- the host's requests ------------------------------------------------------------------------------------------

    /// CONNECT: place a call to `theircall`.
    // [@ANCHOR: mercury_session_connect]
    pub fn connect(&mut self, now: u64, theircall: &str) {
        if self.st != St::Idle && self.st != St::Fallback {
            return;
        }
        if self.st == St::Fallback {
            self.ended(true);
            self.host.push(Host::CancelPending);
        }
        self.remote = theircall.to_ascii_uppercase();
        self.local = self.cfg.mycall.to_ascii_uppercase();
        // 2..126, even: the low bit is the encryption offer, which we never make
        self.session = (((self.rand() % 63) + 1) << 1) as u8;
        self.retries_left = if self.cfg.retries == 0 {
            CALL_RETRIES
        } else {
            self.cfg.retries
        };
        self.caller = true;
        self.started = now;
        self.st = St::Calling;
        self.calls_sent = 0;
        if let Some(until) = self.rival_hold(now) {
            // the station called is taking another caller: the first CALL waits (tick_calling sends it)
            self.deadline = until.min(self.started + CALL_MAX_MS);
        } else {
            self.send_call(now);
        }
        self.call_progress(now);
    }

    /// Until when the station we call holds our CALLs, taking another caller (None: not at all): `RIVAL_HOLD_MS` past the last proof
    /// of it, at most `RIVAL_MAX_MS` into the call, then this call's share of the spread.
    // [@ANCHOR: mercury_session_rival_hold]
    fn rival_hold(&self, now: u64) -> Option<u64> {
        let at = self.rivals.seen(callsign_crc(&self.remote));
        if at == 0 {
            return None;
        }
        let until = (at + RIVAL_HOLD_MS).min(self.started + RIVAL_MAX_MS) + self.rival_spread();
        (now < until).then_some(until)
    }

    /// This call's share of the spread: from our callsign and the call's start, the same at every look.
    // [@ANCHOR: mercury_session_rival_spread]
    fn rival_spread(&self) -> u64 {
        let mut x =
            self.started ^ (u64::from(callsign_crc(&self.local)) << 40) ^ 0x9E37_79B9_7F4A_7C15;
        x ^= x >> 30;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 27;
        x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^= x >> 31;
        x % (RIVAL_SPREAD_MS + 1)
    }

    /// The host's `BITRATE` line while calling: due on the first CALL and every `CALL_PROGRESS_MS` after, for the carrier of the CALL
    /// out last.
    // [@ANCHOR: mercury_session_call_progress]
    pub fn call_progress(&mut self, now: u64) {
        if self.st != St::Calling {
            self.progress_due = 0;
            return;
        }
        if self.progress_due != 0 && now < self.progress_due {
            return;
        }
        self.progress_due = now + CALL_PROGRESS_MS;
        self.host.push(Host::CallBitrate {
            mode: self.call_mode,
            keyed: false,
        });
    }

    /// The CALLs that go on DATAC16 before the floor: half the retries, 2 to 4 (none from a station that transmits only MFSK).
    // [@ANCHOR: mercury_session_fast_calls]
    fn fast_calls(&self) -> u32 {
        if self.mfsk_only {
            return 0;
        }
        let r = if self.cfg.retries == 0 {
            CALL_RETRIES
        } else {
            self.cfg.retries
        };
        (r / 2).clamp(2, 4)
    }

    /// Sends a CALL (on DATAC16 for the first few, then the floor) and arms the repeat one call interval later.
    // [@ANCHOR: mercury_session_send_call]
    fn send_call(&mut self, now: u64) {
        let mode = self.call_carrier();
        match build_call(
            self.session,
            &self.local,
            &self.remote,
            norm_bw(self.cfg.bw),
            self.mfsk_only,
        ) {
            Some(f) => self.send_plain(Tx::Call, &f, mode),
            None => {
                self.ended(false);
                return;
            }
        }
        self.calls_sent += 1;
        self.call_mode = mode;
        if mode.is_mfsk() {
            // the modem reports every payload mode it keys; the control mode it never does
            self.host.push(Host::CallBitrate { mode, keyed: true });
        }
        self.deadline = now + self.call_interval();
    }

    /// The carrier of the next CALL (`MERCURY_SPEC_SESSION.md`, the 500 Hz MFSK): DATAC16 for the fast CALLs, then the floor of my
    /// bandwidth and DATAC16 in turn at 500 Hz (only the floor from a station that transmits only MFSK), and wider the floor and the
    /// 500 Hz MFSK (floor, 500, 500, ...).
    // [@ANCHOR: mercury_session_call_carrier]
    fn call_carrier(&self) -> Mode {
        let fast = self.fast_calls();
        if self.calls_sent < fast {
            return Mode::Datac16;
        }
        let floor = floor_of(self.cfg.bw);
        let n = self.calls_sent - fast;
        if floor == Mode::MfskN32 || !CALL_MFSK500 {
            if self.mfsk_only || n.is_multiple_of(2) {
                floor
            } else {
                Mode::Datac16
            }
        } else if n.is_multiple_of(3) {
            floor
        } else {
            Mode::MfskN32
        }
    }

    /// The wait after a CALL for its ACCEPT: the interval of the carrier the ACCEPT may come back on (the CALL's own when it is MFSK or
    /// one of the first two, else my bandwidth's floor): an MFSK frame and 10.5 s, or DATAC16's 8 s.
    // [@ANCHOR: mercury_session_call_interval]
    fn call_interval(&self) -> u64 {
        let answer = if self.call_mode.is_mfsk() || self.calls_sent < 2 {
            self.call_mode
        } else {
            floor_of(self.cfg.bw)
        };
        if answer.is_mfsk() {
            answer.air_ms() + CALL_INTERVAL_MS - FLOOR_AIR_MS
        } else {
            CALL_INTERVAL_CTL_MS
        }
    }

    /// Bytes from the host's data port.
    // [@ANCHOR: mercury_session_app_write]
    pub fn app_write(&mut self, now: u64, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let Some(c) = self.car.as_mut().filter(|_| self.st == St::Connected) else {
            self.held.extend_from_slice(bytes);
            self.unconfirmed += bytes.len();
            self.host.push(Host::Buffer(self.unconfirmed));
            return;
        };
        c.app_write(bytes);
        c.on_app_data(now);
        self.unconfirmed += bytes.len();
        self.host.push(Host::Buffer(self.unconfirmed));
        self.pump(now);
    }

    /// DISCONNECT (or ABORT): end the session, after delivering what is queued unless `abort`.
    // [@ANCHOR: mercury_session_request_disconnect]
    pub fn disconnect(&mut self, now: u64, abort: bool) {
        match self.st {
            St::Calling | St::Accepting => {
                if self.st == St::Accepting {
                    self.host.push(Host::CancelPending);
                }
                self.stale = (self.st == St::Calling).then_some(self.session);
                self.ended(false);
            }
            St::Fallback => {
                self.ended(true);
                self.host.push(Host::CancelPending);
            }
            St::Connected => {
                if abort {
                    self.abort = true;
                    self.begin_disconnect(now, 0);
                } else if self.draining.is_none() {
                    let c = self.car.as_mut().unwrap();
                    let quiet = now >= self.last_rx + PEER_QUIET_MS;
                    if (!c.is_drained() || self.tx.is_some()) && !quiet {
                        c.wish_end();
                        self.draining = Some(now + DRAIN_MIN_MS.max(c.drain_budget_ms()));
                    } else {
                        self.begin_disconnect(now, DISC_RETRIES);
                    }
                } else {
                    // a second hang-up while draining ends it now
                    self.begin_disconnect(now, DISC_RETRIES);
                }
            }
            _ => {}
        }
    }

    /// Starts the end of a connected session: the caller sends its DISCONNECT after a guard, the callee asks the carousel for a slot.
    // [@ANCHOR: mercury_session_begin_disconnect]
    fn begin_disconnect(&mut self, now: u64, retries: u32) {
        if self.st != St::Connected {
            return;
        }
        self.draining = None;
        self.retries_left = retries;
        self.st = St::Disconnecting;
        self.disc_sent = false;
        self.defer = 0;
        if self.caller {
            self.deadline = now + GUARD_MS;
        } else {
            self.end_deadline = now + END_WAIT_MS;
            self.deadline = self.end_deadline;
            if let Some(c) = self.car.as_mut() {
                c.request_end();
            }
            if now >= self.last_rx + PEER_QUIET_MS {
                // no slot of the caller's is coming: out of turn
                self.deadline = now;
            }
        }
    }

    // ---- what is heard --------------------------------------------------------------------------------------------------

    /// A frame of `mode` decoded `age_ms` after it ended, with its SNR reading (`snr_db`, 0: none). `seeded` says its check held with
    /// the session's seed (else it is a plain frame).
    // [@ANCHOR: mercury_session_on_frame]
    pub fn on_frame(
        &mut self,
        now: u64,
        bytes: &[u8],
        age_ms: u64,
        seeded: bool,
        mode: Mode,
        snr_db: f32,
    ) {
        let snr = (snr_db != 0.0 && !snr_db.is_nan()).then_some(snr_db);
        if seeded {
            self.on_session_frame(now, bytes, age_ms, mode, snr_db);
        } else if bytes.len() >= 8 && bytes[0] >> 5 == 0 && bytes[1] == 4 {
            self.on_disconnect(now, bytes[3]);
        } else if let Some(c) = parse_any_minor(bytes) {
            match c {
                Connect::Call {
                    session,
                    called_crc,
                    caller,
                    tx_mfsk_only,
                    bw_hz,
                    minor,
                    ..
                } => {
                    if self.dialed(called_crc).is_none() {
                        // a third station's CALL to another: news for a CALL of ours to either (any minor)
                        self.rivals
                            .heard(false, called_crc, callsign_crc(&caller), now);
                    }
                    if minor < MINOR {
                        // Mercury 1.9.20 to 1.9.26: the versions do not connect, the CALL is not answered
                        return;
                    }
                    let heard = Heard {
                        mode,
                        snr,
                        tx_mfsk_only,
                        bw: bw_hz,
                    };
                    self.on_call(now, age_ms, session, called_crc, caller, heard)
                }
                Connect::Accept {
                    session,
                    caller_crc,
                    called_crc,
                    nonce,
                    start_rung,
                    control_deaf,
                    snr_db,
                    tx_mfsk_only,
                    bw_hz,
                    minor,
                    crypto,
                } => {
                    if minor < MINOR {
                        // the station we called answers from a minor we do not connect to: no CALL of ours ever will
                        if self.st == St::Calling
                            && session == self.session
                            && called_crc == callsign_crc(&self.remote)
                        {
                            self.ended(false);
                        }
                        return;
                    }
                    if self.dialed(caller_crc).is_none() {
                        self.rivals.heard(true, called_crc, caller_crc, now);
                    }
                    if crypto {
                        // takes an offer we never made (the offer is the session id's low bit): not an ACCEPT of ours
                        return;
                    }
                    let heard = Heard {
                        mode,
                        snr,
                        tx_mfsk_only,
                        bw: bw_hz,
                    };
                    let peer = Peer {
                        start_rung,
                        control_deaf,
                        snr_db: snr_db.map(|d| d as f32),
                    };
                    self.on_accept(now, session, (caller_crc, called_crc), nonce, peer, heard)
                }
            }
        } else if bytes.len() >= 14 && bytes[0] >> 5 == TYPE_CALL2 && bytes[1] & 0x80 == 0 {
            // a CALL whose caller cannot be read (another protocol version): still news that the station it names is called
            let called = u16::from_le_bytes([bytes[2], bytes[3]]);
            if self.dialed(called).is_none() {
                self.rivals.heard(false, called, 0, now);
            }
        }
    }

    /// A frame whose check held with the session seed: it completes a callee's connect, and otherwise goes to the carousel.
    // [@ANCHOR: mercury_session_on_session_frame]
    fn on_session_frame(&mut self, now: u64, bytes: &[u8], age_ms: u64, mode: Mode, snr_db: f32) {
        match self.st {
            St::Accepting | St::Fallback => {
                if self.seed == 0 {
                    return;
                }
                self.connect_callee(now);
                self.on_session_frame(now, bytes, age_ms, mode, snr_db);
            }
            St::Connected => self.on_car_frame(now, bytes, age_ms, mode, snr_db),
            St::Disconnecting if !self.caller && self.car.is_some() => {
                self.on_car_frame(now, bytes, age_ms, mode, snr_db)
            }
            _ => {}
        }
    }

    /// Gives a seeded frame to the carousel and ends the session if the carousel says the peer's application has hung up and all is delivered,
    /// or at once (an abort) when a block failed its decode or check and the carousel can no longer be trusted.
    // [@ANCHOR: mercury_session_on_car_frame]
    fn on_car_frame(&mut self, now: u64, bytes: &[u8], age_ms: u64, mode: Mode, snr_db: f32) {
        self.last_rx = now;
        let end = self.car.as_mut().unwrap().on_frame(
            now,
            bytes,
            age_ms,
            mode,
            mode.is_control(),
            snr_db,
        );
        self.pump(now);
        if self.car.as_ref().is_some_and(|c| c.failed().is_some()) {
            // a block failed to decode or its check: nothing more is delivered, so the session ends (as an ABORT)
            self.disconnect(now, true);
            return;
        }
        if self.st == St::Connected {
            let drained = self.car.as_ref().unwrap().is_drained();
            if (self.draining.is_some() || end) && drained && self.tx.is_none() {
                self.begin_disconnect(now, DISC_RETRIES);
            }
        }
    }

    /// The callee hears the caller's first session frame: CONNECTED to the host and the carousel starts.
    // [@ANCHOR: mercury_session_connect_callee]
    fn connect_callee(&mut self, now: u64) {
        let cfg = if self.mfsk_only {
            Config::floor_only(false, self.floor.air_ms(), u32::from(self.seed), 0)
        } else {
            Config {
                master: false,
                bw_hz: self.bw,
                floor_n32: self.floor == Mode::MfskN32,
                block_key: u32::from(self.seed),
                max_keydown_ms: 0,
                rx_level: self.car_level,
                tx_level: -1,
                max_level: TOP_LEVEL,
                deaf: self.car_deaf,
                peer_deaf: 0,
                my_snr: self.car_snr.unwrap_or(0.0),
                peer_snr: 0.0,
            }
        };
        let mut c = Carousel::new(&cfg);
        c.start(now);
        c.keyed = self.keyed;
        self.car = Some(c);
        self.st = St::Connected;
        self.deadline = 0;
        self.last_rx = now;
        self.host.push(Host::Connected {
            caller: self.remote.clone(),
            called: self.local.clone(),
            bw: self.bw,
            snr: self.car_snr,
        });
        self.start_held(now);
    }

    /// Gives the carousel the bytes the host wrote before the session was up.
    // [@ANCHOR: mercury_session_start_held]
    fn start_held(&mut self, now: u64) {
        if !self.held.is_empty() {
            let h = std::mem::take(&mut self.held);
            let c = self.car.as_mut().unwrap();
            c.app_write(&h);
            c.on_app_data(now);
            self.pump(now);
        }
    }

    /// An ACCEPT: it connects a caller whose session id and callsign checks match, and a late one for a call given up is answered by a DISCONNECT.
    // [@ANCHOR: mercury_session_on_accept]
    fn on_accept(
        &mut self,
        now: u64,
        session: u8,
        (caller_crc, called_crc): (u16, u16),
        nonce: u16,
        peer: Peer,
        heard: Heard,
    ) {
        if self.st == St::Idle && self.stale == Some(session) {
            // the call we gave up: tell the callee to stop answering it
            self.session = session;
            self.st = St::Replying;
            self.stale_reply = true;
            self.stale = None;
            self.deadline = now + GUARD_MS;
            return;
        }
        if self.st != St::Calling
            || session != self.session
            || called_crc != callsign_crc(&self.remote)
            || caller_crc != callsign_crc(&self.local)
        {
            return;
        }
        let piece = if peer.start_rung == 0 { 23 } else { 24 };
        self.nonce = nonce;
        self.seed = session_seed(session, nonce, piece, &self.local, &self.remote);
        // the session bandwidth is the ACCEPT's; its floor the 500 Hz MFSK at 500 Hz or when the ACCEPT came on it
        self.bw = norm_bw(heard.bw);
        self.call_rx_mode = heard.mode;
        self.floor = if heard.mode == Mode::MfskN32 {
            Mode::MfskN32
        } else {
            floor_of(self.bw)
        };
        let cfg = if self.mfsk_only {
            Config::floor_only(true, self.floor.air_ms(), u32::from(self.seed), 0)
        } else {
            // MERCURY_SPEC_LADDER.md section 9, the caller on ACCEPT
            let deaf = if heard.tx_mfsk_only {
                DEAF_MFSK_TX
            } else if heard.snr.is_some_and(|r| r < DEAF_BELOW_DB)
                || (heard.mode.is_mfsk() && self.call_mode.is_mfsk())
            {
                DEAF_SNR
            } else {
                0
            };
            let rx_level = if deaf != 0 {
                0
            } else {
                heard.snr.map_or(0, |r| start_level(r).min(TOP_LEVEL))
            };
            Config {
                master: true,
                bw_hz: self.bw,
                floor_n32: self.floor == Mode::MfskN32,
                block_key: u32::from(self.seed),
                max_keydown_ms: 0,
                rx_level,
                tx_level: if peer.control_deaf {
                    0
                } else {
                    (peer.start_rung as usize).min(TOP_LEVEL) as i32
                },
                max_level: TOP_LEVEL,
                deaf,
                peer_deaf: peer.control_deaf as u8,
                my_snr: heard.snr.unwrap_or(0.0),
                peer_snr: peer.snr_db.unwrap_or(0.0),
            }
        };
        let mut c = Carousel::new(&cfg);
        c.start(now);
        c.keyed = self.keyed;
        self.car = Some(c);
        self.st = St::Connected;
        self.deadline = 0;
        self.last_rx = now;
        self.host.push(Host::Connected {
            caller: self.local.clone(),
            called: self.remote.clone(),
            bw: self.bw,
            snr: None,
        });
        self.start_held(now);
        self.pump(now);
    }

    /// A CALL: answered (PENDING to the host, an ACCEPT a guard later) when it is for one of our callsigns and we listen; a repeat re-arms the retries.
    // [@ANCHOR: mercury_session_on_call]
    fn on_call(
        &mut self,
        now: u64,
        age_ms: u64,
        session: u8,
        called_crc: u16,
        caller: String,
        heard: Heard,
    ) {
        let Some(dialed) = self.dialed(called_crc) else {
            return;
        };
        if self.mfsk_only && !heard.mode.is_mfsk() {
            // a station that transmits only MFSK answers the caller's next CALL, on the floor
            return;
        }
        let too_late = age_ms > CALL_LATE_MS || self.tx.is_some();
        match self.st {
            St::Idle if self.cfg.listen => {}
            St::Fallback | St::Accepting => {
                if caller != self.remote {
                    return;
                }
            }
            St::Connected | St::Disconnecting => {
                // the peer calling again has left the session we hold: end it and answer
                if caller != self.remote {
                    return;
                }
                self.ended(false);
            }
            _ => return,
        }
        let same = matches!(self.st, St::Fallback | St::Accepting) && session == self.session;
        if self.st == St::Accepting && same {
            if too_late {
                self.retries_left = ACCEPT_RETRIES;
                self.host.push(Host::Pending);
                return;
            }
            self.retries_left = ACCEPT_RETRIES;
            self.deadline = now + GUARD_MS;
            self.accept_pending = true;
            // a repeat on DATAC16 says our ACCEPTs there did not get through: this one goes on the floor of the CALL's bandwidth,
            // once, if that is the floor of the session's bandwidth too
            let floor = floor_of(heard.bw);
            self.call_rx_mode =
                if heard.mode.is_mfsk() || floor != floor_of(self.bw) || self.call_rx_mode == floor
                {
                    heard.mode
                } else {
                    floor
                };
            self.host.push(Host::Pending);
            return;
        }
        if !same {
            self.nonce = (self.rand() & 0xFFFF) as u16;
            // MERCURY_SPEC_LADDER.md section 9, the callee on a CALL
            self.car_deaf = if heard.tx_mfsk_only {
                DEAF_MFSK_TX
            } else if heard.snr.is_some_and(|r| r < DEAF_BELOW_DB) || heard.mode.is_mfsk() {
                DEAF_SNR
            } else {
                0
            };
            self.car_level = if self.car_deaf != 0 || self.mfsk_only {
                0
            } else {
                heard.snr.map_or(0, |r| start_level(r).min(TOP_LEVEL))
            };
            self.car_snr = heard.snr;
            self.call_rx_mode = heard.mode;
            // the callee's session bandwidth: the smaller of its own and the CALL's
            self.bw = norm_bw(heard.bw).min(norm_bw(self.cfg.bw));
        }
        self.remote = caller;
        self.local = dialed;
        self.session = session;
        self.caller = false;
        self.seed = 0;
        self.retries_left = ACCEPT_RETRIES;
        self.accept_pending = !too_late;
        self.st = St::Accepting;
        self.deadline = now + GUARD_MS;
        self.host.push(Host::Pending);
    }

    /// The peer's DISCONNECT: the session is answered by an ACK pattern a guard later and then ends; our own crossed DISCONNECT counts as the answer.
    // [@ANCHOR: mercury_session_on_disconnect]
    fn on_disconnect(&mut self, now: u64, session: u8) {
        match self.st {
            St::Accepting | St::Fallback if session == self.session && self.seed != 0 => {
                self.host.push(Host::CancelPending);
                self.ended(false);
            }
            St::Connected | St::Disconnecting if session == self.session => {
                if self.st == St::Disconnecting && self.disc_sent {
                    // crossed ours after it went out: that is the answer
                    self.ended(false);
                    return;
                }
                self.st = St::Replying;
                self.draining = None;
                self.deadline = now + GUARD_MS;
            }
            _ => {}
        }
    }

    /// An ACK (0) or BREAK (1) pattern was heard.
    // [@ANCHOR: mercury_session_on_pattern]
    pub fn on_pattern(&mut self, now: u64, kind: u8) {
        match self.st {
            St::Disconnecting if self.disc_sent && self.tx.is_none() => {
                if kind == 0 {
                    self.ended(false);
                } else if !self.caller {
                    if let Some(c) = self.car.as_mut() {
                        self.last_rx = now;
                        c.on_pattern(now, kind);
                    }
                    self.pump(now);
                }
            }
            St::Connected => {
                self.last_rx = now;
                if let Some(c) = self.car.as_mut() {
                    c.on_pattern(now, kind);
                }
                self.pump(now);
            }
            _ => {}
        }
    }

    /// What we were sending has finished.
    // [@ANCHOR: mercury_session_on_tx_done]
    pub fn on_tx_done(&mut self, now: u64) {
        self.tx_end = now;
        let Some(kind) = self.tx.take() else {
            return;
        };
        match kind {
            Tx::Call => self.deadline = now + self.call_interval(),
            Tx::Accept => {
                self.last_accept_end = now;
                // after an ACCEPT on the 500 Hz MFSK the caller's first round is a frame 13.5 s longer
                self.deadline = now
                    + if self.mfsk_only || self.call_rx_mode.is_mfsk() {
                        ACCEPT_WINDOW_MS + self.floor.air_ms() - FLOOR_AIR_MS
                    } else {
                        ACCEPT_WINDOW_CTL_MS
                    };
            }
            Tx::Disc => {
                if self.st == St::Replying {
                    self.ended(true);
                    return;
                }
                if self.abort {
                    self.ended(false);
                    return;
                }
                if self.caller {
                    let air = self.ctl_mode(false).air_ms();
                    self.deadline = now + self.disc_interval().saturating_sub(air);
                } else if let Some(c) = self.car.as_mut() {
                    c.on_tx_done(now);
                    self.pump(now);
                }
            }
            Tx::Reply => {
                self.ended(false);
            }
            Tx::Car => {
                if let Some(c) = self.car.as_mut() {
                    c.on_tx_done(now);
                }
                self.pump(now);
                if self.st == St::Connected && self.draining.is_some() {
                    self.check_drained(now);
                }
            }
        }
    }

    /// Ends a held-back hang-up once everything is delivered.
    // [@ANCHOR: mercury_session_check_drained]
    fn check_drained(&mut self, now: u64) {
        if let Some(c) = &self.car {
            if c.is_drained() && self.tx.is_none() {
                self.begin_disconnect(now, DISC_RETRIES);
            }
        }
    }

    /// Takes the carousel's actions: keydowns and patterns to the air, delivered bytes and confirmations to the host, the callee's DISCONNECT slot.
    // [@ANCHOR: mercury_session_pump]
    fn pump(&mut self, now: u64) {
        let outs = match self.car.as_mut() {
            Some(c) => c.take_out(),
            None => return,
        };
        for o in outs {
            match o {
                Out::Keydown(fr) => {
                    self.tx = Some(Tx::Car);
                    self.acts.push(Act::Tx(
                        fr.into_iter()
                            .map(|f| TxFrame {
                                bytes: f.bytes,
                                seed: self.seed,
                                gap_ms: f.gap_ms,
                                mode: f.mode,
                            })
                            .collect(),
                    ));
                }
                Out::Pattern(k) => {
                    self.tx = Some(Tx::Car);
                    self.acts.push(Act::Pattern(k));
                }
                Out::Deliver(b) => self.host.push(Host::Rx(b)),
                Out::Bind(m) => self.listen = m,
                Out::Confirmed(n) => {
                    self.unconfirmed = self.unconfirmed.saturating_sub(n);
                    self.host.push(Host::Buffer(self.unconfirmed));
                }
                Out::End => {
                    if self.st == St::Disconnecting && !self.caller && self.tx.is_none() {
                        self.send_disconnect();
                    }
                }
            }
        }
        let _ = now;
    }

    // ---- time -------------------------------------------------------------------------------------------------------------

    /// Time passes: runs whatever is due.
    // [@ANCHOR: mercury_session_tick]
    pub fn tick(&mut self, now: u64) {
        match self.st {
            St::Idle => {}
            St::Calling => self.tick_calling(now),
            St::Accepting => self.tick_accepting(now),
            St::Fallback => {
                if self.deadline != 0 && now >= self.deadline {
                    if self.hold_until != 0 {
                        self.hold_until = 0;
                        self.host.push(Host::CancelPending);
                        self.deadline = (self.last_accept_end + PEER_LOST_MS).max(now);
                    } else {
                        self.ended(true);
                    }
                }
            }
            St::Connected => self.tick_connected(now),
            St::Disconnecting => self.tick_disconnecting(now),
            St::Replying => {
                if self.tx.is_none() && self.deadline != 0 && now >= self.deadline {
                    self.deadline = 0;
                    if self.stale_reply {
                        // answering a stale ACCEPT: a DISCONNECT frame, not a pattern
                        let f = self.disconnect_frame();
                        let mode = self.ctl_mode(false);
                        self.send_plain(Tx::Disc, &f, mode);
                    } else {
                        self.tx = Some(Tx::Reply);
                        self.acts.push(Act::Pattern(0));
                    }
                }
            }
        }
    }

    /// The caller's timer: repeat the CALL (held while the channel is busy), or give up after the retries or 300 s.
    // [@ANCHOR: mercury_session_tick_calling]
    fn tick_calling(&mut self, now: u64) {
        self.call_progress(now);
        if self.tx.is_some() || self.deadline == 0 || now < self.deadline {
            return;
        }
        if self.retries_left > 0 && now.saturating_sub(self.started) >= CALL_MAX_MS {
            self.retries_left = 0;
        }
        if self.retries_left == 0 {
            self.stale = Some(self.session);
            self.ended(false);
            return;
        }
        if let Some(until) = self.rival_hold(now) {
            // the station called is taking another caller: no CALL keyed and no retry used up while it does
            self.deadline = until.min(self.started + CALL_MAX_MS);
            return;
        }
        if self.keyed != 0 && self.defer < DEFER_MAX {
            // a frame is arriving: not the place for a CALL
            self.defer += 1;
            self.deadline = now + DEFER_STEP_MS;
            return;
        }
        self.defer = 0;
        if self.calls_sent != 0 {
            self.retries_left -= 1;
        }
        self.send_call(now);
    }

    /// The callee's timer: send the ACCEPT, wait out its window, then listen on as a late-connect fallback or drop the call.
    // [@ANCHOR: mercury_session_tick_accepting]
    fn tick_accepting(&mut self, now: u64) {
        if self.tx.is_some() || self.deadline == 0 || now < self.deadline {
            return;
        }
        if self.retries_left > 0 {
            self.retries_left -= 1;
            if !self.accept_pending {
                self.deadline = now + ACCEPT_REPEAT_MS;
                return;
            }
            self.accept_pending = false;
            let piece = if self.car_level == 0 { 23 } else { 24 };
            self.seed = session_seed(self.session, self.nonce, piece, &self.remote, &self.local);
            self.floor = if self.call_rx_mode == Mode::MfskN32 {
                Mode::MfskN32
            } else {
                floor_of(self.bw)
            };
            let (deaf, snr) = if self.mfsk_only {
                (true, None)
            } else {
                (self.car_deaf != 0, self.car_snr)
            };
            if let Some(f) = build_accept(
                self.session,
                &self.local,
                &self.remote,
                self.bw,
                self.car_level as u8,
                deaf,
                snr,
                self.nonce,
                self.mfsk_only,
            ) {
                let mode = if self.mfsk_only && !self.call_rx_mode.is_mfsk() {
                    self.floor
                } else {
                    self.call_rx_mode
                };
                self.send_plain(Tx::Accept, &f, mode);
            }
            self.deadline = now + CALL_INTERVAL_MS;
            return;
        }
        // ACCEPTs spent: keep hearing a caller that took one, a while longer
        if self.seed == 0 {
            self.host.push(Host::CancelPending);
            self.ended(true);
            return;
        }
        self.st = St::Fallback;
        let hold = self.last_accept_end + ACCEPT_HOLD_MS;
        if self.last_accept_end != 0 && hold > now {
            self.hold_until = hold;
            self.deadline = hold;
        } else {
            self.hold_until = 0;
            self.host.push(Host::CancelPending);
            self.deadline = (self.last_accept_end + PEER_LOST_MS).max(now);
        }
    }

    /// A connected session's timer: the 240 s lost-peer watchdog, the held-back hang-up, the carousel's own time.
    // [@ANCHOR: mercury_session_tick_connected]
    fn tick_connected(&mut self, now: u64) {
        if now >= self.last_rx + PEER_LOST_MS && (self.tx.is_none() || self.tx == Some(Tx::Car)) {
            // the peer is gone: what is on the air stops, one DISCONNECT goes if the channel is clear, the host is told
            self.tx = None;
            self.begin_disconnect(now, 0);
            if self.keyed == 0 {
                self.send_disconnect_on(true);
                self.abort = true;
            } else {
                self.ended(false);
            }
            return;
        }
        if let Some(until) = self.draining {
            let quiet = now >= self.last_rx + PEER_QUIET_MS;
            if now >= until || quiet {
                self.begin_disconnect(now, if quiet { 0 } else { DISC_RETRIES });
                return;
            }
            self.check_drained(now);
            if self.st != St::Connected {
                return;
            }
        }
        if self.car.as_ref().is_some_and(|c| c.peer_ending())
            && now
                >= self.last_rx
                    + self
                        .car
                        .as_ref()
                        .map_or(0, |c| DRAIN_MIN_MS.max(c.drain_budget_ms()))
                        .min(PEER_QUIET_MS)
            && self.tx.is_none()
        {
            self.begin_disconnect(now, 0);
            return;
        }
        if let Some(c) = self.car.as_mut() {
            c.on_time(now);
        }
        self.pump(now);
    }

    /// The end of a session's timer: the caller's DISCONNECT and its repeats, the callee's wait for a slot and for the answer.
    // [@ANCHOR: mercury_session_tick_disconnecting]
    fn tick_disconnecting(&mut self, now: u64) {
        if self.caller {
            if self.tx.is_some() || self.deadline == 0 || now < self.deadline {
                return;
            }
            if !self.disc_sent {
                // keep out of the peer's keydown and slots
                let free = self
                    .car
                    .as_ref()
                    .map_or(now, |c| c.free_at(now, self.floor.air_ms()));
                let unsensed = self.tx_end + self.car.as_ref().map_or(0, |c| c.unsensed_round_ms());
                if (self.keyed != 0 || free > now || now < unsensed) && self.defer < DEFER_MAX {
                    self.defer += 1;
                    self.deadline = now + DEFER_STEP_MS;
                    return;
                }
                self.send_disconnect();
                self.deadline = now + self.disc_interval();
                return;
            }
            if self.retries_left > 0 {
                self.retries_left -= 1;
                self.send_disconnect();
                self.deadline = now + self.disc_interval();
            } else {
                self.ended(false);
            }
            return;
        }
        // the callee: its DISCONNECT goes in a slot of the caller's (the carousel says when) or out of turn once the caller is quiet
        if now >= self.end_deadline {
            self.ended(false);
            return;
        }
        if self.tx.is_none() && !self.disc_sent && self.deadline != 0 && now >= self.deadline {
            if self.keyed == 0 && now >= self.last_rx + PEER_QUIET_MS {
                // a PSK round of the caller's may be on the air with no sync to show for it (`MERCURY_SPEC_LADDER.md` section 12)
                let clear = self.tx_end + self.car.as_ref().map_or(0, |c| c.unsensed_round_ms());
                if now < clear {
                    self.deadline = clear;
                    return;
                }
                self.abort = true;
                self.send_disconnect();
                return;
            }
            self.deadline = self.end_deadline;
        }
        if let Some(c) = self.car.as_mut() {
            c.on_time(now);
        }
        self.pump(now);
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
