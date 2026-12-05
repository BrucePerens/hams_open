// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mercury's carousel ARQ: the erasure-coded block layer, the control and data frame layouts, the caller-as-timing-master turn
//! rules and the link adaptation over the seven speed levels. Written from `docs/references/MERCURY_SPEC_CAROUSEL.md` (the floor) and
//! `docs/references/MERCURY_SPEC_LADDER.md` (the ladder); a station that transmits only MFSK is the profile of
//! [`Config::floor_only`]. The side-by-side harness is `tools/mercury_oracle/arq_diff.py`.
//!
//! The core owns no clock, radio or audio: the host feeds it frames (with their mode and SNR), patterns, "transmit finished",
//! application bytes and time, and takes [`Out`] actions (a keydown of frames, a pattern, the mode to listen on, bytes for the
//! application, bytes confirmed, "send DISCONNECT now").

#![allow(dead_code)]

use std::collections::VecDeque;

/// Bytes of one MFSK modem frame (the CRC is added by the modem, not counted here).
pub const FRAME_BYTES: usize = 98;
/// Piece size of a session that starts on the floor.
pub const PIECE: usize = 23;
/// Piece size of a session that starts above the floor.
pub const PIECE_UP: usize = 24;
/// Data pieces in a block, at most.
pub const MAX_K: usize = 96;
/// Open blocks at once.
pub const WIN: usize = 8;
/// A control frame.
pub const POLL_BYTES: usize = 14;
/// First byte of a control frame carried on MFSK (no data frame can start with it).
pub const CTL_MARK: u8 = 0x07;
/// Speed levels on the wire.
pub const NLEVELS: usize = 7;
const FRAME_HDR: usize = 2;
const SEG_HDR: usize = 4;
const BLOCK_CHECK: usize = 4;
const UNSEEN: i32 = 255;
const MLOG_MAX: usize = 16;
const CTL_SEG_K1: u32 = 127;
const INLINE_CTL: usize = SEG_HDR + POLL_BYTES;

// Timing (milliseconds).
const HEAD_MS: u64 = 110;
const TAIL_MS: u64 = 200;
const GUARD_MS: u64 = 700;
const TG_MS: u64 = 900;
const CHAIN_GAP_MS: u64 = 300;
const PATTERN_AIR_MS: u64 = 640;
const D_OFDM_MS: u64 = 1000;
const D_MFSK_MS: u64 = 4500;
const D_PAT_MS: u64 = 800;
const LEAD_MAX_MS: u64 = 110 + 300;
const K_FLOOR: u8 = 2;
const MAX_KEYDOWN_MS: u32 = 30_000;
const TURN_QUANTUM_MS: u64 = 30_000;
const TURN_CAP_MS: u64 = 45_000;
const CARRIER_CHECK_MS: u64 = 250;
const CARRIER_HOLD_MAX_MS: u64 = MAX_KEYDOWN_MS as u64 + GUARD_MS;
const WATCH_MS: u64 = 1000;
const IDLE_POLL_MIN_MS: u64 = 3000;
const IDLE_POLL_MAX_MS: u64 = 60_000;
const APP_GRACE_MS: u64 = 1000;
const FLOOR_POLL_EVERY: i32 = 4;
const FLOOR_POLL_EVERY_DEEP: i32 = 12;
const FLOOR_SILENT_MAX: i32 = 6;
const FLOOR_SILENT_FB: i32 = 1;
const FLOOR_SILENT_LOSS: i32 = 2;
const PAT_MIN_MS: u64 = HEAD_MS + PATTERN_AIR_MS;
const PAT_LATE_END_MS: u64 = 200;
const SILENT_MS: u64 = 150_000;
const S_FALLBACK_MS: u64 = SILENT_MS * 3 / 5;
const BLOCK_AIR_MS: u64 = 60_000;
const BLOCK_MIN_K: usize = 8;
const DARK_ROUNDS: i32 = 2;
const SILENT_ASKED: i32 = 1;
const SILENT_ROUND: i32 = 2;
const LV_DECAY: f64 = 0.8;
const DEAD_RUN: i32 = 4;
const DEAD_P: f64 = 0.02;
const PROBE_UP_DELIVERY: f64 = 0.5;
const PROBE_EVERY: u32 = 8;
const DEAD_PROBE_MS: u64 = 60_000;
const DEAD_PROBE_MAX_MS: u64 = 480_000;
const PROVEN_FRAMES: f64 = 2.0;
const ROUND_OVERHEAD_MS: u64 = 4400 + GUARD_MS + TG_MS + HEAD_MS + TAIL_MS;
const FLOOR_OVERHEAD_MS: u64 = PATTERN_AIR_MS + GUARD_MS + TG_MS + HEAD_MS + TAIL_MS;
const CTL_READING_DATA_MS: u64 = 120_000;
const OFFER_RECENT_MS: u64 = 120_000;
const LOSS_HOLD_MS: u64 = 60_000;
const BL_SMALL_BYTES: usize = 90;
const BL_MEDIUM_BYTES: usize = 460;
const SHORT_RUNG_FAILING: f64 = 0.6;

// SNR (dB).
const SNR_GATE_DB: f32 = 3.0;
const SNR_HYST_DB: f32 = 5.0;
const SNR_MIN_DATAC15_DB: f32 = -7.0;
/// The peer reads my frames at this much or more: my control frames go on the short PSKC (`MERCURY_SPEC_LADDER.md` section 12).
const SNR_MIN_CTL_FAST_DB: f32 = 3.0;
/// The margin under that gate within which a peer's keydown may still open with a PSKC frame (`unsensed_round_ms`).
const CTL_FAST_MARGIN_DB: f32 = 3.0;
const CTL_DEAF_ON_DB: f32 = SNR_MIN_DATAC15_DB - 0.5;
const CTL_DEAF_OFF_DB: f32 = SNR_MIN_DATAC15_DB + 1.0;
const CTL_LOSS_OFF_DB: f32 = CTL_DEAF_OFF_DB + SNR_GATE_DB;
const FLOOR_DEEP_DB: f32 = 3.0;
const SNR_CODE_NONE: i32 = 63;

/// The peer hears my control mode (0), or not: by its reading, by a connect heard only on MFSK, because one end transmits only
/// MFSK, or because control answers are being lost.
pub const DEAF_SNR: u8 = 1;
pub const DEAF_HARD: u8 = 2;
pub const DEAF_MFSK_TX: u8 = 3;
pub const DEAF_LOSS: u8 = 4;

/// ACK pattern.
pub const PATTERN_ACK: u8 = 0;
/// BREAK pattern.
pub const PATTERN_BREAK: u8 = 1;

// Timers.
const T_M: usize = 0;
const T_S: usize = 1;
const T_F: usize = 2;
const T_W: usize = 3;

// [@ANCHOR: mercury_arq_mode]
/// A modem mode the carousel sends or receives on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Mfsk,
    MfskN32,
    MfskW2,
    Datac16,
    Pskc,
    Datac15,
    Datac4,
    Datac3,
    Datac1,
    Datac17,
    Qam16c2,
    Datac17w,
    Qam16c2w,
    Datan1,
    Qam16n1,
    Qam16n2,
    Psk3,
}

const ALL_MODES: [Mode; 17] = [
    Mode::Mfsk,
    Mode::MfskN32,
    Mode::MfskW2,
    Mode::Datac16,
    Mode::Pskc,
    Mode::Datac15,
    Mode::Datac4,
    Mode::Datac3,
    Mode::Datac1,
    Mode::Datac17,
    Mode::Qam16c2,
    Mode::Datac17w,
    Mode::Qam16c2w,
    Mode::Datan1,
    Mode::Qam16n1,
    Mode::Qam16n2,
    Mode::Psk3,
];

impl Mode {
    /// The mode's name as Mercury and `mercury_ofdm` spell it.
    // [@ANCHOR: mercury_arq_mode_name]
    pub fn name(self) -> &'static str {
        match self {
            Mode::Mfsk => "MFSK",
            Mode::MfskN32 => "MFSK_N32",
            Mode::MfskW2 => "MFSK_W2",
            Mode::Datac16 => "DATAC16",
            Mode::Datac15 => "DATAC15",
            Mode::Datac4 => "DATAC4",
            Mode::Datac3 => "DATAC3",
            Mode::Datac1 => "DATAC1",
            Mode::Datac17 => "DATAC17",
            Mode::Qam16c2 => "QAM16C2",
            Mode::Datac17w => "DATAC17W",
            Mode::Qam16c2w => "QAM16C2W",
            Mode::Datan1 => "DATAN1",
            Mode::Qam16n1 => "QAM16N1",
            Mode::Qam16n2 => "QAM16N2",
            Mode::Psk3 => "PSK3",
            Mode::Pskc => "PSKC",
        }
    }

    /// The mode of a name.
    // [@ANCHOR: mercury_arq_mode_from_name]
    pub fn from_name(s: &str) -> Option<Mode> {
        ALL_MODES.iter().copied().find(|m| m.name() == s)
    }

    /// Air time of one frame, ms.
    // [@ANCHOR: mercury_arq_mode_air_ms]
    pub fn air_ms(self) -> u64 {
        match self {
            Mode::Mfsk => 13_500,
            Mode::MfskN32 => 27_000,
            Mode::MfskW2 => 6950,
            Mode::Datac16 => 3740,
            Mode::Datac15 => 4400,
            Mode::Datac4 => 5800,
            Mode::Datac3 => 3820,
            Mode::Datac1 => 4810,
            Mode::Datac17 => 5900,
            Mode::Qam16c2 => 3300,
            Mode::Datac17w => 4950,
            Mode::Qam16c2w => 2850,
            Mode::Datan1 => 4600,
            Mode::Qam16n1 | Mode::Qam16n2 => 2700,
            Mode::Psk3 => 4300,
            Mode::Pskc => 1860,
        }
    }

    /// Payload bytes of one frame (without the modem's CRC).
    // [@ANCHOR: mercury_arq_mode_payload]
    pub fn payload(self) -> usize {
        match self {
            Mode::Mfsk | Mode::MfskN32 | Mode::MfskW2 => 98,
            Mode::Datac16 => 14,
            Mode::Datac15 => 30,
            Mode::Datac4 => 54,
            Mode::Datac3 => 126,
            Mode::Datac1 => 510,
            Mode::Datac17 => 1184,
            Mode::Qam16c2 => 1183,
            Mode::Datac17w => 1170,
            Mode::Qam16c2w => 1169,
            Mode::Datan1 => 243,
            Mode::Qam16n1 => 179,
            Mode::Qam16n2 => 242,
            Mode::Psk3 => 133,
            Mode::Pskc => 14,
        }
    }

    /// An MFSK mode (the floors and the 2 kHz MFSK).
    // [@ANCHOR: mercury_arq_mode_is_mfsk]
    pub fn is_mfsk(self) -> bool {
        matches!(self, Mode::Mfsk | Mode::MfskN32 | Mode::MfskW2)
    }

    /// A PSK frame (PSK3 or the short control frame).
    // [@ANCHOR: mercury_arq_mode_is_psk]
    pub fn is_psk(self) -> bool {
        matches!(self, Mode::Psk3 | Mode::Pskc)
    }

    /// A control frame's mode: DATAC16, or the short PSKC.
    // [@ANCHOR: mercury_arq_mode_is_control]
    pub fn is_control(self) -> bool {
        matches!(self, Mode::Datac16 | Mode::Pskc)
    }

    /// The SNR the mode needs, dB (the floor: none).
    // [@ANCHOR: mercury_arq_mode_min_db]
    pub fn min_db(self) -> f32 {
        match self {
            Mode::Qam16c2w => 13.5,
            Mode::Datac17w => 6.5,
            Mode::Qam16n2 => 7.5,
            Mode::Qam16n1 => 6.0,
            Mode::Datan1 => 0.0,
            Mode::Qam16c2 => 11.5,
            Mode::Datac17 => 5.5,
            Mode::Datac1 => 3.0,
            Mode::Datac3 => -1.0,
            Mode::Psk3 => -3.0,
            Mode::Datac4 => -6.0,
            Mode::Datac15 => -7.0,
            Mode::MfskW2 => -6.5,
            _ => -99.0,
        }
    }

    /// The code of a `BITRATE (code) n BPS` line for this mode.
    // [@ANCHOR: mercury_arq_mode_bitrate_code]
    pub fn bitrate_code(self) -> u32 {
        match self {
            Mode::Datac1 => 1,
            Mode::Datac3 => 3,
            Mode::Datac4 => 4,
            Mode::Datac15 => 15,
            Mode::Datac17 => 17,
            Mode::Qam16c2 => 25,
            Mode::Datac17w => 26,
            Mode::Qam16c2w => 27,
            Mode::Datan1 => 28,
            Mode::Qam16n1 => 29,
            Mode::Qam16n2 => 30,
            Mode::Mfsk => 100,
            Mode::MfskN32 => 103,
            Mode::MfskW2 => 104,
            Mode::Datac16 | Mode::Pskc => 15,
            Mode::Psk3 => 110,
        }
    }
}

/// The level of a `BITRATE (code)` line: Mercury's code of the mode in use (100 the floor, 25 QAM16C2, ...), or 0, which the native
/// modem reports for the floor; None for a code of no level.
// [@ANCHOR: mercury_arq_level_of_bitrate_code]
pub fn level_of_bitrate_code(code: u32) -> Option<usize> {
    if code == 0 {
        return Some(0);
    }
    ALL_MODES
        .iter()
        .copied()
        .filter(|m| !m.is_control())
        .find(|m| m.bitrate_code() == code)
        .and_then(level_of_mode)
}

/// The ladders: BW2300 (default), BW500, BW2750, and the two with the 500 Hz MFSK floor.
const LADDER: [Mode; NLEVELS] = [
    Mode::Mfsk,
    Mode::MfskW2,
    Mode::Psk3,
    Mode::Datac3,
    Mode::Datac1,
    Mode::Datac17,
    Mode::Qam16c2,
];
const LADDER_500: [Mode; NLEVELS] = [
    Mode::MfskN32,
    Mode::Datac15,
    Mode::Datac4,
    Mode::Datac3,
    Mode::Datan1,
    Mode::Qam16n1,
    Mode::Qam16n2,
];
const LADDER_2750: [Mode; NLEVELS] = [
    Mode::Mfsk,
    Mode::MfskW2,
    Mode::Psk3,
    Mode::Datac3,
    Mode::Datac1,
    Mode::Datac17w,
    Mode::Qam16c2w,
];

/// A data frame's room past its segments, filled with bytes that look random after one zero segment header (the parse stops there),
/// a fixed function of the byte's place so a frame resent whole is the same frame (`MERCURY_SPEC_LADDER.md` section 12): zeros put
/// one symbol on every carrier, which clips and reads low on the peer's SNR estimate.
// [@ANCHOR: mercury_arq_fill_room]
fn fill_room(x: &mut [u8], mut pos: usize) {
    let room = x.len();
    if room >= pos + SEG_HDR {
        pos += SEG_HDR;
    }
    for (i, b) in x.iter_mut().enumerate().take(room).skip(pos) {
        let mut v = (i as u32).wrapping_mul(0x9E37_79B1);
        v ^= v >> 15;
        v = v.wrapping_mul(0x2C1B_3C6D);
        v ^= v >> 12;
        *b = (v >> 8) as u8;
    }
}

/// The session's ladder for a bandwidth and whether the session's floor is the 500 Hz MFSK.
// [@ANCHOR: mercury_arq_ladder_for]
pub fn ladder_for(bw_hz: u32, floor_n32: bool) -> [Mode; NLEVELS] {
    let mut l = match bw_hz {
        500 => LADDER_500,
        2750 => LADDER_2750,
        _ => LADDER,
    };
    if floor_n32 {
        l[0] = Mode::MfskN32;
    }
    l
}

/// The level a mode is on (either floor is 0); None for a mode on no ladder.
// [@ANCHOR: mercury_arq_level_of_mode]
pub fn level_of_mode(mode: Mode) -> Option<usize> {
    if mode == Mode::Mfsk || mode == Mode::MfskN32 {
        return Some(0);
    }
    (0..NLEVELS).find(|&lv| LADDER[lv] == mode || LADDER_500[lv] == mode || LADDER_2750[lv] == mode)
}

/// The level a session starts on at a reading of `snr_db` (not capped to the session's top).
// [@ANCHOR: mercury_arq_start_level]
pub fn start_level(snr_db: f32) -> usize {
    let start: [(f32, usize); 5] = [
        (11.5, 6),
        (5.5, 5),
        (3.0, 4),
        (-1.0 - SNR_HYST_DB + 2.0, 3),
        (-3.0 - SNR_HYST_DB, 1),
    ];
    for (min_db, lv) in start {
        if snr_db >= min_db + SNR_HYST_DB {
            return lv;
        }
    }
    0
}

/// The piece size of a session whose caller's rounds start on `caller_start_level`.
// [@ANCHOR: mercury_arq_piece_for_start]
pub fn piece_for_start(caller_start_level: usize) -> usize {
    if caller_start_level == 0 {
        PIECE
    } else {
        PIECE_UP
    }
}

/// An SNR as the 6 bit code of a control message (63: none).
// [@ANCHOR: mercury_arq_snr_code]
fn snr_code(db: f32) -> i32 {
    if db.is_nan() {
        return SNR_CODE_NONE;
    }
    // An infinite or huge reading saturates `as i64`, and adding 24 to that overflows: clamp the dB first.
    (db.clamp(-100.0, 100.0).round_ties_even() as i64 + 24).clamp(0, (SNR_CODE_NONE - 1) as i64)
        as i32
}

/// The dB of a code (NaN for none).
// [@ANCHOR: mercury_arq_snr_of_code]
fn snr_of_code(code: i32) -> f32 {
    if code == SNR_CODE_NONE {
        f32::NAN
    } else {
        (code - 24) as f32
    }
}

// Kinds of M keydown.
// [@ANCHOR: mercury_arq_kd]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kd {
    None,
    Poll,
    Round,
    PatAck,
    PatBreak,
    Req,
    Done,
    Both,
}
// [@ANCHOR: mercury_arq_phase]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Idle,
    Send,
    Recv,
}
// [@ANCHOR: mercury_arq_mstate]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MState {
    Wait,
    Plan,
    Idle,
}
// [@ANCHOR: mercury_arq_anc]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Anc {
    #[default]
    Poll,
    Done,
    Round,
    Req,
    Pattern,
    Both,
}
// [@ANCHOR: mercury_arq_held]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Held {
    None,
    Slots,
    Carrier,
    CarrierSaid,
}
// [@ANCHOR: mercury_arq_typ]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Typ {
    Data,
    Poll,
    Req,
    Status,
}
// [@ANCHOR: mercury_arq_endreq]
/// Why a session's end was asked for (the callee's side).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EndReq {
    /// Nothing asked.
    None,
    /// The application hung up: polls say so.
    Wish,
    /// The next slot carries the DISCONNECT.
    Slot,
}

// [@ANCHOR: mercury_arq_frame]
/// One frame of a keydown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The frame's payload (its mode's payload size; the modem adds the CRC).
    pub bytes: Vec<u8>,
    /// Silence before it (not the first).
    pub gap_ms: u32,
    /// The mode it goes on.
    pub mode: Mode,
}

// [@ANCHOR: mercury_arq_out]
/// What the core asks the host to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    /// Key the radio and send these frames back to back; call `on_tx_done` when finished.
    Keydown(Vec<Frame>),
    /// Send an ACK or BREAK pattern; call `on_tx_done` when finished.
    Pattern(u8),
    /// Listen for the peer's data frames on this mode (control frames always come on DATAC16 too).
    Bind(Mode),
    /// Bytes for the application, in order.
    Deliver(Vec<u8>),
    /// This many of our bytes have reached the peer.
    Confirmed(usize),
    /// The callee's slot carries the session's DISCONNECT now.
    End,
}

// [@ANCHOR: mercury_arq_seg]
#[derive(Clone, Debug)]
struct Seg {
    block: u8,
    k: usize,
    count: usize,
    first: usize,
    pad: usize,
    pieces: Vec<u8>,
}

// [@ANCHOR: mercury_arq_msg]
#[derive(Clone, Debug)]
struct Msg {
    typ: Typ,
    snr_db: f32,
    poll_id: u32,
    left: usize,
    unopened: bool,
    hi: u8,
    segs: Vec<Seg>,
    level: usize,
    n: usize,
    loss16: i32,
    base: u8,
    need: [i32; WIN],
    gap: i32,
    has_data: bool,
    h_level: usize,
    h_n: usize,
    h_id: u32,
    ctl_deaf: bool,
    slot: u8,
    pat_anchor: bool,
    has_ctl: bool,
    ctl: [u8; POLL_BYTES],
    short_rung: bool,
    backlog: u8,
    inline_end: u64,
    ending: bool,
}

impl Msg {
    fn new(typ: Typ) -> Msg {
        Msg {
            typ,
            snr_db: f32::NAN,
            poll_id: 0,
            left: 0,
            unopened: false,
            hi: 0,
            segs: Vec::new(),
            level: 0,
            n: 0,
            loss16: 0,
            base: 0,
            need: [0; WIN],
            gap: -1,
            has_data: false,
            h_level: 0,
            h_n: 0,
            h_id: 0,
            ctl_deaf: false,
            slot: 0,
            pat_anchor: false,
            has_ctl: false,
            ctl: [0; POLL_BYTES],
            short_rung: false,
            backlog: 0,
            inline_end: 0,
            ending: false,
        }
    }
}

// [@ANCHOR: mercury_arq_sblock]
#[derive(Clone)]
struct SBlock {
    id: u8,
    k: usize,
    len: usize,
    next: usize,
    need: i32,
    app_len: usize,
    resend: i32,
    sent: i32,
    round_sent: i32,
    stopped: bool,
    data: Vec<Vec<u8>>,
}

// [@ANCHOR: mercury_arq_rblock]
#[derive(Clone)]
struct RBlock {
    known: bool,
    done: bool,
    id: u8,
    k: usize,
    len: usize,
    have: usize,
    delivered: usize,
    got: Vec<bool>,
    piece: Vec<Vec<u8>>,
}

impl RBlock {
    fn empty() -> RBlock {
        RBlock {
            known: false,
            done: false,
            id: 0,
            k: 0,
            len: 0,
            have: 0,
            delivered: 0,
            got: vec![false; 256],
            piece: vec![vec![0; PIECE_UP]; 256],
        }
    }
}

// [@ANCHOR: mercury_arq_mlog]
#[derive(Clone, Copy, Default)]
struct MLog {
    e: u64,
    r: u64,
    d: u64,
    p: u64,
    tg: u64,
    k: u8,
    done: u8,
    mk: u8,
    /// `LOG_*`.
    flags: u8,
}

/// A pattern: the callee's answers name no id.
const LOG_PAT: u8 = 1;
/// Keyed after a round of the callee's heard since the keydown before it: the callee is mid-stream (`m_watch`).
const LOG_AFTER_ROUND: u8 = 2;
/// `m_watch` has kept its continuation slots.
const LOG_KEPT: u8 = 4;
/// `m_watch` freed its slots on silence alone: a guess a round of the callee's in one of them proves wrong.
const LOG_WATCHED: u8 = 8;

// [@ANCHOR: mercury_arq_anchor]
#[derive(Clone, Copy, Default)]
struct Anchor {
    on: bool,
    mk: u8,
    kind: Anc,
    eh: u64,
    p: u64,
    k: u8,
    i: u8,
    sent_round: bool,
    d: u64,
    waited: bool,
}

// [@ANCHOR: mercury_arq_rung_stats]
/// What the receiver has measured of one level.
#[derive(Clone, Copy, Default)]
struct Rung {
    sent: f64,
    lost: f64,
    dead_run: i32,
    p_ok: f64,
    probe_fails: i32,
    rounds: i32,
    round_at: u32,
    probe_at: u64,
    backoff_ms: u64,
}

// ---- the erasure code ------------------------------------------------------------------------------------------------

// [@ANCHOR: mercury_arq_gf_tables]
/// GF(256) tables for the polynomial 0x11D.
struct Gf {
    exp: [u8; 512],
    log: [u8; 256],
}

/// The GF(256) log and antilog tables for the field polynomial 0x11D, built once.
// [@ANCHOR: mercury_arq_gf]
fn gf() -> &'static Gf {
    static G: std::sync::OnceLock<Gf> = std::sync::OnceLock::new();
    G.get_or_init(|| {
        let mut g = Gf {
            exp: [0; 512],
            log: [0; 256],
        };
        let mut x: u32 = 1;
        for i in 0..255 {
            g.exp[i] = x as u8;
            g.log[x as usize] = i as u8;
            x <<= 1;
            if x & 0x100 != 0 {
                x ^= 0x11D;
            }
        }
        for i in 255..512 {
            g.exp[i] = g.exp[i - 255];
        }
        g
    })
}

/// Product of two field elements.
// [@ANCHOR: mercury_arq_gf_mul]
fn gf_mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        return 0;
    }
    let g = gf();
    g.exp[g.log[a as usize] as usize + g.log[b as usize] as usize]
}

/// Inverse of a non-zero field element.
// [@ANCHOR: mercury_arq_gf_inv]
fn gf_inv(a: u8) -> u8 {
    let g = gf();
    g.exp[255 - g.log[a as usize] as usize]
}

/// Coefficient of data piece `i` in piece `idx` of a block of `k` data pieces: the identity for data pieces, a Cauchy row 1/(j+y_i)
/// for repair piece j = idx - k with y_i = 256 - k + i.
// [@ANCHOR: mercury_arq_gen_coef]
fn gen_coef(k: usize, idx: usize, i: usize) -> u8 {
    if idx < k {
        return (idx == i) as u8;
    }
    let j = idx - k;
    let y = (256 - k) + i;
    gf_inv((j ^ y) as u8)
}

/// Piece `idx` (data or repair) of the block whose `k` data pieces are `data`.
// [@ANCHOR: mercury_arq_rs_piece]
pub fn rs_piece(data: &[Vec<u8>], idx: usize) -> Vec<u8> {
    let k = data.len();
    if idx < k {
        return data[idx].clone();
    }
    let p = data[0].len();
    let mut out = vec![0u8; p];
    for (i, d) in data.iter().enumerate() {
        let c = gen_coef(k, idx, i);
        if c != 0 {
            for (o, &v) in out.iter_mut().zip(d.iter()) {
                *o ^= gf_mul(c, v);
            }
        }
    }
    out
}

/// Rebuild the `k` data pieces from `k` distinct pieces `(index, bytes)`; None when the indices repeat or are out of range.
// [@ANCHOR: mercury_arq_rs_decode]
pub fn rs_decode(k: usize, pieces: &[(usize, Vec<u8>)]) -> Option<Vec<Vec<u8>>> {
    if !(1..256).contains(&k) || pieces.len() != k {
        return None;
    }
    let mut seen = [false; 256];
    let mut m = vec![vec![0u8; k]; k];
    let mut out: Vec<Vec<u8>> = Vec::with_capacity(k);
    for (r, (idx, bytes)) in pieces.iter().enumerate() {
        if *idx >= 256 || seen[*idx] {
            return None;
        }
        seen[*idx] = true;
        for (i, c) in m[r].iter_mut().enumerate() {
            *c = gen_coef(k, *idx, i);
        }
        out.push(bytes.clone());
    }
    for col in 0..k {
        let piv = (col..k).find(|&r| m[r][col] != 0)?;
        m.swap(col, piv);
        out.swap(col, piv);
        let inv = gf_inv(m[col][col]);
        if inv != 1 {
            for c in m[col].iter_mut() {
                *c = gf_mul(*c, inv);
            }
            for c in out[col].iter_mut() {
                *c = gf_mul(*c, inv);
            }
        }
        for r in 0..k {
            if r == col || m[r][col] == 0 {
                continue;
            }
            let f = m[r][col];
            let pivot_row = m[col].clone();
            for (x, &c) in m[r].iter_mut().zip(pivot_row.iter()) {
                *x ^= gf_mul(f, c);
            }
            let src = out[col].clone();
            for (o, &v) in out[r].iter_mut().zip(src.iter()) {
                *o ^= gf_mul(f, v);
            }
        }
    }
    Some(out)
}

/// CRC-32 (IEEE, reflected) continued from `crc` (start 0xFFFFFFFF, final XOR by the caller).
// [@ANCHOR: mercury_arq_crc32_step]
fn crc32_step(mut crc: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    crc
}

/// A block's check: CRC-32 over the session key (4 bytes, little endian), the block id, K and the application bytes.
// [@ANCHOR: mercury_arq_block_check]
pub fn block_check(key: u32, id: u8, k: usize, app: &[u8]) -> u32 {
    let mut h = key.to_le_bytes().to_vec();
    h.push(id);
    h.push(k as u8);
    !crc32_step(crc32_step(0xFFFF_FFFF, &h), app)
}

// ---- rung geometry outside a session (the host's estimates) --------------------------------------------------------------

/// Frames a keydown of at most `max_ms` holds on a mode: whole frames, at most 3 on DATAC15 and DATAC4, 1 to 15.
// [@ANCHOR: mercury_arq_mode_keydown_cap]
fn mode_keydown_cap(mode: Mode, max_ms: u32) -> usize {
    let mut cap = (max_ms as u64 / mode.air_ms()) as usize;
    if matches!(mode, Mode::Datac15 | Mode::Datac4) && cap > 3 {
        cap = 3;
    }
    cap.clamp(1, 15)
}

/// The silence between the frames of a round on a mode.
// [@ANCHOR: mercury_arq_mode_gap]
fn mode_gap(mode: Mode) -> u64 {
    if mode == Mode::Qam16c2 || mode.is_mfsk() {
        200
    } else {
        100
    }
}

/// Air time of `n` frames of a mode with their gaps.
// [@ANCHOR: mercury_arq_mode_round_air]
fn mode_round_air(mode: Mode, n: usize) -> u64 {
    n as u64 * mode.air_ms() + n.saturating_sub(1) as u64 * mode_gap(mode)
}

/// The BW2300 ladder's mode of a level, with the floor of `floor_air` ms (13500, or 27000 for the 500 Hz MFSK).
// [@ANCHOR: mercury_arq_floor_ladder_mode]
fn floor_ladder_mode(floor_air: u64, lv: usize) -> Mode {
    ladder_for(2300, floor_air > 20_000)[lv.min(NLEVELS - 1)]
}

/// One exchange at level `lv` (BW2300): the callee's longest round of that level with lead and tail, its longest control answer,
/// the turn gaps and the decode.
// [@ANCHOR: mercury_arq_exchange_ms]
fn exchange_ms(floor_air: u64, lv: usize) -> u64 {
    let m = floor_ladder_mode(floor_air, lv);
    let round = LEAD_MAX_MS + mode_round_air(m, mode_keydown_cap(m, MAX_KEYDOWN_MS)) + TAIL_MS;
    let ctl = LEAD_MAX_MS + floor_air.max(Mode::Datac16.air_ms()) + TAIL_MS;
    round + ctl + 2 * TG_MS + D_MFSK_MS + 2 * GUARD_MS
}

/// How long delivering what is left may take at a floor of `floor_air` ms: three exchanges at the floor. It depends on nothing but
/// the floor, so the relay's host can wait for it too.
// [@ANCHOR: mercury_arq_drain_budget_for]
pub fn drain_budget_for(floor_air: u64) -> u64 {
    3 * exchange_ms(floor_air, 0)
}

/// Application bytes one full round of level `lv` carries (BW2300): its frames, each the whole pieces its payload holds after the
/// headers, in the 23 byte pieces of a session on the floor and the 24 byte pieces of one above it.
// [@ANCHOR: mercury_arq_round_bytes]
pub fn round_bytes(floor_air: u64, lv: usize) -> usize {
    let m = floor_ladder_mode(floor_air, lv);
    let p = if lv == 0 { PIECE } else { PIECE_UP };
    let per_frame = (m.payload() - FRAME_HDR - SEG_HDR) / p * p;
    mode_keydown_cap(m, MAX_KEYDOWN_MS) * per_frame
}

/// The carousel's estimate of the time to deliver `queued` bytes at level `lv`: the keydown that may be on the air at the hang-up,
/// then one exchange per full round the bytes need.
// [@ANCHOR: mercury_arq_drain_estimate_ms]
pub fn drain_estimate_ms(floor_air: u64, lv: usize, queued: usize) -> u64 {
    let lv = lv.min(NLEVELS - 1);
    let m = floor_ladder_mode(floor_air, lv);
    let rounds = queued.div_ceil(round_bytes(floor_air, lv).max(1)) as u64;
    let on_air = LEAD_MAX_MS + mode_round_air(m, mode_keydown_cap(m, MAX_KEYDOWN_MS)) + TAIL_MS;
    on_air + rounds * exchange_ms(floor_air, lv)
}

// ---- frames ----------------------------------------------------------------------------------------------------------

/// The 14 bytes of a control message (POLL, REQ or STATUS).
// [@ANCHOR: mercury_arq_encode_ctl]
fn encode_ctl(m: &Msg) -> [u8; POLL_BYTES] {
    let snr = snr_code(m.snr_db) as u32;
    let mut b = [0u8; POLL_BYTES];
    let typ: u8 = match m.typ {
        Typ::Poll => {
            if m.ending {
                3
            } else {
                0
            }
        }
        Typ::Req => 1,
        _ => 2,
    };
    b[0] = typ << 6 | (m.has_data as u8) << 5 | ((m.poll_id & 0x0F) as u8) << 1 | m.ctl_deaf as u8;
    b[1] = ((m.level & 7) as u8) << 5 | ((m.n & 0x0F) as u8) << 1 | (snr & 1) as u8;
    b[2] = ((m.loss16 & 0x0F) as u8) << 4 | (m.base & 0x0F);
    let mut nb: u64 = 0;
    for o in 0..WIN {
        let v = if m.need[o] == UNSEEN {
            127
        } else {
            (m.need[o] & 0x7F) as u64
        };
        nb = nb << 7 | v;
    }
    for i in 0..7 {
        b[3 + i] = (nb >> (8 * (6 - i))) as u8;
    }
    b[10] = if m.gap < 0 { 255 } else { m.gap as u8 };
    b[11] = ((snr >> 3) as u8) << 5 | ((m.h_level & 7) as u8) << 2 | ((snr >> 1) & 3) as u8;
    b[12] = ((m.h_n & 0x0F) as u8) << 4 | (m.h_id & 0x0F) as u8;
    b[13] =
        (m.hi & 0x0F) << 4 | (m.unopened as u8) << 3 | (m.short_rung as u8) << 2 | (m.backlog & 3);
    b
}

/// A control message from 14 bytes; None for a field out of range (a corrupt frame that passed its CRC). `ladder` bounds the
/// frame counts by each level's keydown.
// [@ANCHOR: mercury_arq_decode_ctl]
fn decode_ctl(ladder: &[Mode; NLEVELS], b: &[u8]) -> Option<Msg> {
    if b.len() < POLL_BYTES {
        return None;
    }
    let t = b[0] >> 6;
    let mut m = Msg::new(match t {
        0 | 3 => Typ::Poll,
        1 => Typ::Req,
        _ => Typ::Status,
    });
    m.ending = t == 3;
    m.has_data = (b[0] >> 5) & 1 != 0;
    m.poll_id = ((b[0] >> 1) & 0x0F) as u32;
    m.ctl_deaf = b[0] & 1 != 0;
    m.level = (b[1] >> 5) as usize;
    m.n = ((b[1] >> 1) & 0x0F) as usize;
    m.loss16 = (b[2] >> 4) as i32;
    m.base = b[2] & 0x0F;
    let mut nb: u64 = 0;
    for i in 0..7 {
        nb = nb << 8 | b[3 + i] as u64;
    }
    for o in 0..WIN {
        let v = ((nb >> (7 * (WIN - 1 - o))) & 0x7F) as i32;
        m.need[o] = if v == 127 { UNSEEN } else { v };
    }
    m.gap = if b[10] == 255 { -1 } else { b[10] as i32 };
    m.snr_db =
        snr_of_code(((b[11] >> 5) as i32) << 3 | ((b[11] & 3) as i32) << 1 | (b[1] & 1) as i32);
    m.h_level = ((b[11] >> 2) & 7) as usize;
    m.h_n = (b[12] >> 4) as usize;
    m.h_id = (b[12] & 0x0F) as u32;
    m.hi = b[13] >> 4;
    m.unopened = (b[13] >> 3) & 1 != 0;
    m.short_rung = (b[13] >> 2) & 1 != 0;
    m.backlog = b[13] & 3;
    if m.level >= NLEVELS || m.h_level >= NLEVELS {
        return None;
    }
    if m.n > mode_keydown_cap(ladder[m.level], MAX_KEYDOWN_MS)
        || m.h_n > mode_keydown_cap(ladder[m.h_level], MAX_KEYDOWN_MS)
    {
        return None;
    }
    if m.need.iter().any(|&v| v != UNSEEN && v > MAX_K as i32) || m.gap >= MAX_K as i32 {
        return None;
    }
    Some(m)
}

/// A data frame: two header bytes, perhaps an inline poll, then up to eight segments of a 4 byte header and pieces of `p` bytes;
/// None for an invalid segment.
// [@ANCHOR: mercury_arq_decode_data]
fn decode_data(b: &[u8], p: usize) -> Option<Msg> {
    if b.len() < FRAME_HDR {
        return None;
    }
    let mut m = Msg::new(Typ::Data);
    m.left = (b[0] >> 4) as usize;
    m.unopened = (b[0] >> 3) & 1 != 0;
    m.slot = b[0] & 7;
    m.poll_id = (b[1] >> 4) as u32;
    m.hi = b[1] & 0x0F;
    if b.len() >= FRAME_HDR + SEG_HDR {
        m.ctl_deaf = b[FRAME_HDR + SEG_HDR - 1] & 1 != 0;
        m.pat_anchor = (b[FRAME_HDR + SEG_HDR - 1] >> 1) & 1 != 0;
    }
    let mut pos = FRAME_HDR;
    if b.len() >= FRAME_HDR + INLINE_CTL
        && (((b[pos] as u32) << 8 | b[pos + 1] as u32) >> 5) & 0x7F == CTL_SEG_K1
    {
        m.has_ctl = true;
        m.ctl
            .copy_from_slice(&b[pos + SEG_HDR..pos + SEG_HDR + POLL_BYTES]);
        pos += INLINE_CTL;
    }
    while pos + SEG_HDR <= b.len() && m.segs.len() < WIN {
        let h = u32::from_be_bytes([b[pos], b[pos + 1], b[pos + 2], b[pos + 3]]);
        let count = ((h >> 15) & 0x3F) as usize;
        if count == 0 {
            break;
        }
        let k = ((h >> 21) & 0x7F) as usize + 1;
        let pad = ((h >> 2) & 0x1F) as usize;
        pos += SEG_HDR;
        if k > MAX_K || pad >= p || pos + count * p > b.len() {
            return None;
        }
        m.segs.push(Seg {
            block: (h >> 28) as u8,
            k,
            count,
            first: ((h >> 7) & 0xFF) as usize,
            pad,
            pieces: b[pos..pos + count * p].to_vec(),
        });
        pos += count * p;
    }
    Some(m)
}

/// A segment header: block id (4 bits), K-1, piece count, first piece index, pad bytes.
// [@ANCHOR: mercury_arq_put_seg_hdr]
fn put_seg_hdr(out: &mut [u8], s: &SBlock, count: usize, first: usize, p: usize) {
    let pad = s.k * p - s.len;
    let h: u32 = ((s.id & 0x0F) as u32) << 28
        | ((s.k - 1) as u32) << 21
        | (count as u32) << 15
        | ((first & 0xFF) as u32) << 7
        | (pad as u32) << 2;
    out[..4].copy_from_slice(&h.to_be_bytes());
}

/// A block id sent modulo 16 as the full id nearest the window base.
// [@ANCHOR: mercury_arq_resolve16]
fn resolve16(base: u8, v4: i32) -> u8 {
    let mut d = (v4 - base as i32) & 0x0F;
    if d >= 8 {
        d -= 16;
    }
    (base as i32 + d) as u8
}

fn ceil_i(x: f64) -> i32 {
    x.ceil() as i32
}

// ---- the session core ---------------------------------------------------------------------------------------------------

// [@ANCHOR: mercury_arq_config]
/// Settings of one end of a session.
#[derive(Clone, Debug)]
pub struct Config {
    /// The caller is the session's timing master.
    pub master: bool,
    /// The session's bandwidth (500, 2300 or 2750 Hz).
    pub bw_hz: u32,
    /// The session's floor is the 500 Hz MFSK (a wider session connected there).
    pub floor_n32: bool,
    /// The session's CRC seed, which keys every block's check.
    pub block_key: u32,
    /// The longest keydown this station keys, ms (0 or 30000: the protocol's).
    pub max_keydown_ms: u32,
    /// The level the SNR starts the peer's rounds on (the start rung I chose or read; 0 when I hear it below the control mode).
    pub rx_level: usize,
    /// The level my rounds start on, from the ACCEPT (the caller); -1 until the peer's frames say (the callee).
    pub tx_level: i32,
    /// The top level the session allows.
    pub max_level: usize,
    /// How I hear the peer's control (0, DEAF_SNR, DEAF_HARD, DEAF_MFSK_TX).
    pub deaf: u8,
    /// How the peer hears mine.
    pub peer_deaf: u8,
    /// My reading of the peer's CALL or ACCEPT, dB (0 or NaN: none).
    pub my_snr: f32,
    /// The caller: the callee's reading of my CALL, from its ACCEPT (0 or NaN: none).
    pub peer_snr: f32,
}

impl Config {
    /// A station that transmits only MFSK, at a floor of `floor_air_ms` (13500, or 27000 for the 500 Hz MFSK): every frame is a
    /// floor frame and the level never leaves 0.
    // [@ANCHOR: mercury_arq_config_floor_only]
    pub fn floor_only(
        master: bool,
        floor_air_ms: u64,
        block_key: u32,
        max_keydown_ms: u32,
    ) -> Config {
        Config {
            master,
            bw_hz: 2300,
            floor_n32: floor_air_ms > 20_000,
            block_key,
            max_keydown_ms,
            rx_level: 0,
            tx_level: if master { 0 } else { -1 },
            max_level: 0,
            deaf: DEAF_MFSK_TX,
            peer_deaf: DEAF_MFSK_TX,
            my_snr: 0.0,
            peer_snr: 0.0,
        }
    }
}

// [@ANCHOR: mercury_arq_carousel]
/// One end of a carousel session.
pub struct Carousel {
    master: bool,
    key: u32,
    max_keydown_ms: u32,
    /// What says the peer is on the air (0 nothing, 1 sync, 2 preamble, 3 NAV, 4 busy): the host sets it.
    pub keyed: u8,
    txq: VecDeque<u8>,
    out: Vec<Out>,
    idle: bool,
    deadline: [u64; 4],
    last_carrier_ms: u64,
    heard_ms: u64,
    tx_busy: bool,
    held: Held,
    held_since: u64,
    ladder: [Mode; NLEVELS],
    max_level: usize,
    piece: usize,
    // SNR and deafness
    snr_ema: f32,
    snr_last: f32,
    snr_ms: u64,
    snr_valid: bool,
    peer_snr_db: f32,
    peer_snr_ms: u64,
    peer_snr_mine: f32,
    peer_snr_level: usize,
    peer_level_known: bool,
    peer_data_ms: u64,
    deaf: u8,
    peer_deaf: u8,
    snr_level: usize,
    rung: [Rung; NLEVELS],
    polls: u32,
    // M
    phase: Phase,
    phase_start: u64,
    mk: u8,
    mlog: Vec<MLog>,
    m_keyed: bool,
    m_heard_ever: bool,
    m_kind: Kd,
    m_kd: MLog,
    m_state: MState,
    plan: Kd,
    plan_lv: usize,
    plan_n: i32,
    m_heard: bool,
    s_answered: bool,
    kd_allowed: u64,
    overruns: u32,
    deliver_seq: u32,
    seq_at_ask: u32,
    plan_not_before: u64,
    last_lv: i32,
    last_nf: usize,
    last_mk: u8,
    idle_poll: bool,
    idle_backoff_ms: u64,
    traffic: bool,
    reqs: i32,
    offered: bool,
    ok_lv: i32,
    fell_back: bool,
    // S
    anc: Anchor,
    end_req: EndReq,
    hung_up: bool,
    req_lv: usize,
    req_n: i32,
    req_mk: u8,
    rx_mk: u8,
    s_tx_end: u64,
    rx_late: bool,
    s_prev_lv: i32,
    s_asked_new: bool,
    name_lv: usize,
    // sender
    sb: Vec<SBlock>,
    next_blk_id: u8,
    tx_level: i32,
    tx_n: usize,
    tx_poll_id: u8,
    tx_slot: u8,
    tx_pat_anchor: bool,
    tx_loss: f64,
    floor_waiting: bool,
    pat_waiting: bool,
    floor_silent: i32,
    floor_blk: u8,
    peer_has_data: bool,
    // receiver
    rx_level: usize,
    rx_data_lv: i32,
    round_lv: usize,
    loss_est: f64,
    polled_loss: f64,
    poll_id: u8,
    poll_level: usize,
    poll_n: i32,
    round_seen: i32,
    round_frames: i32,
    rx_tail: bool,
    status_seen: bool,
    silent_polls: i32,
    peer_unopened: bool,
    peer_hi: u8,
    peer_hi_known: bool,
    polled_base: u8,
    round_fresh: bool,
    stale_rounds: i32,
    failed: Option<&'static str>,
    rb: Vec<RBlock>,
    rbase: u8,
    done_in_round: i32,
    rx_break: bool,
    floor_patterns: i32,
    floor_streaming: bool,
    rx_run: usize,
    peer_last_msg: usize,
    peer_short: bool,
    peer_backlog: u8,
}

impl Carousel {
    /// A session end ready to `start`.
    // [@ANCHOR: mercury_arq_new]
    pub fn new(cfg: &Config) -> Carousel {
        let mk = if cfg.max_keydown_ms == 0 || cfg.max_keydown_ms > MAX_KEYDOWN_MS {
            MAX_KEYDOWN_MS
        } else {
            cfg.max_keydown_ms
        };
        let max_level = cfg.max_level.min(NLEVELS - 1);
        let mut c = Carousel {
            master: cfg.master,
            key: cfg.block_key,
            max_keydown_ms: mk,
            keyed: 0,
            txq: VecDeque::new(),
            out: Vec::new(),
            idle: false,
            deadline: [0; 4],
            last_carrier_ms: 0,
            heard_ms: 0,
            tx_busy: false,
            held: Held::None,
            held_since: 0,
            ladder: ladder_for(cfg.bw_hz, cfg.floor_n32),
            max_level,
            piece: PIECE_UP,
            snr_ema: 0.0,
            snr_last: 0.0,
            snr_ms: 0,
            snr_valid: false,
            peer_snr_db: f32::NAN,
            peer_snr_ms: 0,
            peer_snr_mine: f32::NAN,
            peer_snr_level: if cfg.tx_level >= 0 {
                cfg.tx_level as usize
            } else {
                cfg.rx_level
            }
            .min(max_level),
            peer_level_known: cfg.tx_level >= 0,
            peer_data_ms: 0,
            deaf: cfg.deaf,
            peer_deaf: cfg.peer_deaf,
            snr_level: cfg.rx_level.min(max_level),
            rung: [Rung::default(); NLEVELS],
            polls: 0,
            phase: Phase::Idle,
            phase_start: 0,
            mk: 0,
            mlog: Vec::new(),
            m_keyed: false,
            m_heard_ever: false,
            m_kind: Kd::None,
            m_kd: MLog::default(),
            m_state: MState::Wait,
            plan: Kd::None,
            plan_lv: 0,
            plan_n: 0,
            m_heard: false,
            s_answered: false,
            kd_allowed: 0,
            overruns: 0,
            deliver_seq: 0,
            seq_at_ask: 0,
            plan_not_before: 0,
            last_lv: 0,
            last_nf: 0,
            last_mk: 0,
            idle_poll: false,
            idle_backoff_ms: 0,
            traffic: false,
            reqs: 0,
            offered: false,
            ok_lv: -1,
            fell_back: false,
            anc: Anchor::default(),
            end_req: EndReq::None,
            hung_up: false,
            req_lv: 0,
            req_n: 0,
            req_mk: 0,
            rx_mk: 0,
            s_tx_end: 0,
            rx_late: false,
            s_prev_lv: -1,
            s_asked_new: false,
            name_lv: 0,
            sb: Vec::new(),
            next_blk_id: 0,
            tx_level: -1,
            tx_n: 0,
            tx_poll_id: 0,
            tx_slot: 0,
            tx_pat_anchor: false,
            tx_loss: 0.1,
            floor_waiting: false,
            pat_waiting: false,
            floor_silent: 0,
            floor_blk: 0,
            peer_has_data: false,
            rx_level: 0,
            rx_data_lv: -1,
            round_lv: 0,
            loss_est: 0.1,
            polled_loss: 0.0,
            poll_id: 0,
            poll_level: 0,
            poll_n: 0,
            round_seen: 0,
            round_frames: 0,
            rx_tail: false,
            status_seen: false,
            silent_polls: 0,
            peer_unopened: false,
            peer_hi: 0,
            peer_hi_known: false,
            polled_base: 0,
            round_fresh: false,
            stale_rounds: 0,
            failed: None,
            rb: (0..WIN).map(|_| RBlock::empty()).collect(),
            rbase: 0,
            done_in_round: 0,
            rx_break: false,
            floor_patterns: 0,
            floor_streaming: false,
            rx_run: 0,
            peer_last_msg: 0,
            peer_short: false,
            peer_backlog: 0,
        };
        c.seed_snr(cfg.my_snr, cfg.peer_snr);
        c
    }

    /// The connect's readings: mine of the peer's CALL or ACCEPT, and (the caller) the callee's of my CALL.
    // [@ANCHOR: mercury_arq_seed_snr]
    fn seed_snr(&mut self, mine: f32, peers: f32) {
        if mine == 0.0 || mine.is_nan() {
            return;
        }
        if self.deaf == DEAF_SNR && mine >= CTL_DEAF_OFF_DB {
            self.deaf = DEAF_HARD;
        }
        self.snr_ema = mine;
        self.snr_last = mine;
        self.snr_ms = 0;
        self.snr_valid = true;
        if peers != 0.0 && !peers.is_nan() {
            self.peer_snr_db = peers;
            self.peer_snr_ms = 1;
            self.peer_snr_mine = mine;
        }
    }

    /// Begin the session (the caller arms its first keydown, the callee starts listening).
    // [@ANCHOR: mercury_arq_start]
    pub fn start(&mut self, now: u64) {
        self.heard_ms = now;
        if self.master {
            self.piece = piece_for_start(self.peer_snr_level);
            self.tx_level = self.cap_tx(self.peer_snr_level) as i32;
            self.tx_n = 1;
            self.poll_level = self.snr_level;
            self.poll_n = 1;
            self.phase = Phase::Idle;
            self.phase_start = now;
            self.m_state = MState::Wait;
            self.arm(T_M, now);
        } else {
            self.piece = piece_for_start(self.snr_level);
            self.poll_level = self.snr_level;
            self.poll_n = 1;
            let lv = if self.deaf != 0 { 0 } else { self.poll_level };
            self.bind_rx(lv);
            self.s_heard_m(now);
        }
    }

    /// The application's bytes to send; follow with `on_app_data`.
    // [@ANCHOR: mercury_arq_app_write]
    pub fn app_write(&mut self, bytes: &[u8]) {
        self.txq.extend(bytes.iter().copied());
    }

    /// The actions asked since the last call.
    // [@ANCHOR: mercury_arq_take_out]
    pub fn take_out(&mut self) -> Vec<Out> {
        std::mem::take(&mut self.out)
    }

    /// Why the session can no longer be trusted (a block failed its check or did not decode), if so.
    // [@ANCHOR: mercury_arq_failed]
    pub fn failed(&self) -> Option<&'static str> {
        self.failed
    }

    /// Delivered both ways: nothing of mine open, everything the peer opened here.
    // [@ANCHOR: mercury_arq_is_drained]
    pub fn is_drained(&self) -> bool {
        !self.has_data() && self.peer_direction_done()
    }

    /// Nothing in flight either way.
    // [@ANCHOR: mercury_arq_is_idle]
    pub fn is_idle(&self) -> bool {
        if self.master {
            self.idle
        } else {
            !self.has_data() && self.peer_direction_done()
        }
    }

    /// Bytes taken from the application that the peer has not confirmed.
    // [@ANCHOR: mercury_arq_tx_inflight]
    pub fn tx_inflight(&self) -> usize {
        self.sb.iter().map(|s| s.app_len).sum()
    }

    /// Whether a pattern can arrive now (the detector runs only then).
    // [@ANCHOR: mercury_arq_expect_pattern]
    pub fn expect_pattern(&self) -> bool {
        (self.floor_waiting || self.pat_waiting) && !self.tx_busy
    }

    /// The earliest armed deadline, if any.
    // [@ANCHOR: mercury_arq_next_deadline]
    pub fn next_deadline(&self) -> Option<u64> {
        self.deadline.iter().copied().filter(|&d| d != 0).min()
    }

    /// The caller has heard the callee say its application hung up (M_END).
    // [@ANCHOR: mercury_arq_peer_ending]
    pub fn peer_ending(&self) -> bool {
        self.master && self.end_req == EndReq::Wish
    }

    /// How long after my last keydown the peer's next one may be on the air unsensed (Mercury 1.9.27): a PSK decoder reports no sync, a
    /// frame is found only once it has ended. The round my keydown asked for on a PSK rung, and the short control frame in front of
    /// it from a peer that hears me well; 0 when neither can come (`MERCURY_SPEC_LADDER.md` section 12).
    // [@ANCHOR: mercury_arq_unsensed_round_ms]
    pub fn unsensed_round_ms(&self) -> u64 {
        let mut ms = 0;
        if self.poll_n > 0 && self.lmode(self.poll_level).is_psk() {
            ms = self.s_round_ms(self.poll_level, self.poll_n as usize);
        }
        let snr = self.my_snr();
        if (self.master || !self.is_idle())
            && !self.peer_ctl_on_floor()
            && (snr.is_nan() || snr >= SNR_MIN_CTL_FAST_DB - CTL_FAST_MARGIN_DB)
        {
            ms += Mode::Pskc.air_ms() + CHAIN_GAP_MS;
        }
        ms
    }

    /// Keydowns of the caller's longer than the slot check allowed (always 0).
    // [@ANCHOR: mercury_arq_overruns]
    pub fn overruns(&self) -> u32 {
        self.overruns
    }

    /// The session's piece size.
    // [@ANCHOR: mercury_arq_piece]
    pub fn piece(&self) -> usize {
        self.piece
    }

    /// The mode my last round went on, if any.
    // [@ANCHOR: mercury_arq_tx_mode]
    pub fn tx_mode(&self) -> Option<Mode> {
        (self.last_nf > 0 && self.last_lv >= 0).then(|| self.lmode(self.last_lv as usize))
    }

    /// The mode the peer's data last came on, if any.
    // [@ANCHOR: mercury_arq_rx_mode]
    pub fn rx_mode(&self) -> Option<Mode> {
        (self.rx_data_lv >= 0).then(|| self.lmode(self.rx_data_lv as usize))
    }

    /// My control frames go on the floor (the peer hears me below the control mode).
    // [@ANCHOR: mercury_arq_peer_ctl_deaf]
    pub fn peer_ctl_deaf(&self) -> bool {
        self.ctl_on_floor()
    }

    /// The session's application has hung up: the caller's next ack says so, the callee's polls say so.
    // [@ANCHOR: mercury_arq_wish_end]
    pub fn wish_end(&mut self) {
        if self.master {
            self.hung_up = true;
        } else if self.end_req == EndReq::None {
            self.end_req = EndReq::Wish;
        }
    }

    /// The callee: its next slot carries the session's DISCONNECT.
    // [@ANCHOR: mercury_arq_request_end]
    pub fn request_end(&mut self) {
        if !self.master {
            self.end_req = EndReq::Slot;
        }
    }

    /// One line of state for the side-by-side harness (the same fields, in the same order, as the oracle driver prints).
    // [@ANCHOR: mercury_arq_state_line]
    pub fn state_line(&self) -> String {
        let ph = match self.phase {
            Phase::Idle => 0,
            Phase::Send => 1,
            Phase::Recv => 2,
        };
        let ms = match self.m_state {
            MState::Wait => 0,
            MState::Plan => 1,
            MState::Idle => 2,
        };
        let plan = self.plan as u8 as i32;
        let rungs: Vec<String> = self
            .rung
            .iter()
            .map(|r| format!("{:.4}/{:.4}/{}/{}", r.sent, r.lost, r.dead_run, r.rounds))
            .collect();
        format!(
            "idle={} busy={} ph={} ms={} plan={} mk={} pid={} txpid={} txn={} pn={} rs={}/{} fw={} fs={} reqs={} nsb={} rbase={} nid={} \
             pdata={} fpat={} fstr={} brk={} hi={} nm={} dl={} le={:.4} anc={} tl={} pl={} rl={} ok={} deaf={}/{} snr={:.2}{} pw={} r={}",
            self.idle as u8,
            self.tx_busy as u8,
            ph,
            ms,
            plan,
            self.mk,
            self.poll_id,
            self.tx_poll_id,
            self.tx_n,
            self.poll_n,
            self.round_seen,
            self.round_frames,
            self.floor_waiting as u8,
            self.floor_silent,
            self.reqs,
            self.sb.len(),
            self.rbase,
            self.next_blk_id,
            self.peer_has_data as u8,
            self.floor_patterns,
            self.floor_streaming as u8,
            self.rx_break as u8,
            self.peer_hi,
            self.mlog.len(),
            self.deadline.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(","),
            self.loss_est,
            self.anc.on as u8,
            self.tx_level,
            self.poll_level,
            self.rx_level,
            self.ok_lv,
            self.deaf,
            self.peer_deaf,
            self.snr_ema,
            if self.snr_valid { "" } else { "?" },
            self.pat_waiting as u8,
            rungs.join(","),
        )
    }
}

// ---- geometry of the session's ladder ---------------------------------------------------------------------------------------

impl Carousel {
    /// Arm timer `t` for time `at` (0 is stored as 1: 0 means disarmed).
    // [@ANCHOR: mercury_arq_arm]
    fn arm(&mut self, t: usize, at: u64) {
        self.deadline[t] = if at == 0 { 1 } else { at };
    }

    /// What says the peer is on the air, noting the carrier time when it does.
    // [@ANCHOR: mercury_arq_peer_keyed]
    fn peer_keyed(&mut self, now: u64) -> u8 {
        if self.keyed != 0 {
            self.last_carrier_ms = now;
        }
        self.keyed
    }

    /// Blocks open or application bytes waiting.
    // [@ANCHOR: mercury_arq_has_data]
    fn has_data(&self) -> bool {
        !self.sb.is_empty() || !self.txq.is_empty()
    }

    /// Application bytes not yet cut into a block.
    // [@ANCHOR: mercury_arq_unopened]
    fn unopened(&self) -> bool {
        !self.txq.is_empty()
    }

    /// The session's mode of a level.
    // [@ANCHOR: mercury_arq_lmode]
    fn lmode(&self, lv: usize) -> Mode {
        self.ladder[lv.min(NLEVELS - 1)]
    }

    /// Air time of one frame of a level.
    // [@ANCHOR: mercury_arq_level_air]
    fn level_air(&self, lv: usize) -> u64 {
        self.lmode(lv).air_ms()
    }

    /// Silence between the frames of a round of a level.
    // [@ANCHOR: mercury_arq_burst_gap]
    fn burst_gap(&self, lv: usize) -> u64 {
        mode_gap(self.lmode(lv))
    }

    /// Pieces one frame of a level carries.
    // [@ANCHOR: mercury_arq_pieces_per_frame]
    fn pieces_per_frame(&self, lv: usize) -> usize {
        (self.lmode(lv).payload() - FRAME_HDR - SEG_HDR) / self.piece
    }

    /// Air time of `n` frames of a level with their gaps.
    // [@ANCHOR: mercury_arq_round_air]
    fn round_air(&self, lv: usize, n: usize) -> u64 {
        mode_round_air(self.lmode(lv), n)
    }

    /// This station holds its keydowns shorter than the protocol's 30 s.
    // [@ANCHOR: mercury_arq_capped]
    fn capped(&self) -> bool {
        self.max_keydown_ms < MAX_KEYDOWN_MS
    }

    /// Frames a keydown of a level holds under this station's cap (the whole keydown, lead and tail too, fits it).
    // [@ANCHOR: mercury_arq_keydown_cap]
    fn keydown_cap(&self, lv: usize) -> usize {
        let m = self.lmode(lv);
        if !self.capped() {
            return mode_keydown_cap(m, MAX_KEYDOWN_MS);
        }
        let mut n = mode_keydown_cap(m, self.max_keydown_ms);
        while n > 1 && self.round_air(lv, n) + HEAD_MS + TAIL_MS > self.max_keydown_ms as u64 {
            n -= 1;
        }
        n
    }

    /// The most frames a keydown of the peer may hold on a level (the protocol cap, whatever this station holds itself to).
    // [@ANCHOR: mercury_arq_peer_keydown_cap]
    fn peer_keydown_cap(&self, lv: usize) -> usize {
        mode_keydown_cap(self.lmode(lv), MAX_KEYDOWN_MS)
    }

    /// The frames of mine that fit behind my control frame in one keydown under my cap (uncapped: `n`).
    // [@ANCHOR: mercury_arq_behind_ctl_n]
    fn behind_ctl_n(&self, lv: i32, n: usize) -> usize {
        if !self.capped() || n == 0 {
            return n;
        }
        let ctl = if self.ctl_on_floor() {
            self.level_air(0)
        } else {
            self.ctl_mode().air_ms()
        };
        let room = self.max_keydown_ms as i64
            - (HEAD_MS + TAIL_MS) as i64
            - ctl as i64
            - CHAIN_GAP_MS as i64;
        let mut n = n;
        while n > 0 && self.round_air(lv.max(0) as usize, n) as i64 > room {
            n -= 1;
        }
        n
    }

    /// The longest control frame the peer may answer with.
    // [@ANCHOR: mercury_arq_ctl_air_max]
    fn ctl_air_max(&self) -> u64 {
        Mode::Datac16.air_ms().max(self.level_air(0))
    }

    /// The longest control keydown of the callee, with lead and tail.
    // [@ANCHOR: mercury_arq_s_ctl_ms]
    fn s_ctl_ms(&self) -> u64 {
        LEAD_MAX_MS + self.ctl_air_max() + TAIL_MS
    }

    /// The callee's control keydown answering a keydown whose control-deaf bit is `deaf`.
    // [@ANCHOR: mercury_arq_s_ctl_for]
    fn s_ctl_for(&self, deaf: bool) -> u64 {
        LEAD_MAX_MS
            + if deaf {
                self.level_air(0)
            } else {
                Mode::Datac16.air_ms()
            }
            + TAIL_MS
    }

    /// The callee's keydown for a round of `n` frames of level `lv`, with lead and tail.
    // [@ANCHOR: mercury_arq_s_round_ms]
    fn s_round_ms(&self, lv: usize, n: usize) -> u64 {
        LEAD_MAX_MS + self.round_air(lv, n) + TAIL_MS
    }

    /// The longest S keydown of any level's full round (a pattern's answer when no round was heard).
    // [@ANCHOR: mercury_arq_r_cap_ms]
    fn r_cap_ms(&self) -> u64 {
        (0..NLEVELS)
            .map(|lv| self.s_round_ms(lv, self.peer_keydown_cap(lv)))
            .max()
            .unwrap_or(0)
    }

    /// The callee's longest floor round, with lead and tail.
    // [@ANCHOR: mercury_arq_r_floor_ms]
    fn r_floor_ms(&self) -> u64 {
        self.s_round_ms(0, self.peer_keydown_cap(0))
    }

    /// The latest a frame of a mode decodes after its end and still anchors an answer.
    // [@ANCHOR: mercury_arq_d_of_mode]
    fn d_of_mode(mode: Mode) -> u64 {
        if mode.is_mfsk() {
            D_MFSK_MS
        } else {
            D_OFDM_MS
        }
    }

    /// The period of an anchor's continuation slots: the round, room for the decode and the answer, guarded.
    // [@ANCHOR: mercury_arq_slot_period]
    fn slot_period(&self, d: u64, r: u64) -> u64 {
        r + d + D_MFSK_MS + 2 * GUARD_MS + self.s_ctl_ms()
    }

    /// How long a driver with data of its own holds the turn: 30 s, or two full rounds of the level if longer.
    // [@ANCHOR: mercury_arq_turn_quantum]
    fn turn_quantum(&self, lv: usize) -> u64 {
        TURN_QUANTUM_MS.max(2 * self.round_air(lv, self.keydown_cap(lv)))
    }

    /// The latest a turn ends: the quantum plus 15 s.
    // [@ANCHOR: mercury_arq_turn_cap]
    fn turn_cap(&self, lv: usize) -> u64 {
        self.turn_quantum(lv) + (TURN_CAP_MS - TURN_QUANTUM_MS)
    }

    /// A level no higher than the session's top.
    // [@ANCHOR: mercury_arq_cap_level]
    fn cap_level(&self, lv: usize) -> usize {
        lv.min(self.max_level)
    }

    /// The level my rounds may go on: the floor while I transmit only MFSK.
    // [@ANCHOR: mercury_arq_cap_tx]
    fn cap_tx(&self, lv: usize) -> usize {
        if self.peer_deaf == DEAF_MFSK_TX {
            0
        } else {
            self.cap_level(lv)
        }
    }
}

// ---- SNR and control deafness -------------------------------------------------------------------------------------------

impl Carousel {
    /// My reading of the peer for my control frames (NaN before the first).
    // [@ANCHOR: mercury_arq_my_snr]
    fn my_snr(&self) -> f32 {
        if self.snr_valid {
            self.snr_ema
        } else {
            f32::NAN
        }
    }

    /// How the peer hears me now: its last report, moved by as much as my reading has moved since (NaN when unknown).
    // [@ANCHOR: mercury_arq_peer_hears_me_db]
    fn peer_hears_me_db(&self) -> f32 {
        if self.peer_snr_ms == 0
            || self.peer_snr_db.is_nan()
            || self.peer_snr_mine.is_nan()
            || !self.snr_valid
        {
            return f32::NAN;
        }
        if self.snr_ms <= self.peer_snr_ms {
            return f32::NAN;
        }
        self.peer_snr_db + (self.snr_ema - self.peer_snr_mine)
    }

    /// My control goes on the floor (the peer hears me below the control mode).
    // [@ANCHOR: mercury_arq_ctl_on_floor]
    fn ctl_on_floor(&self) -> bool {
        if self.peer_deaf == 0 {
            return false;
        }
        if self.peer_deaf == DEAF_MFSK_TX {
            return true;
        }
        if self.peer_snr_db.partial_cmp(&CTL_DEAF_OFF_DB) != Some(std::cmp::Ordering::Less) {
            return true;
        }
        let db = self.peer_hears_me_db();
        !matches!(
            db.partial_cmp(&CTL_DEAF_OFF_DB),
            Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
        )
    }

    /// The mode of my control frames off the floor: the short PSKC to a peer that hears me at 3 dB or more (by how it says it hears
    /// me, moved by how I hear it since; a reading not yet moved counts as said), else DATAC16. The peer decodes both.
    // [@ANCHOR: mercury_arq_ctl_mode]
    fn ctl_mode(&self) -> Mode {
        let mut db = self.peer_hears_me_db();
        if db.is_nan() && self.peer_snr_ms != 0 {
            db = self.peer_snr_db;
        }
        if db >= SNR_MIN_CTL_FAST_DB {
            Mode::Pskc
        } else {
            Mode::Datac16
        }
    }

    /// The peer's control comes on the floor (I hear it below the control mode).
    // [@ANCHOR: mercury_arq_peer_ctl_on_floor]
    fn peer_ctl_on_floor(&self) -> bool {
        self.deaf != 0
    }

    /// A control message's SNR report: how the peer hears me, and the level that starts my rounds.
    // [@ANCHOR: mercury_arq_take_peer_snr]
    fn take_peer_snr(&mut self, now: u64, m: &Msg) {
        if m.snr_db.is_nan() {
            return;
        }
        self.peer_snr_db = m.snr_db;
        self.peer_snr_ms = now;
        self.peer_snr_mine = if self.snr_valid {
            self.snr_ema
        } else {
            f32::NAN
        };
        self.peer_snr_level = self.cap_tx(start_level(m.snr_db));
        self.peer_level_known = true;
    }

    /// The control-deaf bit of a frame of the peer's: does it hear my control mode.
    // [@ANCHOR: mercury_arq_note_peer_ctl_deaf]
    fn note_peer_ctl_deaf(&mut self, deaf: bool) {
        if self.peer_deaf == DEAF_MFSK_TX {
            return;
        }
        if deaf != (self.peer_deaf != 0) {
            self.peer_deaf = deaf as u8;
            if !deaf && self.deaf == DEAF_HARD {
                self.deaf = if self.snr_ema < CTL_DEAF_OFF_DB {
                    DEAF_SNR
                } else {
                    0
                };
            }
        }
    }

    /// A frame's SNR reading `r` (0: none) at `now`: the smoothed estimate, and my deafness to the control mode.
    // [@ANCHOR: mercury_arq_take_reading]
    fn take_reading(&mut self, now: u64, r: f32, mode: Mode, control: bool) {
        if r == 0.0 {
            return;
        }
        let mut ema = if self.snr_valid {
            0.7f32 * self.snr_ema + 0.3f32 * r
        } else {
            r
        };
        let mut ctl_only = control
            && self.snr_valid
            && self.peer_data_ms != 0
            && now.wrapping_sub(self.peer_data_ms) < CTL_READING_DATA_MS;
        if self.snr_valid && now >= self.heard_ms + S_FALLBACK_MS {
            ctl_only = false;
            if r < ema {
                ema = r;
            }
        }
        if !ctl_only {
            self.snr_ema = ema;
            if self.snr_valid {
                let (lo, hi) = if self.snr_last < r {
                    (self.snr_last, r)
                } else {
                    (r, self.snr_last)
                };
                if lo > self.snr_ema + SNR_GATE_DB {
                    self.snr_ema = lo;
                } else if hi < self.snr_ema - SNR_GATE_DB {
                    self.snr_ema = hi;
                }
            }
            self.snr_last = r;
            self.snr_ms = now;
            self.snr_valid = true;
            ema = self.snr_ema;
        }
        if self.deaf == DEAF_LOSS {
            if ema >= CTL_LOSS_OFF_DB {
                self.deaf = 0;
            }
        } else if self.deaf != DEAF_MFSK_TX
            && !(self.deaf == DEAF_HARD && (mode.is_mfsk() || mode.is_psk()))
        {
            let was = self.deaf != 0;
            let db = if !was && mode.is_mfsk() && r < ema {
                r
            } else {
                ema
            };
            let deaf = if was {
                db < CTL_DEAF_OFF_DB
            } else {
                db < CTL_DEAF_ON_DB
            };
            self.deaf = if deaf { DEAF_SNR } else { 0 };
        }
    }

    /// A data frame of the peer's heard: the first after a long while snaps the estimate up to its own reading.
    // [@ANCHOR: mercury_arq_peer_data_heard]
    fn peer_data_heard(&mut self, now: u64) {
        if (self.peer_data_ms == 0 || now.wrapping_sub(self.peer_data_ms) >= CTL_READING_DATA_MS)
            && self.snr_valid
            && self.snr_ms == now
            && self.snr_last > self.snr_ema + SNR_GATE_DB / 2.0
        {
            self.peer_snr_mine += self.snr_last - self.snr_ema;
            self.snr_ema = self.snr_last;
        }
        self.peer_data_ms = now;
    }

    /// Anything of the peer heard: ends a dark run (this round's ask-again bit stays).
    // [@ANCHOR: mercury_arq_peer_heard]
    fn peer_heard(&mut self, now: u64) {
        self.heard_ms = now;
        self.silent_polls &= SILENT_ASKED;
    }

    /// M: two asks unanswered while the peer is heard: its control does not reach me, so it goes on MFSK for a while.
    // [@ANCHOR: mercury_arq_ctl_deaf_on_asks]
    fn ctl_deaf_on_asks(&mut self, now: u64) {
        if self.reqs < 2 || self.deaf != 0 || now >= self.heard_ms + SILENT_MS {
            return;
        }
        if !self.snr_valid || self.snr_ema >= CTL_LOSS_OFF_DB {
            return;
        }
        self.deaf = DEAF_LOSS;
        self.arm(T_F, now + LOSS_HOLD_MS);
    }

    /// M: two floor rounds unanswered while the peer is heard: the same.
    // [@ANCHOR: mercury_arq_ctl_deaf_on_floor_silence]
    fn ctl_deaf_on_floor_silence(&mut self, now: u64) {
        if self.floor_silent < FLOOR_SILENT_LOSS
            || self.deaf != 0
            || now >= self.heard_ms + SILENT_MS
        {
            return;
        }
        self.deaf = DEAF_LOSS;
        self.arm(T_F, now + LOSS_HOLD_MS);
    }

    /// The control-loss hold is over: back to what my reading says.
    // [@ANCHOR: mercury_arq_ctl_loss_expired]
    fn ctl_loss_expired(&mut self) {
        if self.deaf != DEAF_LOSS {
            return;
        }
        self.deaf = if self.snr_valid && self.snr_ema < CTL_DEAF_OFF_DB {
            DEAF_SNR
        } else {
            0
        };
    }
}

// ---- link adaptation ----------------------------------------------------------------------------------------------------

impl Carousel {
    /// Raw piece bytes per ms of air of a level.
    // [@ANCHOR: mercury_arq_level_rate]
    fn level_rate(&self, lv: usize) -> f64 {
        (self.pieces_per_frame(lv) * self.piece) as f64 / self.level_air(lv) as f64
    }

    /// My reading is within the gate margin above the level's threshold (or below it).
    // [@ANCHOR: mercury_arq_level_marginal]
    fn level_marginal(&self, lv: usize) -> bool {
        self.snr_valid && self.snr_ema < self.lmode(lv).min_db() + SNR_GATE_DB
    }

    /// The fraction of frames a level delivers, optimistic where the SNR has room to spare.
    // [@ANCHOR: mercury_arq_level_delivery]
    fn level_delivery(&self, lv: usize) -> f64 {
        let r = &self.rung[lv];
        if self.level_marginal(lv) {
            (r.sent - r.lost) / (r.sent + 1.0)
        } else {
            1.0 - (r.lost + 0.5) / (r.sent + 2.0)
        }
    }

    /// Two dark rounds in a row (nothing of the peer at all).
    // [@ANCHOR: mercury_arq_level_dark]
    fn level_dark(&self) -> bool {
        self.silent_polls >= DARK_ROUNDS * SILENT_ROUND
    }

    /// A level has lost a run of frames, none delivered, too long to be chance.
    // [@ANCHOR: mercury_arq_level_dead]
    fn level_dead(&self, lv: usize) -> bool {
        let r = &self.rung[lv];
        if self.level_dark() {
            return r.dead_run >= 2;
        }
        let mut run = if self.level_marginal(lv) { 2 } else { DEAD_RUN };
        let mut p = r.p_ok;
        if p > 0.0 {
            if p > 0.95 {
                p = 0.95;
            }
            let need = (DEAD_P.ln() / (1.0 - p).ln()).ceil() as i32;
            if need > run {
                run = need;
            }
        }
        r.dead_run >= run
    }

    /// Score a round on a level: `frames` frames, a fraction `loss` lost.
    // [@ANCHOR: mercury_arq_measure_level]
    fn measure_level(&mut self, lv: usize, frames: i32, loss: f64, now: u64) {
        self.polls += 1;
        let polls = self.polls;
        let r = &mut self.rung[lv];
        r.sent = LV_DECAY * r.sent + frames as f64;
        r.lost = LV_DECAY * r.lost + frames as f64 * loss;
        if loss >= 1.0 {
            r.dead_run += frames;
        } else {
            r.dead_run = 0;
            r.p_ok = 1.0 - r.lost / r.sent;
        }
        if loss >= 0.5 {
            r.probe_fails += 1;
        } else {
            r.probe_fails = 0;
        }
        r.rounds += 1;
        r.round_at = polls;
        r.probe_at = now;
        r.backoff_ms = if loss >= 0.9 {
            if r.backoff_ms == 0 {
                DEAD_PROBE_MS
            } else if r.backoff_ms * 2 > DEAD_PROBE_MAX_MS {
                DEAD_PROBE_MAX_MS
            } else {
                r.backoff_ms * 2
            }
        } else {
            0
        };
    }

    /// The SNR says the level cannot work, and it has not delivered well itself.
    // [@ANCHOR: mercury_arq_level_gated]
    fn level_gated(&self, lv: usize) -> bool {
        self.snr_valid
            && self.snr_ema < self.lmode(lv).min_db() - SNR_GATE_DB
            && !(self.rung[lv].sent >= 3.0 && self.level_delivery(lv) >= 0.7)
    }

    /// May the level be chosen: not dead, not gated, and not above a dead one unless it has delivered itself.
    // [@ANCHOR: mercury_arq_level_allowed]
    fn level_allowed(&self, lv: usize) -> bool {
        if self.level_dead(lv) || self.level_gated(lv) {
            return false;
        }
        for b in 0..lv {
            if self.level_dead(b) {
                return self.rung[lv].sent - self.rung[lv].lost >= 0.5;
            }
        }
        true
    }

    /// A dead or locked-out level comes back for a probe after its backoff (never a gated one).
    // [@ANCHOR: mercury_arq_reprobe_due]
    fn reprobe_due(&self, lv: usize, now: u64) -> bool {
        if self.level_gated(lv) {
            return false;
        }
        let r = &self.rung[lv];
        let wait = if r.backoff_ms != 0 {
            r.backoff_ms
        } else {
            DEAD_PROBE_MS
        };
        now.wrapping_sub(r.probe_at) >= wait
    }

    /// The fixed cost of a round besides its frames.
    // [@ANCHOR: mercury_arq_round_overhead]
    fn round_overhead(&self, lv: usize) -> u64 {
        if lv == 0 {
            return FLOOR_OVERHEAD_MS;
        }
        if self.ctl_on_floor() {
            ROUND_OVERHEAD_MS - 4400 + self.level_air(0)
        } else {
            ROUND_OVERHEAD_MS
        }
    }

    /// The share of a round of `frames` frames that is the frames' air.
    // [@ANCHOR: mercury_arq_air_fraction]
    fn air_fraction(&self, lv: usize, frames: usize) -> f64 {
        let air = self.round_air(lv, frames) as f64;
        air / (air + self.round_overhead(lv) as f64)
    }

    /// Frames a level has earned: one more than it delivered recently (twice that with room to spare or once proven); full rounds
    /// for a clean level the SNR says works.
    // [@ANCHOR: mercury_arq_level_earned]
    fn level_earned(&self, lv: usize) -> usize {
        let r = &self.rung[lv];
        let got = r.sent - r.lost;
        let proven = r.sent >= PROVEN_FRAMES && r.lost < 0.05;
        let marginal = self.level_marginal(lv);
        if !marginal && self.snr_valid && got >= 0.5 && r.lost < 0.05 {
            return self.keydown_cap(lv);
        }
        1 + (if (marginal || !self.snr_valid) && !proven {
            got
        } else {
            2.0 * got
        }) as usize
    }

    /// What a measured level delivers per ms, in the rounds it has earned.
    // [@ANCHOR: mercury_arq_level_goodput]
    fn level_goodput(&self, lv: usize) -> f64 {
        let frames = self.level_earned(lv).min(self.keydown_cap(lv));
        self.level_rate(lv) * self.level_delivery(lv) * self.air_fraction(lv, frames)
    }

    /// The most a level could deliver: no loss, full rounds.
    // [@ANCHOR: mercury_arq_level_potential]
    fn level_potential(&self, lv: usize) -> f64 {
        self.level_rate(lv) * self.air_fraction(lv, self.keydown_cap(lv))
    }

    /// Polls before a measured level above the best is probed again.
    // [@ANCHOR: mercury_arq_probe_every]
    fn probe_every(&self, lv: usize) -> u32 {
        if !self.level_marginal(lv) || self.level_delivery(lv) >= PROBE_UP_DELIVERY {
            return PROBE_EVERY;
        }
        PROBE_EVERY << self.rung[lv].probe_fails.min(3)
    }

    /// The lower of my two latest readings, for falls.
    // [@ANCHOR: mercury_arq_low_reading]
    fn low_reading(&self) -> f32 {
        if self.snr_last < self.snr_ema {
            self.snr_last
        } else {
            self.snr_ema
        }
    }

    /// Where a fall back goes no higher than: the SNR's start level, lower if the latest reading says so.
    // [@ANCHOR: mercury_arq_fall_level]
    fn fall_level(&self, top: usize) -> usize {
        if !self.snr_valid {
            return top;
        }
        self.cap_level(start_level(self.low_reading())).min(top)
    }

    /// The measured level that delivers most a second (-1: none measured), and its goodput.
    // [@ANCHOR: mercury_arq_best_level]
    fn best_level(&self) -> (i32, f64) {
        let mut best: i32 = -1;
        let mut best_gp = -1.0f64;
        for lv in 0..=self.max_level {
            if self.rung[lv].rounds == 0 || !self.level_allowed(lv) {
                continue;
            }
            let gp = self.level_goodput(lv);
            if gp > best_gp {
                best_gp = gp;
                best = lv as i32;
            }
        }
        (best, best_gp)
    }

    /// What the callee takes the peer's next message to be, for `no_marginal_probe`: what it said, or, with nothing said, as long as
    /// its last one.
    // [@ANCHOR: mercury_arq_s_probe_want]
    fn s_probe_want(&self) -> usize {
        let want = self.s_peer_expect();
        if want == 0 && self.peer_backlog == 0 && self.peer_has_data && self.peer_last_msg != 0 {
            return self.peer_next_guess();
        }
        want
    }

    /// No probe of a rung within half the gate of its threshold for a short message (Mercury 1.9.27): one frame carries it on the
    /// rung that delivers best, and the probe wins nothing. A rung with more room is still probed, and so is anything for a peer
    /// whose backlog is not short (`want` 0). From the floor (best 0) the probe stays.
    // [@ANCHOR: mercury_arq_no_marginal_probe]
    fn no_marginal_probe(&self, lv: usize, want: usize) -> usize {
        let (best, _) = self.best_level();
        if best > 0
            && lv as i32 > best
            && self.snr_valid
            && self.snr_ema < self.lmode(lv).min_db() + SNR_GATE_DB / 2.0
            && want != 0
            && want <= BL_SMALL_BYTES
        {
            return best as usize;
        }
        lv
    }

    /// The level to ask the peer's next round on.
    // [@ANCHOR: mercury_arq_choose_level]
    fn choose_level(&self, now: u64) -> usize {
        let (best, best_gp) = self.best_level();
        if best < 0 {
            let mut top = if self.polls != 0 {
                self.fall_level(self.snr_level)
            } else {
                self.snr_level
            };
            if self.snr_valid && !self.ctl_on_floor() {
                let up = self.cap_level(start_level(self.low_reading()));
                if up > top && self.rung[up].rounds == 0 && self.level_allowed(up) {
                    top = up;
                }
            }
            if self.rung[top].rounds == 0 {
                return top;
            }
            for lv in (1..top).rev() {
                if self.rung[lv].rounds == 0 {
                    return lv;
                }
            }
            return 0;
        }
        let best = best as usize;
        if best_gp <= 0.0 && best > 0 {
            let from = self.fall_level(best - 1);
            for lv in (0..=from).rev() {
                if self.rung[lv].rounds == 0 {
                    return lv;
                }
            }
        }
        if self.level_delivery(best) < PROBE_UP_DELIVERY
            || self.rung[best].sent - self.rung[best].lost < 0.5
        {
            return best;
        }
        for up in best + 1..=self.max_level {
            let r = &self.rung[up];
            if r.rounds != 0
                && r.round_at == self.polls
                && r.sent < 3.0
                && r.lost < 0.05
                && self.level_allowed(up)
                && self.level_potential(up) > best_gp
                && !(self.snr_valid && self.snr_ema < self.lmode(up).min_db() - SNR_GATE_DB / 2.0)
            {
                return up;
            }
        }
        if self.snr_valid && !self.ctl_on_floor() {
            let up = self.cap_level(start_level(self.snr_ema));
            if up > best && self.level_potential(up) > best_gp {
                let go = if self.level_allowed(up) {
                    self.rung[up].rounds == 0
                        || self.polls - self.rung[up].round_at >= self.probe_every(up)
                } else {
                    self.reprobe_due(up, now)
                };
                if go {
                    return up;
                }
            }
        }
        for up in best + 1..=self.max_level {
            if self.level_potential(up) <= best_gp {
                continue;
            }
            if self.rung[up].rounds == 0
                && self.snr_valid
                && self.snr_ema < self.lmode(up).min_db() - SNR_GATE_DB / 2.0
            {
                break;
            }
            if !self.level_allowed(up) {
                if !self.reprobe_due(up, now) {
                    break;
                }
            } else if self.rung[up].rounds != 0
                && self.polls - self.rung[up].round_at < self.probe_every(up)
            {
                break;
            }
            return up;
        }
        best
    }

    /// The level a poll of mine may name while I hear the peer's control only on MFSK: the floor, or a one-frame probe.
    // [@ANCHOR: mercury_arq_deaf_rung]
    fn deaf_rung(&self, lv: usize) -> usize {
        if self.deaf == 0 {
            return lv;
        }
        if (self.deaf == DEAF_HARD || self.deaf == DEAF_LOSS)
            && lv > 0
            && self.level_earned(lv) <= 1
        {
            lv
        } else {
            0
        }
    }

    /// The level at or below `lv` whose round carrying `bytes` is shortest; `n` shrinks to that round's frames.
    // [@ANCHOR: mercury_arq_short_rung]
    fn short_rung(&self, lv: usize, bytes: usize, n: &mut i32) -> usize {
        if lv <= 1 || bytes == 0 {
            return lv;
        }
        let failing = bytes <= BL_SMALL_BYTES && self.level_delivery(lv) < SHORT_RUNG_FAILING;
        let margin = if failing {
            0.0
        } else {
            self.loss_est * 1.3 + 0.05
        };
        let pieces =
            ((bytes + BLOCK_CHECK) as f64 / self.piece as f64 * (1.0 + margin)).ceil() as usize;
        let (mut best, mut best_n) = (lv, 0usize);
        let mut best_air = u64::MAX;
        for l in (1..=lv).rev() {
            if l != lv && !self.level_allowed(l) {
                continue;
            }
            let ppf = self.pieces_per_frame(l);
            if ppf < 1 {
                continue;
            }
            let k = pieces.div_ceil(ppf);
            if k > self.keydown_cap(l) {
                continue;
            }
            let a = self.round_air(l, k);
            if a < best_air {
                best_air = a;
                best = l;
                best_n = k;
            }
        }
        if best != lv || (best_n > 0 && (best_n as i32) < *n) {
            *n = best_n as i32;
        }
        best
    }

    /// The peer's next message before it says: as long as its last one, or a short one.
    // [@ANCHOR: mercury_arq_peer_next_guess]
    fn peer_next_guess(&self) -> usize {
        let b = if self.peer_last_msg != 0 {
            self.peer_last_msg
        } else {
            BL_SMALL_BYTES
        };
        if b <= BL_MEDIUM_BYTES {
            b
        } else {
            0
        }
    }

    /// The peer's backlog as it last said, in bytes: 0 when unknown or large.
    // [@ANCHOR: mercury_arq_peer_backlog_bytes]
    fn peer_backlog_bytes(&self) -> usize {
        if !self.peer_short {
            return 0;
        }
        match self.peer_backlog {
            1 => BL_SMALL_BYTES,
            2 => BL_MEDIUM_BYTES,
            _ => 0,
        }
    }

    /// What the caller expects the callee to send, for the level of a poll.
    // [@ANCHOR: mercury_arq_m_peer_expect]
    fn m_peer_expect(&self) -> usize {
        if !self.peer_short {
            return 0;
        }
        if self.peer_backlog == 0 {
            return self.peer_next_guess();
        }
        self.peer_backlog_bytes()
    }

    /// What the callee expects of the caller's next round: what is still missing, else its hinted backlog.
    // [@ANCHOR: mercury_arq_s_peer_expect]
    fn s_peer_expect(&self) -> usize {
        let out = self.peer_outstanding();
        if out >= 0 && !self.peer_unopened {
            let mut want = 0usize;
            for o in 0..out {
                let r = &self.rb[(self.rbase.wrapping_add(o as u8) as usize) % WIN];
                if !r.known {
                    return self.peer_backlog_bytes();
                }
                if !r.done {
                    want += (r.k - r.have) * self.piece;
                }
            }
            if want != 0 {
                return want;
            }
        }
        self.peer_backlog_bytes()
    }

    /// The callee's ack names the shortest level for the caller's next (likely short) message.
    // [@ANCHOR: mercury_arq_s_idle_rung]
    fn s_idle_rung(&self, now: u64) -> usize {
        if !self.peer_short {
            return 0;
        }
        if self.deaf != 0 || self.poll_level == 0 {
            return 0;
        }
        let mut lv = if self.s_prev_lv >= 1 {
            self.s_prev_lv as usize
        } else {
            self.choose_level(now)
        };
        let mut n = 1;
        if self.snr_valid && !self.ctl_on_floor() {
            let db = self.low_reading() - SNR_GATE_DB;
            let start = self.cap_level(start_level(db));
            if start > lv && self.level_allowed(start) {
                lv = start;
            }
        }
        let guess = self.peer_next_guess();
        if lv <= 1 || guess == 0 {
            return 0;
        }
        self.short_rung(lv, guess, &mut n)
    }

    /// Both directions in one exchange: above the floor, control getting through both ways, little loss, and room under my cap.
    // [@ANCHOR: mercury_arq_both_ok]
    fn both_ok(&self, lv: usize) -> bool {
        lv > 0
            && self.tx_level > 0
            && !self.ctl_on_floor()
            && !self.peer_ctl_on_floor()
            && self.loss_est < 0.3
            && self.tx_loss < 0.3
            && (self.inline_poll() || self.behind_ctl_n(self.tx_level, 1) > 0)
    }

    /// A level whose first frame holds an inline poll and still a piece.
    // [@ANCHOR: mercury_arq_inline_ok]
    fn inline_ok(&self, lv: usize) -> bool {
        lv > 0
            && self.lmode(lv).payload() as i64 - (FRAME_HDR + INLINE_CTL) as i64
                >= (SEG_HDR + PIECE_UP) as i64
    }

    /// My next poll with a round rides inside the round: on a level that holds it, that my last round got an answer on.
    // [@ANCHOR: mercury_arq_inline_poll]
    fn inline_poll(&self) -> bool {
        self.tx_level > 0 && self.inline_ok(self.tx_level as usize) && self.ok_lv == self.tx_level
    }
}

// ---- sender ---------------------------------------------------------------------------------------------------------------

impl Carousel {
    /// Hand the frames to the host and mark the transmitter busy; the caller's keydown is checked against the length it was cleared for.
    // [@ANCHOR: mercury_arq_keydown]
    fn keydown(&mut self, fr: Vec<Frame>) {
        if self.master && self.kd_allowed != 0 {
            let mut len = HEAD_MS + TAIL_MS;
            for (i, f) in fr.iter().enumerate() {
                len += f.mode.air_ms() + if i > 0 { f.gap_ms as u64 } else { 0 };
            }
            if len > self.kd_allowed {
                self.overruns += 1;
            }
            self.kd_allowed = 0;
        }
        self.tx_busy = true;
        self.out.push(Out::Keydown(fr));
    }

    /// Listen for the peer's data on a level.
    // [@ANCHOR: mercury_arq_bind_rx]
    fn bind_rx(&mut self, lv: usize) {
        self.rx_level = lv;
        let m = self.lmode(lv);
        self.out.push(Out::Bind(m));
    }

    /// Pieces in a block cut for a level: about a minute of its air, at least 8, at most 96.
    // [@ANCHOR: mercury_arq_block_k_for]
    fn block_k_for(&self, lv: usize) -> usize {
        let frames = BLOCK_AIR_MS.div_ceil(self.level_air(lv)) as usize;
        (frames * self.pieces_per_frame(lv)).clamp(BLOCK_MIN_K, MAX_K)
    }

    /// Cut the next block from the application's bytes: its data and the 4 byte check, in pieces.
    // [@ANCHOR: mercury_arq_open_block]
    fn open_block(&mut self, max_k: usize) {
        let p = self.piece;
        let take = (max_k * p - BLOCK_CHECK).min(self.txq.len());
        if take == 0 {
            return;
        }
        let app: Vec<u8> = self.txq.drain(..take).collect();
        let id = self.next_blk_id;
        self.next_blk_id = self.next_blk_id.wrapping_add(1);
        let len = take + BLOCK_CHECK;
        let k = len.div_ceil(p);
        let mut flat = vec![0u8; k * p];
        flat[..take].copy_from_slice(&app);
        let chk = block_check(self.key, id, k, &app);
        flat[take..take + BLOCK_CHECK].copy_from_slice(&chk.to_le_bytes());
        let data = flat.chunks(p).map(|c| c.to_vec()).collect();
        self.sb.push(SBlock {
            id,
            k,
            len,
            next: 0,
            need: k as i32,
            app_len: take,
            resend: -1,
            sent: 0,
            round_sent: 0,
            stopped: false,
            data,
        });
    }

    /// A poll's view of my blocks: retire the delivered ones, set what the rest still need.
    // [@ANCHOR: mercury_arq_apply_need]
    fn apply_need(&mut self, m: &Msg) {
        let mut keep = Vec::new();
        let mut retired = 0usize;
        for mut b in std::mem::take(&mut self.sb) {
            let off = ((b.id as i32) - (m.base as i32)) & 0x0F;
            let need = if off >= WIN as i32 {
                0
            } else if m.need[off as usize] == UNSEEN {
                b.k as i32
            } else {
                m.need[off as usize]
            };
            if need == 0 {
                retired += b.app_len;
                continue;
            }
            b.need = need;
            b.stopped = false;
            b.resend = if off == 0 && m.gap >= 0 && (m.gap as usize) < b.k {
                m.gap
            } else {
                -1
            };
            keep.push(b);
        }
        self.sb = keep;
        if retired > 0 {
            self.out.push(Out::Confirmed(retired));
        }
    }

    /// Build a round of at most `n` frames of level `lv` answering `poll_id`, frame 0 starting `reserve0` bytes in (an inline poll's
    /// room); empty when there is nothing to send.
    // [@ANCHOR: mercury_arq_build_round]
    fn build_round(&mut self, lv: usize, n: usize, poll_id: u8, reserve0: usize) -> Vec<Frame> {
        let p = self.piece;
        let margin = self.tx_loss * 1.3 + 0.05;
        let ppf = self.pieces_per_frame(lv) as i32;
        let mut queued: i32 = self
            .sb
            .iter()
            .map(|b| ceil_i(b.need as f64 * (1.0 + margin)))
            .sum();
        let floor = lv == 0;
        let mut live = 0;
        while live < self.sb.len() && self.sb[live].stopped {
            live += 1;
        }
        while queued < n as i32 * ppf
            && self.sb.len() < WIN
            && self.unopened()
            && !(floor && live < self.sb.len())
            && (self.sb.is_empty() || self.next_blk_id.wrapping_sub(self.sb[0].id) < WIN as u8)
        {
            let k = self.block_k_for(lv);
            self.open_block(k);
            let last = self.sb.last().map(|b| b.need).unwrap_or(0);
            queued += ceil_i(last as f64 * (1.0 + margin));
        }
        if self.sb.is_empty() || n < 1 {
            return Vec::new();
        }
        for b in self.sb.iter_mut() {
            b.round_sent = 0;
        }
        let mut fb = 0usize;
        let mut nsb = self.sb.len();
        if floor {
            let mut live = 0;
            while live < self.sb.len() && self.sb[live].stopped {
                live += 1;
            }
            fb = if live < self.sb.len() { live } else { 0 };
            if fb != 0 {
                self.sb.swap(0, fb);
            }
            nsb = 1;
            self.floor_blk = self.sb[0].id;
        }
        let mode = self.lmode(lv);
        let room = mode.payload();
        let gap = self.burst_gap(lv) as u32;
        let mut want: Vec<i32> = self.sb[..nsb]
            .iter()
            .map(|b| ceil_i(b.need as f64 * (1.0 + margin)))
            .collect();
        let want_total: i32 = want.iter().sum();
        let frames = ((want_total + ppf - 1) / ppf).clamp(1, n as i32) as usize;
        let mut out: Vec<Frame> = Vec::new();
        let mut b = 0usize;
        while out.len() < frames {
            let nf = out.len();
            let mut x = vec![0u8; room];
            let mut pos = FRAME_HDR + if nf == 0 { reserve0 } else { 0 };
            let mut nseg = 0usize;
            let mut last_block: u8 = 0;
            // The piece the receiver's in-order stream waits on goes first, with the next one.
            if nf == 0 {
                for r in 0..nsb {
                    let s = &mut self.sb[r];
                    if s.resend < 0 {
                        continue;
                    }
                    let first = s.resend as usize;
                    let count = (s.k - first).min(2);
                    if room < pos + SEG_HDR + count * p {
                        break;
                    }
                    put_seg_hdr(&mut x[pos..], s, count, first, p);
                    pos += SEG_HDR;
                    for i in 0..count {
                        x[pos..pos + p].copy_from_slice(&s.data[first + i]);
                        pos += p;
                    }
                    s.resend = -1;
                    nseg += 1;
                    break;
                }
            }
            while room >= pos + SEG_HDR + p && nseg < WIN {
                while b < nsb && want[b] <= 0 {
                    b += 1;
                }
                let mut bb = b;
                if bb >= nsb {
                    bb = 0;
                    if nseg > 0 && last_block == self.sb[0].id {
                        break;
                    }
                }
                let s = &mut self.sb[bb];
                let hdr = pos;
                let first = s.next;
                let mut count = 0usize;
                pos += SEG_HDR;
                while room >= pos + p && count < 63 && (bb != b || want[bb] > 0) {
                    let piece = rs_piece(&s.data, s.next);
                    x[pos..pos + p].copy_from_slice(&piece);
                    s.next = (s.next + 1) % 256;
                    if s.sent < 256 {
                        s.sent += 1;
                    }
                    s.round_sent += 1;
                    pos += p;
                    count += 1;
                    if bb == b {
                        want[bb] -= 1;
                    }
                }
                put_seg_hdr(&mut x[hdr..], s, count, first, p);
                last_block = s.id;
                nseg += 1;
                if bb != b {
                    break;
                }
            }
            fill_room(&mut x, pos);
            out.push(Frame {
                bytes: x,
                gap_ms: if nf > 0 { gap } else { 0 },
                mode,
            });
            while b < nsb && want[b] <= 0 {
                b += 1;
            }
            if b >= nsb {
                break;
            }
        }
        if fb != 0 {
            self.sb.swap(0, fb);
        }
        let nf = out.len();
        let unopened = self.unopened();
        for (i, f) in out.iter_mut().enumerate() {
            f.bytes[0] = ((nf - 1 - i) as u8) << 4 | (unopened as u8) << 3 | (self.tx_slot & 7);
            f.bytes[1] = (poll_id & 0x0F) << 4 | (self.next_blk_id.wrapping_sub(1) & 0x0F);
            if self.deaf != 0 {
                f.bytes[FRAME_HDR + SEG_HDR - 1] |= 1;
            }
            if self.tx_pat_anchor {
                f.bytes[FRAME_HDR + SEG_HDR - 1] |= 2;
            }
        }
        out
    }

    /// The frames my next round takes: what the receiver asked for, capped; the caller adds one when that finishes what it holds.
    // [@ANCHOR: mercury_arq_round_n]
    fn round_n(&self) -> usize {
        let n = self.tx_n;
        let lv = self.tx_level.max(0) as usize;
        let cap = self.keydown_cap(lv);
        if n > cap {
            return cap;
        }
        if !self.master || self.tx_level <= 0 || n >= cap {
            return n;
        }
        let margin = self.tx_loss * 1.3 + 0.05;
        let mut pieces: i32 = self
            .sb
            .iter()
            .map(|b| ceil_i(b.need as f64 * (1.0 + margin)))
            .sum();
        let pend = self.txq.len();
        if pend > 0 {
            pieces += ceil_i((pend + BLOCK_CHECK) as f64 / self.piece as f64 * (1.0 + margin)) + 1;
        }
        let ppf = self.pieces_per_frame(lv) as i32;
        if pieces > n as i32 * ppf && pieces <= (n as i32 + 1) * ppf {
            n + 1
        } else {
            n
        }
    }

    /// Key my round as the peer last directed, answering `id`; a status when there is nothing to send. False then.
    // [@ANCHOR: mercury_arq_send_round]
    fn send_round(&mut self, id: u8) -> bool {
        let n = self.round_n();
        let lv = self.tx_level.max(0) as usize;
        let fr = self.build_round(lv, n, id, 0);
        if fr.is_empty() {
            self.send_status(id);
            return false;
        }
        self.floor_waiting = self.tx_level == 0;
        self.pat_waiting = self.tx_level > 0;
        self.last_lv = self.tx_level;
        self.last_nf = fr.len();
        self.last_mk = id;
        self.traffic = true;
        self.keydown(fr);
        true
    }

    /// A control frame: on DATAC16 or PSKC, or on the floor behind the mark to a peer that hears me below the control mode.
    // [@ANCHOR: mercury_arq_put_ctl]
    fn put_ctl(&self, m: &Msg) -> Frame {
        if self.ctl_on_floor() {
            let mode = self.lmode(0);
            let mut b = vec![0u8; mode.payload()];
            b[0] = CTL_MARK;
            b[1..1 + POLL_BYTES].copy_from_slice(&encode_ctl(m));
            Frame {
                bytes: b,
                gap_ms: 0,
                mode,
            }
        } else {
            Frame {
                bytes: encode_ctl(m).to_vec(),
                gap_ms: 0,
                mode: self.ctl_mode(),
            }
        }
    }

    /// The backlog hint: how much I still hold, in classes.
    // [@ANCHOR: mercury_arq_my_backlog]
    fn my_backlog(&self) -> u8 {
        let b: usize = self.txq.len()
            + self
                .sb
                .iter()
                .map(|s| s.need.max(0) as usize * self.piece)
                .sum::<usize>();
        if b == 0 {
            0
        } else if b <= BL_SMALL_BYTES {
            1
        } else if b <= BL_MEDIUM_BYTES {
            2
        } else {
            3
        }
    }

    /// A STATUS control frame: the poll answered and the sender's hints, when it has no round to send.
    // [@ANCHOR: mercury_arq_send_status]
    fn send_status(&mut self, id: u8) {
        let mut m = Msg::new(Typ::Status);
        m.gap = 0;
        m.poll_id = id as u32;
        m.hi = self.next_blk_id.wrapping_sub(1);
        m.snr_db = self.my_snr();
        m.ctl_deaf = self.deaf != 0;
        m.has_data = self.has_data();
        m.unopened = self.unopened();
        m.short_rung = true;
        m.backlog = self.my_backlog();
        let f = self.put_ctl(&m);
        self.keydown(vec![f]);
    }

    /// M, no answer to my round: ask where the peer stands, naming the round.
    // [@ANCHOR: mercury_arq_send_req]
    fn send_req(&mut self, id: u8) {
        let mut m = Msg::new(Typ::Req);
        m.gap = 0;
        m.poll_id = id as u32;
        m.level = self.last_lv.max(0) as usize;
        m.n = self.last_nf;
        m.h_id = self.last_mk as u32;
        m.has_data = self.has_data();
        m.unopened = self.unopened();
        m.hi = self.next_blk_id.wrapping_sub(1);
        m.snr_db = self.my_snr();
        m.ctl_deaf = self.deaf != 0;
        m.short_rung = true;
        m.backlog = self.my_backlog();
        let f = self.put_ctl(&m);
        self.keydown(vec![f]);
    }

    /// My round came back answered by a pattern. False if no round of mine was out.
    // [@ANCHOR: mercury_arq_tx_on_pattern]
    fn tx_on_pattern(&mut self, kind: u8) -> bool {
        if !(self.floor_waiting || self.pat_waiting) {
            return false;
        }
        if self.pat_waiting {
            self.pat_waiting = false;
            let tx_loss = self.tx_loss;
            for sb in self.sb.iter_mut() {
                let got = if kind == PATTERN_ACK {
                    sb.round_sent
                } else {
                    (sb.round_sent as f64 * (1.0 - tx_loss)).floor() as i32
                };
                sb.need = if sb.need > got { sb.need - got } else { 0 };
                sb.round_sent = 0;
            }
            return true;
        }
        self.floor_waiting = false;
        self.floor_silent = 0;
        self.tx_n = self.keydown_cap(0);
        if kind == PATTERN_BREAK {
            let fb = self.floor_blk;
            for b in self.sb.iter_mut() {
                if b.id == fb && b.sent >= b.k as i32 {
                    b.stopped = true;
                    b.need = 0;
                    b.resend = -1;
                }
            }
        }
        true
    }
}

// ---- receiver -------------------------------------------------------------------------------------------------------------

impl Carousel {
    /// The peer's blocks not yet delivered, from my base to the highest it has opened; -1 when unknown.
    // [@ANCHOR: mercury_arq_peer_outstanding]
    fn peer_outstanding(&self) -> i32 {
        if !self.peer_hi_known {
            return -1;
        }
        let d = self.peer_hi.wrapping_sub(self.rbase) as i8 as i32;
        if d < 0 {
            0
        } else {
            d + 1
        }
    }

    /// How many frames of level `lv` to ask for next: what it has earned, what fits the rest of the turn, what is still needed.
    // [@ANCHOR: mercury_arq_poll_size]
    fn poll_size(&self, lv: usize, now: u64) -> i32 {
        let mut cap = self.keydown_cap(lv).min(self.level_earned(lv));
        if self.master && self.has_data() {
            let held = now.wrapping_sub(self.phase_start) as i64;
            let left = self.turn_cap(lv) as i64 - held;
            let fit = if left > 0 {
                (left / (self.level_air(lv) + self.burst_gap(lv)) as i64) as usize
            } else {
                1
            };
            cap = cap.min(fit.max(1));
        }
        let out = self.peer_outstanding();
        if out >= 0 && !self.peer_unopened {
            let margin = self.loss_est * 1.3 + 0.05;
            let mut want = 0i32;
            let mut all_known = true;
            for o in 0..out {
                let r = &self.rb[(self.rbase.wrapping_add(o as u8) as usize) % WIN];
                if !r.known {
                    all_known = false;
                    break;
                }
                if !r.done {
                    want += ceil_i((r.k - r.have) as f64 * (1.0 + margin));
                }
            }
            if all_known {
                let ppf = self.pieces_per_frame(lv) as i32;
                let need = ((want + ppf - 1) / ppf).max(0) as usize;
                if need < cap {
                    cap = need;
                }
            }
        }
        cap.max(1) as i32
    }

    /// Rebuild a block whose pieces are in, and check it; a failure ends the session's trust.
    // [@ANCHOR: mercury_arq_decode_block]
    fn decode_block(&mut self, slot: usize) {
        let p = self.piece;
        let r = &mut self.rb[slot];
        let pieces: Vec<(usize, Vec<u8>)> = (0..256)
            .filter(|&i| r.got[i])
            .take(r.k)
            .map(|i| (i, r.piece[i][..p].to_vec()))
            .collect();
        r.done = true;
        self.done_in_round += 1;
        let Some(data) = rs_decode(r.k, &pieces) else {
            self.failed.get_or_insert("a block did not decode");
            return;
        };
        for (i, d) in data.into_iter().enumerate() {
            r.piece[i][..p].copy_from_slice(&d);
        }
        if r.len < BLOCK_CHECK {
            self.failed.get_or_insert("a block failed its check");
            return;
        }
        let len = r.len - BLOCK_CHECK;
        let mut app = Vec::with_capacity(len);
        for off in 0..len {
            app.push(r.piece[off / p][off % p]);
        }
        let mut want = 0u32;
        for i in 0..BLOCK_CHECK {
            want |= (r.piece[(len + i) / p][(len + i) % p] as u32) << (8 * i);
        }
        if block_check(self.key, r.id, r.k, &app) != want {
            self.failed.get_or_insert("a block failed its check");
        }
    }

    /// Hand data to the application in order, sliding the window; the block at the base streams as far as its data pieces run.
    // [@ANCHOR: mercury_arq_deliver_in_order]
    fn deliver_in_order(&mut self) {
        let p = self.piece;
        while self.failed.is_none() {
            let slot = self.rbase as usize % WIN;
            let r = &mut self.rb[slot];
            if !r.known {
                break;
            }
            let len = r.len - BLOCK_CHECK;
            let upto = if r.done {
                len
            } else {
                let mut j = 0;
                while j < r.k && r.got[j] {
                    j += 1;
                }
                (j * p).min(len)
            };
            if upto > r.delivered {
                let buf: Vec<u8> = (r.delivered..upto)
                    .map(|off| r.piece[off / p][off % p])
                    .collect();
                self.rx_run += buf.len();
                r.delivered = upto;
                self.deliver_seq += 1;
                self.out.push(Out::Deliver(buf));
            }
            if !self.rb[slot].done {
                break;
            }
            self.rb[slot] = RBlock::empty();
            self.rbase = self.rbase.wrapping_add(1);
        }
    }

    /// Everything the peer opened has been delivered and it has nothing unopened.
    // [@ANCHOR: mercury_arq_peer_direction_done]
    fn peer_direction_done(&self) -> bool {
        self.status_seen || (!self.peer_unopened && self.peer_outstanding() == 0)
    }

    /// Take the pieces of one data frame into the receive window.
    // [@ANCHOR: mercury_arq_take_pieces]
    fn take_pieces(&mut self, m: &Msg) {
        let p = self.piece;
        for sg in &m.segs {
            let off = ((sg.block as i32) - (self.rbase as i32)) & 0x0F;
            if off >= WIN as i32 {
                self.rx_break = true;
                continue;
            }
            let slot = (self.rbase.wrapping_add(off as u8) as usize) % WIN;
            let r = &mut self.rb[slot];
            if !r.known {
                r.known = true;
                r.id = self.rbase.wrapping_add(off as u8);
                r.k = sg.k;
                r.len = sg.k * p - sg.pad;
            } else if sg.k != r.k || sg.k * p - sg.pad != r.len {
                self.failed.get_or_insert("two frames disagree on a block");
                continue;
            }
            if r.done {
                self.rx_break = true;
                continue;
            }
            self.round_fresh = true;
            for q in 0..sg.count {
                let i = (sg.first + q) % 256;
                if !r.got[i] && r.have < r.k {
                    r.got[i] = true;
                    r.piece[i][..p].copy_from_slice(&sg.pieces[q * p..(q + 1) * p]);
                    r.have += 1;
                }
            }
            if r.have >= r.k {
                self.decode_block(slot);
                self.rx_break = true;
            }
        }
        self.peer_unopened = m.unopened;
        self.peer_hi = resolve16(self.rbase, m.hi as i32);
        self.peer_hi_known = true;
        self.status_seen = false;
    }

    /// A poll's content: my receive window, my reading of the peer, and my own hints.
    // [@ANCHOR: mercury_arq_fill_poll]
    fn fill_poll(&mut self) -> Msg {
        let mut m = Msg::new(Typ::Poll);
        m.base = self.rbase;
        self.polled_base = self.rbase;
        for o in 0..WIN {
            let r = &self.rb[(self.rbase.wrapping_add(o as u8) as usize) % WIN];
            m.need[o] = if !r.known {
                UNSEEN
            } else if r.done {
                0
            } else {
                (r.k - r.have) as i32
            };
        }
        m.gap = -1;
        let h = &self.rb[self.rbase as usize % WIN];
        if h.known && !h.done {
            if let Some(i) = (0..h.k).find(|&i| !h.got[i]) {
                m.gap = i as i32;
            }
        }
        m.loss16 = (self.loss_est * 15.0).round() as i32;
        m.has_data = self.has_data();
        m.hi = self.next_blk_id.wrapping_sub(1);
        m.unopened = self.unopened();
        m.snr_db = self.my_snr();
        m.ctl_deaf = self.deaf != 0;
        m.short_rung = true;
        m.backlog = self.my_backlog();
        m
    }

    /// Below the floor's exit with nothing to send, a real poll only every 12 floor rounds; else every 4.
    // [@ANCHOR: mercury_arq_floor_poll_every]
    fn floor_poll_every(&self) -> i32 {
        let deep =
            self.snr_valid && self.snr_ema < SNR_MIN_DATAC15_DB - FLOOR_DEEP_DB && !self.has_data();
        if deep {
            FLOOR_POLL_EVERY_DEEP
        } else {
            FLOOR_POLL_EVERY
        }
    }

    /// Score a round of the peer's on level `lv` as `frames` frames of which `round_seen` came.
    // [@ANCHOR: mercury_arq_rx_score]
    fn rx_score(&mut self, lv: usize, frames: i32, now: u64) {
        let loss = (1.0 - self.round_seen as f64 / frames as f64).max(0.0);
        self.loss_est = 0.5 * self.loss_est + 0.5 * loss;
        self.measure_level(lv, frames, loss, now);
    }

    /// S: the most frames the caller's round can have held, from the end of my keydown to the round's end as its frames said.
    // [@ANCHOR: mercury_arq_s_round_fit]
    fn s_round_fit(&self, lv: usize) -> i32 {
        if self.master
            || self.s_tx_end == 0
            || !self.anc.on
            || self.anc.kind != Anc::Round
            || self.anc.eh <= self.s_tx_end + TAIL_MS
        {
            return 0;
        }
        let g = self.burst_gap(lv);
        let per = self.level_air(lv) + g;
        ((self.anc.eh - TAIL_MS - self.s_tx_end + g + per / 2) / per) as i32
    }

    /// M: the same bound on the callee's round, which answers my last poll.
    // [@ANCHOR: mercury_arq_m_round_fit]
    fn m_round_fit(&self, lv: usize, now: u64) -> i32 {
        if !self.master {
            return 0;
        }
        let mut found: Option<&MLog> = None;
        for l in &self.mlog {
            if l.flags & LOG_PAT == 0 && l.mk == self.poll_id && found.is_none_or(|f| l.e > f.e) {
                found = Some(l);
            }
        }
        let Some(l) = found else {
            return 0;
        };
        let lo = l.e + l.tg;
        if now <= lo + TAIL_MS {
            return 0;
        }
        let g = self.burst_gap(lv);
        let per = self.level_air(lv) + g;
        ((now - TAIL_MS - lo + g + per / 2) / per) as i32
    }

    /// The caller carried this round with its poll, which said its size.
    // [@ANCHOR: mercury_arq_rx_round_declared]
    fn rx_round_declared(&self) -> bool {
        !self.master && self.anc.on && self.anc.kind == Anc::Both
    }

    /// A round's size: what its frames said, or what I asked for, bounded by what fits.
    // [@ANCHOR: mercury_arq_rx_round_size]
    fn rx_round_size(&self, now: u64) -> i32 {
        let frames = if self.round_frames > 0 {
            self.round_frames
        } else {
            1
        };
        if self.rx_tail || self.poll_n <= frames || self.rx_round_declared() {
            return frames;
        }
        let lv = self.round_lv;
        let fit = if self.master {
            self.m_round_fit(lv, now)
        } else {
            self.s_round_fit(lv)
        };
        if fit == 0 || fit >= self.poll_n {
            return self.poll_n;
        }
        fit.max(frames)
    }

    /// Score the round just heard on level `lv` at its size.
    // [@ANCHOR: mercury_arq_rx_measure]
    fn rx_measure(&mut self, lv: usize, now: u64) {
        let frames = self.rx_round_size(now);
        self.rx_score(lv, frames, now);
    }

    /// What to ask the sender next: a poll (level, frames), a pattern, or the final ack.
    // [@ANCHOR: mercury_arq_rx_next]
    fn rx_next(&mut self, now: u64) -> (Kd, usize, i32) {
        if self.peer_direction_done() {
            if self.rx_run > 0 {
                self.peer_last_msg = self.rx_run;
                self.rx_run = 0;
            }
            return (Kd::Done, 0, 0);
        }
        let floor = self.poll_level == 0;
        let mut lv = self.no_marginal_probe(self.choose_level(now), self.s_probe_want());
        if floor && lv > 0 && !(self.snr_valid && self.snr_ema >= SNR_MIN_DATAC15_DB) {
            lv = 0;
        }
        lv = self.deaf_rung(lv);
        if self.round_seen > 0 && self.poll_level == 0 {
            self.floor_streaming = true;
        }
        let window_full = self.peer_hi_known
            && self.peer_hi.wrapping_add(1).wrapping_sub(self.polled_base) as usize >= WIN - 2;
        if self.round_seen > 0 {
            self.stale_rounds = if self.round_fresh {
                0
            } else {
                self.stale_rounds + 1
            };
        }
        let stuck = self.stale_rounds >= 2;
        if floor
            && lv == 0
            && self.floor_streaming
            && self.floor_patterns < self.floor_poll_every()
            && !window_full
            && !stuck
        {
            self.floor_patterns += 1;
            return (
                if self.rx_break {
                    Kd::PatBreak
                } else {
                    Kd::PatAck
                },
                0,
                0,
            );
        }
        let mut n = self.poll_size(lv, now);
        lv = self.short_rung(lv, self.s_peer_expect(), &mut n);
        let frames = self.rx_round_size(now);
        let loss = 1.0 - self.round_seen as f64 / frames as f64;
        if lv > 0
            && lv == self.poll_level
            && self.rx_level == self.poll_level
            && n == self.asked_n()
            && !self.status_seen
            && self.round_seen > 0
            && loss <= self.polled_loss + 0.05
            && self.floor_patterns < FLOOR_POLL_EVERY
            && !window_full
        {
            let whole = self.round_seen >= self.round_frames && self.rx_tail;
            self.floor_patterns += 1;
            return (if whole { Kd::PatAck } else { Kd::PatBreak }, 0, 0);
        }
        (Kd::Poll, lv, n)
    }

    /// A frame of the peer's round on level `lv`: its pieces, counted toward the round when `counts` (floor frames always).
    // [@ANCHOR: mercury_arq_rx_frame]
    fn rx_frame(&mut self, m: &Msg, lv: usize, counts: bool) {
        self.take_pieces(m);
        if !m.segs.is_empty() {
            self.rx_data_lv = lv as i32;
        }
        let floor_frame = lv == 0 && self.poll_level == 0;
        if floor_frame {
            self.floor_streaming = true;
        }
        if counts || floor_frame {
            self.round_seen += 1;
            self.round_frames = self.round_seen + m.left as i32;
            self.round_lv = lv;
            if m.left == 0 {
                self.rx_tail = true;
            }
        }
        self.deliver_in_order();
    }
}

// ---- the caller: deciding, and keying when it may ----------------------------------------------------------------------

impl Carousel {
    /// When the callee's slot `i` of a logged keydown opens.
    // [@ANCHOR: mercury_arq_mslot_lo]
    fn mslot_lo(l: &MLog, i: u8) -> u64 {
        l.e + l.tg + i as u64 * l.p
    }

    /// The latest the callee's slot `i` of a logged keydown may end.
    // [@ANCHOR: mercury_arq_mslot_hi]
    fn mslot_hi(l: &MLog, i: u8) -> u64 {
        Self::mslot_lo(l, i) + l.d + l.r
    }

    /// Log a keydown of mine that ended at `e`, with the slots it opens for the callee.
    // [@ANCHOR: mercury_arq_m_log_add]
    fn m_log_add(&mut self, e: u64) {
        // My keydown before this one ended at prev_e: data of the callee's heard since is a round this keydown answers.
        let prev_e = self.mlog.last().map_or(0, |l| l.e);
        let after_round = self.peer_data_ms != 0 && self.peer_data_ms > prev_e;
        self.mlog.retain(|l| Self::mslot_hi(l, l.k) + GUARD_MS > e);
        if self.mlog.len() == MLOG_MAX {
            self.mlog.remove(0);
        }
        let mut l = self.m_kd;
        l.e = e;
        l.done = 0;
        l.tg = TG_MS;
        l.flags = if self.m_kind == Kd::PatAck || self.m_kind == Kd::PatBreak {
            LOG_PAT
        } else {
            0
        } | if after_round { LOG_AFTER_ROUND } else { 0 };
        self.mlog.push(l);
    }

    /// The earliest time from `s` at which I may key for `len` ms: clear, with a guard either side, of every slot the callee could use.
    // [@ANCHOR: mercury_arq_m_free_from]
    fn m_free_from(&self, mut s: u64, len: u64) -> u64 {
        let mut moved = true;
        while moved {
            moved = false;
            for l in &self.mlog {
                for i in 0..=l.k {
                    if l.done & (1 << i) != 0 {
                        continue;
                    }
                    let (lo, hi) = (Self::mslot_lo(l, i), Self::mslot_hi(l, i));
                    if s < hi + GUARD_MS && lo < s + len + GUARD_MS {
                        s = hi + GUARD_MS;
                        moved = true;
                    }
                }
            }
        }
        s
    }

    /// Mark a slot used, and abandon the slots of every older keydown.
    // [@ANCHOR: mercury_arq_m_close_from]
    fn m_close_from(&mut self, j: usize, i: u8) {
        self.mlog[j].done |= 1 << i;
        for o in 0..j {
            self.mlog[o].done = 0xFF;
        }
    }

    /// The callee keys once per slot: a keydown of its heard ending at `te` closes the slot it went in (its frames name keydown and slot).
    // [@ANCHOR: mercury_arq_m_close_slot]
    fn m_close_slot(&mut self, te: u64, mk: i32, pat: bool, slot: i32) {
        let ds = D_MFSK_MS;
        if slot >= 0 {
            let mut hits = 0;
            let mut hj = 0;
            for (j, l) in self.mlog.iter().enumerate() {
                if slot > l.k as i32 || (l.done & (1 << slot) != 0 && l.flags & LOG_WATCHED == 0) {
                    continue;
                }
                let lpat = l.flags & LOG_PAT != 0;
                if if pat {
                    !lpat
                } else {
                    lpat || l.mk as i32 != mk
                } {
                    continue;
                }
                if Self::mslot_lo(l, slot as u8) <= te && te <= Self::mslot_hi(l, slot as u8) + ds {
                    hits += 1;
                    hj = j;
                }
            }
            if hits == 1 {
                // A keydown whose slots m_watch freed on silence alone is found by a frame that names it: the callee did answer it
                // and I missed that, and it is continuing. The slots up to this one are over, the ones after it open again.
                let l = &mut self.mlog[hj];
                if l.flags & LOG_WATCHED != 0 {
                    l.flags = (l.flags & !LOG_WATCHED) | LOG_KEPT;
                    l.done = ((1u16 << slot) - 1) as u8;
                }
                self.m_close_from(hj, slot as u8);
                return;
            }
        }
        let mut hits = 0;
        let (mut hj, mut hi_) = (0, 0u8);
        for (j, l) in self.mlog.iter().enumerate() {
            for i in 0..=l.k {
                if l.done & (1 << i) != 0 {
                    continue;
                }
                if Self::mslot_lo(l, i) <= te && te <= Self::mslot_hi(l, i) + ds {
                    hits += 1;
                    hj = j;
                    hi_ = i;
                }
            }
        }
        if hits == 1 {
            self.mlog[hj].done |= 1 << hi_;
        }
    }

    /// A status saying the callee has nothing: it sent no round on that anchor, so none of the poll's continuation slots will be used.
    // [@ANCHOR: mercury_arq_m_close_spent]
    fn m_close_spent(&mut self, te: u64, mk: i32) {
        let ds = D_MFSK_MS;
        let mut hits = 0;
        let mut hj = 0;
        for (j, l) in self.mlog.iter().enumerate() {
            if l.flags & LOG_PAT != 0 || l.mk as i32 != mk {
                continue;
            }
            if Self::mslot_lo(l, 0) <= te && te <= Self::mslot_hi(l, 0) + ds {
                hits += 1;
                hj = j;
            }
        }
        if hits != 1 || self.mlog[hj].done == 0xFF {
            return;
        }
        self.m_close_from(hj, 0);
        self.mlog[hj].done = 0xFF;
    }

    /// Watch the air through the callee's answer slot: a slot with nothing on the air frees its continuation slots.
    // [@ANCHOR: mercury_arq_m_watch]
    fn m_watch(&mut self, now: u64) {
        if !self.master {
            return;
        }
        self.peer_keyed(now);
        let mut next = 0u64;
        let mut freed = false;
        let lc = self.last_carrier_ms;
        for l in self.mlog.iter_mut() {
            if l.k == 0 || l.flags & (LOG_PAT | LOG_KEPT) != 0 || l.done & 1 != 0 {
                continue;
            }
            let (lo, hi) = (Self::mslot_lo(l, 0), Self::mslot_hi(l, 0));
            if now < hi {
                let t = if now < lo { lo } else { now + WATCH_MS }.min(hi);
                if next == 0 || t < next {
                    next = t;
                }
            } else if lc < lo && l.flags & LOG_AFTER_ROUND != 0 {
                // After a round of the callee's I heard it is mid-stream, and its silence is no sign it has stopped: a continuation
                // either way, so the slots stay as they are.
                l.flags |= LOG_KEPT;
            } else if lc < lo {
                l.done = 0xFF;
                l.flags |= LOG_WATCHED;
                freed = true;
            }
        }
        if next != 0 {
            self.arm(T_W, next);
        }
        if freed && self.m_state == MState::Plan && !self.tx_busy {
            self.arm(T_M, now);
        }
    }

    /// Listen before talk: true (timer `t` re-armed) when I must wait for the peer to be off the air for a guard.
    // [@ANCHOR: mercury_arq_defer_if_busy]
    fn defer_if_busy(&mut self, t: usize, now: u64) -> bool {
        if self.tx_busy {
            self.arm(t, now + CARRIER_CHECK_MS);
            return true;
        }
        let k = self.peer_keyed(now);
        let holding = self.held == Held::Carrier || self.held == Held::CarrierSaid;
        let reserved = k == 2 || k == 3;
        if reserved && holding && now.saturating_sub(self.held_since) >= CARRIER_HOLD_MAX_MS {
            return false;
        }
        if k != 0 {
            if self.held != Held::Carrier && self.held != Held::CarrierSaid {
                self.held = Held::Carrier;
                self.held_since = now;
            } else if self.held == Held::Carrier && now.saturating_sub(self.held_since) >= 2000 {
                self.held = Held::CarrierSaid;
            }
            self.arm(t, now + CARRIER_CHECK_MS);
            return true;
        }
        if self.last_carrier_ms != 0 && now < self.last_carrier_ms + GUARD_MS {
            self.arm(t, self.last_carrier_ms + GUARD_MS);
            return true;
        }
        false
    }

    /// The frames last asked for (the size stays, negated, after an ack-only poll).
    // [@ANCHOR: mercury_arq_asked_n]
    fn asked_n(&self) -> i32 {
        self.poll_n.abs()
    }

    /// A poll for `n` frames of level `lv` (the final ack when `n` is 0) answering keydown `id`; with `with_round`, my own round
    /// goes in the same keydown (inline in its first frame, or after the control frame). Returns the frames of my round.
    // [@ANCHOR: mercury_arq_send_poll_ex]
    fn send_poll_ex(&mut self, lv: usize, n: i32, id: u8, with_round: bool, m_end: bool) -> usize {
        let mut m = self.fill_poll();
        m.ending =
            (!self.master && self.end_req == EndReq::Wish && self.peer_direction_done()) || m_end;
        m.poll_id = id as u32;
        m.level = lv;
        m.n = n as usize;
        self.poll_id = id;
        self.seq_at_ask = self.deliver_seq;
        self.polled_loss = m.loss16 as f64 / 15.0;
        self.rx_break = false;
        self.floor_patterns = 0;
        self.floor_streaming = false;
        if n != 0 {
            self.poll_level = lv;
            self.poll_n = n;
            self.bind_rx(lv);
        } else if self.name_lv > 0 {
            m.level = self.name_lv;
            self.poll_level = self.name_lv;
            self.bind_rx(self.name_lv);
            self.s_prev_lv = self.name_lv as i32;
        } else if !self.master && self.peer_short && self.rx_level > 0 {
            m.level = self.rx_level;
        }
        if n == 0 && self.poll_n > 0 {
            self.poll_n = -self.poll_n;
        }
        self.name_lv = 0;
        self.round_seen = 0;
        self.round_frames = n;
        self.status_seen = false;
        self.done_in_round = 0;
        self.round_fresh = false;
        self.rx_tail = false;
        let inl = with_round && self.inline_poll();
        let mut rn = if with_round && self.tx_level >= 0 {
            self.round_n()
        } else {
            0
        };
        if !inl {
            rn = self.behind_ctl_n(self.tx_level, rn);
        }
        let mut round: Vec<Frame> = Vec::new();
        if rn > 0 {
            let tl = self.tx_level as usize;
            round = self.build_round(tl, rn, id, if inl { INLINE_CTL } else { 0 });
            if !round.is_empty() {
                if !inl {
                    round[0].gap_ms = CHAIN_GAP_MS as u32;
                }
                self.last_lv = self.tx_level;
                self.last_nf = round.len();
                self.last_mk = id;
                self.traffic = true;
                self.pat_waiting = self.tx_level > 0;
                m.h_level = tl;
                m.h_n = round.len();
                m.h_id = id as u32;
                m.hi = self.next_blk_id.wrapping_sub(1);
                m.unopened = self.unopened();
            }
        }
        let nd = round.len();
        if inl && nd > 0 {
            let p = &mut round[0].bytes[FRAME_HDR..];
            let flags = p[SEG_HDR - 1] & 3;
            let h: u32 = CTL_SEG_K1 << 21 | 1 << 15;
            p[..4].copy_from_slice(&h.to_be_bytes());
            p[3] |= flags;
            p[SEG_HDR..SEG_HDR + POLL_BYTES].copy_from_slice(&encode_ctl(&m));
            self.keydown(round);
            return nd;
        }
        let mut fr = vec![self.put_ctl(&m)];
        fr.extend(round);
        self.keydown(fr);
        nd
    }

    /// A poll, or the final ack-only poll when `n` is 0, on its own.
    // [@ANCHOR: mercury_arq_send_poll]
    fn send_poll(&mut self, lv: usize, n: i32, id: u8) {
        self.send_poll_ex(lv, n, id, false, false);
    }

    /// A round answered with a pattern: another of the same size comes next.
    // [@ANCHOR: mercury_arq_send_pattern]
    fn send_pattern(&mut self, kind: u8) {
        self.rx_break = false;
        self.seq_at_ask = self.deliver_seq;
        self.poll_n = if self.poll_level == 0 {
            self.keydown_cap(0) as i32
        } else {
            self.asked_n()
        };
        self.round_seen = 0;
        self.round_frames = self.poll_n;
        self.status_seen = false;
        self.done_in_round = 0;
        self.round_fresh = false;
        self.rx_tail = false;
        self.tx_busy = true;
        self.out.push(Out::Pattern(kind));
    }

    /// Enter a phase (idle, send, receive) and stamp its start.
    // [@ANCHOR: mercury_arq_m_enter]
    fn m_enter(&mut self, ph: Phase, now: u64) {
        if self.phase != ph {
            self.phase = ph;
            self.phase_start = now;
        }
    }

    /// Plan the next keydown of the caller.
    // [@ANCHOR: mercury_arq_m_plan]
    fn m_plan(&mut self, kind: Kd, lv: usize, n: i32) {
        self.plan = kind;
        self.plan_lv = lv;
        self.plan_n = n;
        self.m_state = MState::Plan;
    }

    /// Air of my control frame: DATAC16 or PSKC, or a floor frame to a peer that hears me below the control mode.
    // [@ANCHOR: mercury_arq_my_ctl_air]
    fn my_ctl_air(&self) -> u64 {
        if self.ctl_on_floor() {
            self.level_air(0)
        } else {
            self.ctl_mode().air_ms()
        }
    }

    /// The air time a keydown of this kind takes, with lead and tail.
    // [@ANCHOR: mercury_arq_kind_len]
    fn kind_len(&self, kind: Kd) -> u64 {
        let tl = self.tx_level.max(0) as usize;
        match kind {
            Kd::Round => HEAD_MS + self.round_air(tl, self.round_n()) + TAIL_MS,
            Kd::Both => {
                if self.inline_poll() {
                    HEAD_MS + self.round_air(tl, self.round_n()) + TAIL_MS
                } else {
                    HEAD_MS
                        + self.my_ctl_air()
                        + CHAIN_GAP_MS
                        + self.round_air(tl, self.behind_ctl_n(self.tx_level, self.round_n()))
                        + TAIL_MS
                }
            }
            Kd::PatAck | Kd::PatBreak => HEAD_MS + PATTERN_AIR_MS + TAIL_MS,
            _ => HEAD_MS + self.my_ctl_air() + TAIL_MS,
        }
    }

    /// Record what the keydown about to go opens for the callee: kind, longest answer, lateness, continuations.
    // [@ANCHOR: mercury_arq_m_note]
    fn m_note(&mut self, kind: Kd, r: u64, d: u64, k: u8, rp: u64) {
        self.m_kind = kind;
        self.m_kd.r = r;
        self.m_kd.d = d;
        self.m_kd.k = k;
        self.m_kd.p = if k != 0 { self.slot_period(d, rp) } else { 0 };
    }

    /// The lateness allowance of the callee's answer to my control: MFSK's when my control goes on the floor.
    // [@ANCHOR: mercury_arq_my_ctl_d]
    fn my_ctl_d(&self) -> u64 {
        if self.ctl_on_floor() {
            D_MFSK_MS
        } else {
            D_OFDM_MS
        }
    }

    /// A poll's continuation slots: two for a floor poll asking for more than one frame, else none.
    // [@ANCHOR: mercury_arq_poll_k]
    fn poll_k(lv: usize, n: i32) -> u8 {
        if n > 1 && lv == 0 {
            K_FLOOR
        } else {
            0
        }
    }

    /// Key the planned keydown: note what the callee may answer, then send.
    // [@ANCHOR: mercury_arq_m_key_plan]
    fn m_key_plan(&mut self) {
        let kind = self.plan;
        self.m_keyed = true;
        self.plan_not_before = 0;
        self.kd_allowed = self.kind_len(kind);
        self.plan = Kd::None;
        self.m_state = MState::Wait;
        let id = self.mk;
        self.mk = (self.mk + 1) & 0x0F;
        self.m_kd.mk = id;
        self.m_heard = false;
        self.s_answered = false;
        self.floor_waiting = false;
        self.pat_waiting = false;
        let ctl = self.s_ctl_for(self.deaf != 0);
        let (lv, n) = (self.plan_lv, self.plan_n);
        match kind {
            Kd::Poll => {
                let rr = if n != 0 {
                    self.s_round_ms(lv, n as usize)
                } else {
                    0
                };
                let d = self.my_ctl_d();
                self.m_note(Kd::Poll, rr.max(ctl), d, Self::poll_k(lv, n), rr);
                self.send_poll(lv, n, id);
            }
            Kd::Both => {
                let rr = ctl + CHAIN_GAP_MS + self.s_round_ms(lv, n as usize);
                let d = self.my_ctl_d();
                let dr = Self::d_of_mode(self.lmode(self.tx_level.max(0) as usize));
                self.m_note(Kd::Both, rr, d.max(dr), 0, 0);
                if self.peer_ctl_on_floor() && lv > 0 {
                    self.bind_rx(0);
                }
                if self.send_poll_ex(lv, n, id, true, false) == 0 {
                    let sr = self.s_round_ms(lv, n as usize);
                    self.m_note(Kd::Poll, sr.max(ctl), d, Self::poll_k(lv, n), sr);
                }
            }
            Kd::Done => {
                let d = self.my_ctl_d();
                self.m_note(Kd::Done, ctl, d, 0, 0);
                self.send_poll_ex(0, 0, id, false, self.hung_up);
            }
            Kd::PatAck | Kd::PatBreak => {
                let cm = self.s_ctl_ms();
                let known = self.round_seen > 0;
                let floor = self.poll_level == 0;
                let r = if known {
                    if floor {
                        self.r_floor_ms()
                    } else {
                        self.s_round_ms(self.poll_level, self.asked_n() as usize)
                    }
                } else {
                    self.r_cap_ms()
                };
                let k = if !known || floor { K_FLOOR } else { 0 };
                let rf = self.r_floor_ms();
                self.m_note(kind, r.max(cm), D_PAT_MS, k, rf);
                self.send_pattern(if kind == Kd::PatBreak {
                    PATTERN_BREAK
                } else {
                    PATTERN_ACK
                });
            }
            Kd::Round => {
                let d = Self::d_of_mode(self.lmode(self.tx_level.max(0) as usize));
                self.m_note(
                    Kd::Round,
                    ctl.max(LEAD_MAX_MS + PATTERN_AIR_MS + TAIL_MS),
                    d,
                    0,
                    0,
                );
                if self.peer_ctl_on_floor() {
                    self.bind_rx(0);
                }
                if !self.send_round(id) {
                    let d = self.my_ctl_d();
                    self.m_note(Kd::Req, ctl, d, 0, 0);
                }
            }
            _ => {
                let d = self.my_ctl_d();
                self.m_note(Kd::Req, ctl, d, 0, 0);
                if self.peer_ctl_on_floor() {
                    self.bind_rx(0);
                }
                self.send_req(id);
            }
        }
        if self.m_kind != Kd::Both {
            self.offered = false;
        }
    }

    /// My ack could carry data of mine that came: both ways in one exchange.
    // [@ANCHOR: mercury_arq_ack_can_carry]
    fn ack_can_carry(&self, now: u64) -> bool {
        let mut lv = self.choose_level(now);
        if self.deaf != 0 {
            lv = 0;
        }
        self.both_ok(lv)
    }

    /// Key the planned keydown now if no slot of the callee's is in the way; else arm the time it is clear.
    // [@ANCHOR: mercury_arq_m_try]
    fn m_try(&mut self, now: u64) {
        if self.tx_busy || self.plan == Kd::None {
            return;
        }
        if self.plan == Kd::Done && self.has_data() {
            let mut lv = self.choose_level(now);
            if self.deaf != 0 {
                lv = 0;
            }
            if self.both_ok(lv) {
                self.m_enter(Phase::Recv, now);
                self.offered = true;
                let mut n = self.poll_size(lv, now);
                let sl = self.short_rung(lv, self.m_peer_expect(), &mut n);
                self.m_plan(Kd::Both, sl, n);
            }
        }
        if self.plan == Kd::Done && now < self.plan_not_before {
            self.arm(T_M, self.plan_not_before);
            return;
        }
        let mut at = self.m_free_from(now, self.kind_len(self.plan));
        if at > now + GUARD_MS
            && self.plan == Kd::Both
            && self.m_free_from(now, self.kind_len(Kd::Poll)) <= now
        {
            self.plan = Kd::Poll;
            at = now;
        }
        if at > now + GUARD_MS && self.plan == Kd::Round {
            // The round does not fit before the callee's next slot: the largest round that fits the gap, else a REQ.
            let full = self.tx_n;
            let mut best_n = full;
            let mut best = at;
            for n in (1..full).rev() {
                self.tx_n = n;
                let t = self.m_free_from(now, self.kind_len(self.plan));
                if t + GUARD_MS < best {
                    best = t;
                    best_n = n;
                }
            }
            self.tx_n = full;
            let treq = self.m_free_from(now, self.kind_len(Kd::Req));
            if treq + GUARD_MS < best {
                if treq <= now {
                    self.plan = Kd::Req;
                }
                at = treq;
            } else if best_n < full {
                if best <= now {
                    self.tx_n = best_n;
                }
                at = best;
            }
        }
        if at > now {
            self.held = Held::Slots;
            self.arm(T_M, at);
            return;
        }
        if self.defer_if_busy(T_M, now) {
            return;
        }
        self.held = Held::None;
        self.m_key_plan();
    }

    /// Begin polling the callee for its round (with my own round when both ways fit).
    // [@ANCHOR: mercury_arq_m_start_recv]
    fn m_start_recv(&mut self, now: u64) {
        self.m_enter(Phase::Recv, now);
        self.silent_polls &= !SILENT_ASKED;
        let c = self.no_marginal_probe(self.choose_level(now), self.m_peer_expect());
        let lv = self.deaf_rung(c);
        let mut n = self.poll_size(lv, now);
        let sl = self.short_rung(lv, self.m_peer_expect(), &mut n);
        let kind = if self.has_data() && self.both_ok(lv) {
            Kd::Both
        } else {
            Kd::Poll
        };
        self.m_plan(kind, sl, n);
    }

    /// My round, offering the callee its turn in the same exchange (clean link, inline poll, the peer sends).
    // [@ANCHOR: mercury_arq_offer_both]
    fn offer_both(&mut self, now: u64) -> bool {
        if !self.inline_poll() {
            return false;
        }
        if !self.peer_direction_done() {
            return false;
        }
        if !self.peer_has_data
            && !(self.peer_data_ms != 0 && now.wrapping_sub(self.peer_data_ms) < OFFER_RECENT_MS)
        {
            return false;
        }
        let mut lv = self.no_marginal_probe(self.choose_level(now), self.m_peer_expect());
        if self.deaf != 0 {
            lv = 0;
        }
        if !self.both_ok(lv) {
            return false;
        }
        self.m_enter(Phase::Recv, now);
        self.silent_polls &= !SILENT_ASKED;
        self.offered = true;
        let mut n = self.poll_size(lv, now);
        let lv = self.short_rung(lv, self.m_peer_expect(), &mut n);
        self.m_plan(Kd::Both, lv, n);
        true
    }

    /// My last round went on a level the callee had not had my rounds on, and nothing came back: go to the last one it had, once.
    // [@ANCHOR: mercury_arq_fall_back_unconfirmed]
    fn fall_back_unconfirmed(&mut self) -> bool {
        if (self.m_kind != Kd::Round && self.m_kind != Kd::Both)
            || self.ok_lv < 0
            || self.last_lv == self.ok_lv
            || self.fell_back
        {
            return false;
        }
        self.fell_back = true;
        self.tx_level = self.ok_lv;
        self.tx_n = 1;
        true
    }

    /// Nothing in flight: round of my own, the callee's data, or the idle ask.
    // [@ANCHOR: mercury_arq_m_decide_idle]
    fn m_decide_idle(&mut self, now: u64) {
        self.idle_poll = false;
        if self.has_data() {
            self.idle = false;
            self.idle_backoff_ms = 0;
            if self.tx_level < 0 {
                self.tx_level = self.peer_snr_level as i32;
                self.tx_n = 1;
            }
            if self.offer_both(now) {
                return;
            }
            self.m_enter(Phase::Send, now);
            self.m_plan(Kd::Round, 0, 0);
            return;
        }
        if self.peer_has_data {
            self.idle = false;
            self.idle_backoff_ms = 0;
            self.m_start_recv(now);
            return;
        }
        self.idle = true;
        if self.traffic {
            self.traffic = false;
            self.idle_backoff_ms = 0;
        }
        self.m_enter(Phase::Idle, now);
        self.idle_backoff_ms = if self.idle_backoff_ms == 0 || !self.m_heard_ever {
            IDLE_POLL_MIN_MS
        } else if self.idle_backoff_ms * 2 > IDLE_POLL_MAX_MS {
            IDLE_POLL_MAX_MS
        } else {
            self.idle_backoff_ms * 2
        };
        self.plan = Kd::None;
        self.m_state = MState::Idle;
        let at = now
            + if self.m_keyed {
                self.idle_backoff_ms
            } else {
                0
            };
        self.arm(T_M, at);
    }

    /// After my round: continue, fall back, ask, hand over the turn, or go idle.
    // [@ANCHOR: mercury_arq_m_decide_send]
    fn m_decide_send(&mut self, now: u64) {
        let answered = self.s_answered;
        if answered {
            self.reqs = 0;
        }
        let tl = self.tx_level.max(0) as usize;
        if self.peer_has_data
            && (!self.has_data() || now.wrapping_sub(self.phase_start) >= self.turn_quantum(tl))
        {
            self.m_start_recv(now);
            return;
        }
        if !self.has_data() {
            self.m_decide_idle(now);
            return;
        }
        if !answered {
            if self.m_kind == Kd::Round && self.last_lv == 0 {
                self.floor_silent += 1;
                let max = if self.fell_back {
                    FLOOR_SILENT_FB
                } else {
                    FLOOR_SILENT_MAX
                };
                if self.floor_silent <= max {
                    self.ctl_deaf_on_floor_silence(now);
                    self.m_plan(Kd::Round, 0, 0);
                    return;
                }
            }
            if self.fall_back_unconfirmed() {
                self.m_plan(Kd::Round, 0, 0);
                return;
            }
            self.reqs += 1;
            self.ctl_deaf_on_asks(now);
            self.m_plan(Kd::Req, 0, 0);
            return;
        }
        self.floor_silent = 0;
        if self.offer_both(now) {
            return;
        }
        self.m_plan(Kd::Round, 0, 0);
    }

    /// After the callee's round or answer: score it, take the turn if due, else ask next.
    // [@ANCHOR: mercury_arq_m_decide_recv]
    fn m_decide_recv(&mut self, now: u64) {
        if self.idle_poll {
            self.idle_poll = false;
            if !self.m_heard && self.poll_level > 0 {
                self.loss_est = 0.5 * self.loss_est + 0.5;
                self.measure_level(self.poll_level, 1, 1.0, now);
            }
            if !self.m_heard || (self.round_seen == 0 && !self.peer_has_data) {
                self.m_decide_idle(now);
                if !self.m_heard && self.m_state == MState::Idle {
                    self.arm(T_M, now + IDLE_POLL_MIN_MS);
                }
                return;
            }
            self.idle = false;
            self.idle_backoff_ms = 0;
        }
        if self.m_kind == Kd::Done {
            self.m_decide_idle(now);
            return;
        }
        if self.offered {
            self.offered = false;
            if !self.m_heard {
                self.m_enter(Phase::Send, now);
                self.status_seen = true;
                self.m_decide_send(now);
                return;
            }
        }
        let pl = self.poll_level;
        if !self.m_heard
            && pl > 0
            && self.round_frames > 0
            && self.silent_polls & SILENT_ASKED == 0
            && self.rung[pl].sent >= 2.0
            && self.level_delivery(pl) >= 0.5
        {
            self.silent_polls |= SILENT_ASKED;
            let n = self.asked_n();
            self.m_plan(Kd::Poll, pl, n);
            return;
        }
        self.silent_polls &= !SILENT_ASKED;
        if !self.m_heard && !self.status_seen {
            if self.silent_polls < DARK_ROUNDS * SILENT_ROUND {
                self.silent_polls += SILENT_ROUND;
            }
            self.loss_est = 0.5 * self.loss_est + 0.5;
            self.measure_level(pl, 1, 1.0, now);
        } else if !self.status_seen {
            self.rx_measure(pl, now);
        }
        self.deliver_in_order();
        let done = self.peer_direction_done();
        let held = now.wrapping_sub(self.phase_start);
        let quantum = !self.both_ok(pl)
            && ((self.done_in_round > 0 && held >= self.turn_quantum(pl))
                || held >= self.turn_cap(pl));
        if self.has_data() && (done || quantum) {
            if self.tx_level < 0 {
                self.tx_level = self.peer_snr_level as i32;
                self.tx_n = 1;
            }
            if done && self.offer_both(now) {
                return;
            }
            if !self.m_heard {
                self.fall_back_unconfirmed();
            }
            self.m_enter(Phase::Send, now);
            self.m_plan(Kd::Round, 0, 0);
            return;
        }
        let (mut kind, mut lv, mut n) = self.rx_next(now);
        if kind == Kd::Done {
            self.m_enter(Phase::Idle, now);
        }
        if kind == Kd::Done
            && !self.has_data()
            && !self.hung_up
            && self.deliver_seq != self.seq_at_ask
            && self.ack_can_carry(now)
        {
            self.plan_not_before = now + APP_GRACE_MS;
        }
        if self.has_data()
            && kind != Kd::Done
            && self.both_ok(if kind == Kd::Poll {
                lv
            } else {
                self.poll_level
            })
        {
            if kind != Kd::Poll {
                lv = self.poll_level;
                n = self.asked_n();
            }
            kind = Kd::Both;
        }
        self.m_plan(kind, lv, n);
    }

    /// Decide by phase, then key if allowed.
    // [@ANCHOR: mercury_arq_m_decide]
    fn m_decide(&mut self, now: u64) {
        match self.phase {
            Phase::Send => self.m_decide_send(now),
            Phase::Recv => self.m_decide_recv(now),
            Phase::Idle => self.m_decide_idle(now),
        }
        self.m_try(now);
    }

    /// The caller's timer fired: key a planned keydown, make the idle ask, or decide.
    // [@ANCHOR: mercury_arq_m_timer]
    fn m_timer(&mut self, now: u64) {
        if self.tx_busy {
            return;
        }
        if self.m_state == MState::Plan {
            self.m_try(now);
            return;
        }
        if self.m_state == MState::Idle {
            self.m_enter(Phase::Recv, now);
            self.idle_poll = true;
            let mut lv = self.choose_level(now);
            if self.deaf != 0 {
                lv = 0;
            }
            if lv > self.poll_level {
                lv = self.poll_level;
            }
            if lv > 0
                && lv == self.poll_level
                && self.rung[lv].rounds != 0
                && self.rung[lv].sent - self.rung[lv].lost < 0.5
            {
                lv -= 1;
            }
            let mut n = 1;
            let lv = self.short_rung(lv, self.m_peer_expect(), &mut n);
            self.m_plan(Kd::Poll, lv, n);
            self.m_try(now);
            return;
        }
        self.m_decide(now);
    }

    /// The callee's keydown ended at `te`: decide then (or key, if planned).
    // [@ANCHOR: mercury_arq_m_heard_end]
    fn m_heard_end(&mut self, te: u64, mk: i32, pat: bool, slot: i32) {
        self.m_heard = true;
        self.m_heard_ever = true;
        self.m_close_slot(te, mk, pat, slot);
        if self.m_state != MState::Idle {
            self.arm(T_M, te);
        }
    }

    /// A data frame of level `lv` from the callee: take it and learn when its keydown ends.
    // [@ANCHOR: mercury_arq_m_on_data]
    fn m_on_data(&mut self, now: u64, m: &Msg, lv: usize) {
        if lv != self.rx_level {
            return;
        }
        self.traffic = true;
        self.peer_data_heard(now);
        let counts = m.poll_id == self.poll_id as u32;
        self.rx_frame(m, lv, counts);
        let per = self.level_air(lv) + self.burst_gap(lv);
        self.m_heard_end(
            now + m.left as u64 * per + TAIL_MS,
            m.poll_id as i32,
            m.pat_anchor,
            m.slot as i32,
        );
    }

    /// A control message from the callee: its poll (perhaps with its round following), or its status.
    // [@ANCHOR: mercury_arq_m_on_ctl]
    fn m_on_ctl(&mut self, now: u64, m: &Msg) {
        self.take_peer_snr(now, m);
        match m.typ {
            Typ::Poll => {
                self.apply_need(m);
                if m.ending {
                    self.end_req = EndReq::Wish;
                }
                self.peer_has_data = m.has_data;
                self.peer_hi = resolve16(self.rbase, m.hi as i32);
                self.peer_hi_known = true;
                self.peer_unopened = m.unopened;
                self.tx_loss = m.loss16 as f64 / 15.0;
                self.floor_waiting = false;
                self.pat_waiting = false;
                self.ok_lv = self.last_lv;
                self.fell_back = false;
                if m.n != 0 {
                    self.tx_level = self.cap_tx(m.level) as i32;
                    self.tx_n = m.n;
                } else if m.short_rung && m.level > 0 {
                    let nl = self.cap_tx(m.level) as i32;
                    if nl != self.tx_level {
                        self.tx_n = 1;
                    }
                    self.tx_level = nl;
                    self.ok_lv = nl;
                }
                self.s_answered = true;
                if m.h_n == 0
                    && self.m_kind == Kd::Both
                    && (m.poll_id & 0x0F) == (self.poll_id as u32 & 0x0F)
                    && !m.has_data
                {
                    self.status_seen = true;
                }
                if m.h_n != 0 {
                    self.peer_hi = resolve16(self.rbase, m.hi as i32);
                    self.peer_hi_known = true;
                    self.peer_unopened = m.unopened;
                    let te = if m.inline_end != 0 {
                        m.inline_end
                    } else {
                        now + CHAIN_GAP_MS + self.round_air(m.h_level, m.h_n) + TAIL_MS
                    };
                    self.m_heard_end(te, m.poll_id as i32, false, 0);
                    return;
                }
            }
            Typ::Status => {
                if m.poll_id == self.poll_id as u32 {
                    self.status_seen = true;
                }
                self.peer_has_data = m.has_data;
                self.peer_hi = resolve16(self.rbase, m.hi as i32);
                self.peer_hi_known = true;
                self.peer_unopened = m.unopened;
                if !m.has_data {
                    self.m_close_spent(now + TAIL_MS, m.poll_id as i32);
                }
            }
            _ => return,
        }
        self.m_heard_end(now + TAIL_MS, m.poll_id as i32, false, 0);
    }
}

// ---- the callee: slots ----------------------------------------------------------------------------------------------------

impl Carousel {
    /// Anchor my next slots to the end of a keydown of the caller's that I decoded.
    // [@ANCHOR: mercury_arq_s_anchor]
    fn s_anchor(&mut self, kind: Anc, mk: u8, eh: u64, d: u64, k: u8, rp: u64) {
        if self.rx_late {
            return;
        }
        if self.anc.on
            && self.anc.kind == kind
            && kind != Anc::Pattern
            && self.anc.mk == mk
            && self.anc.i == 0
        {
            if eh < self.anc.eh {
                self.anc.eh = eh;
                self.arm(T_S, eh + TG_MS);
            }
            return;
        }
        self.anc = Anchor {
            on: true,
            mk,
            kind,
            eh,
            p: if k != 0 { self.slot_period(d, rp) } else { 0 },
            k,
            i: 0,
            sent_round: false,
            d,
            waited: false,
        };
        self.idle = false;
        self.arm(T_S, eh + TG_MS);
    }

    /// Something of the caller's decoded: restart the callee's fallback timer, drop the probe watch.
    // [@ANCHOR: mercury_arq_s_heard_m]
    fn s_heard_m(&mut self, now: u64) {
        if !self.master {
            self.arm(T_F, now + S_FALLBACK_MS);
        }
        self.deadline[T_W] = 0;
    }

    /// A silence on an untried level, held at the fallback, settled by what the caller sent next.
    // [@ANCHOR: mercury_arq_s_settle_probe]
    fn s_settle_probe(&mut self, now: u64, req: bool) {
        for lv in 1..NLEVELS {
            if self.rung[lv].rounds != 0 || self.rung[lv].probe_at == 0 {
                continue;
            }
            if req && self.req_mk == self.rx_mk && self.req_n > 0 {
                self.rung[lv].probe_at = 0;
            } else if !(req && self.req_lv == lv && self.req_n > 0) {
                self.loss_est = 0.5 * self.loss_est + 0.5;
                self.measure_level(lv, 1, 1.0, now);
            }
        }
    }

    /// Answer the caller's round (or its REQ about one) as the receiver: a poll, a pattern, or the final ack.
    // [@ANCHOR: mercury_arq_s_answer]
    fn s_answer(&mut self, now: u64, req: bool) {
        self.s_settle_probe(now, req);
        if req {
            if self.req_mk != self.rx_mk && self.req_n > 0 {
                self.round_seen = 0;
                self.round_frames = self.req_n;
                let (lv, frames) = (self.req_lv, self.req_n);
                self.rx_score(lv, frames, now);
            }
        } else {
            self.rx_measure(self.round_lv, now);
        }
        self.deliver_in_order();
        let (kind, lv, n) = self.rx_next(now);
        let id = self.anc.mk;
        match kind {
            Kd::Done => {
                self.name_lv = self.s_idle_rung(now);
                self.send_poll(0, 0, id);
            }
            Kd::PatAck => self.send_pattern(PATTERN_ACK),
            Kd::PatBreak => self.send_pattern(PATTERN_BREAK),
            _ => {
                self.s_asked_new = self.s_prev_lv >= 0 && lv as i32 != self.s_prev_lv;
                self.send_poll(lv, n, id);
            }
        }
    }

    /// Answer the caller both ways: my poll for its round, then my own round, in one keydown.
    // [@ANCHOR: mercury_arq_s_answer_both]
    fn s_answer_both(&mut self, now: u64) {
        if !self.has_data() {
            self.s_answer(now, false);
            return;
        }
        self.s_settle_probe(now, false);
        if self.round_frames > 0 {
            self.rx_measure(self.round_lv, now);
        }
        self.deliver_in_order();
        let (kind, mut lv, mut n) = self.rx_next(now);
        if kind == Kd::Done {
            lv = 0;
            n = 0;
            self.name_lv = self.s_idle_rung(now);
        } else if kind != Kd::Poll {
            lv = self.poll_level;
            n = self.asked_n();
        }
        if n != 0 && self.deaf != 0 {
            lv = 0;
        }
        self.s_asked_new = n != 0 && self.s_prev_lv >= 0 && lv as i32 != self.s_prev_lv;
        self.tx_slot = 0;
        self.tx_pat_anchor = false;
        let id = self.anc.mk;
        let wr = self.has_data();
        self.send_poll_ex(lv, n, id, wr, false);
    }

    /// A slot of mine opens.
    // [@ANCHOR: mercury_arq_s_slot]
    fn s_slot(&mut self, now: u64) {
        if !self.anc.on {
            return;
        }
        if self.end_req == EndReq::Slot {
            self.anc.on = false;
            if !self.tx_busy {
                self.out.push(Out::End);
            }
            return;
        }
        if self.anc.i == 0
            && !self.anc.waited
            && (self.anc.kind == Anc::Both || self.anc.kind == Anc::Round)
            && !self.tx_busy
            && !self.has_data()
            && self.deliver_seq != self.seq_at_ask
            && self.peer_direction_done()
        {
            let wait = (self.anc.d / 2).min(APP_GRACE_MS);
            self.anc.waited = true;
            self.arm(T_S, now + wait);
            return;
        }
        if !self.tx_busy {
            match self.anc.kind {
                Anc::Poll | Anc::Pattern => {
                    if self.anc.i == 0 || (self.anc.sent_round && self.has_data()) {
                        self.tx_slot = self.anc.i;
                        self.tx_pat_anchor = self.anc.kind == Anc::Pattern;
                        let r = self.send_round(self.tx_poll_id);
                        self.tx_slot = 0;
                        self.tx_pat_anchor = false;
                        if r {
                            self.anc.sent_round = true;
                        }
                    }
                }
                Anc::Round | Anc::Req => {
                    if self.anc.i == 0 {
                        self.s_answer(now, self.anc.kind == Anc::Req);
                    }
                }
                Anc::Both => {
                    if self.anc.i == 0 {
                        self.s_answer_both(now);
                    }
                }
                Anc::Done => {
                    if self.anc.i == 0 && self.has_data() {
                        self.send_status(self.anc.mk);
                    } else if !self.has_data() {
                        self.idle = true;
                    }
                }
            }
        }
        self.anc.i += 1;
        if self.anc.i > self.anc.k {
            self.anc.on = false;
            return;
        }
        self.arm(T_S, self.anc.eh + TG_MS + self.anc.i as u64 * self.anc.p);
    }

    /// A data frame of level `lv` from the caller: take it, count it toward the round and anchor on its end.
    // [@ANCHOR: mercury_arq_s_on_data]
    fn s_on_data(&mut self, now: u64, m: &Msg, lv: usize) {
        if lv != self.rx_level {
            return;
        }
        self.s_heard_m(now);
        self.peer_data_heard(now);
        let both = self.anc.on && self.anc.kind == Anc::Both && self.anc.mk as u32 == m.poll_id;
        if both {
            let declared = self.round_frames;
            self.rx_frame(m, lv, true);
            if declared > self.round_frames {
                self.round_frames = declared;
            }
            self.s_prev_lv = lv as i32;
            return;
        }
        if m.poll_id as u8 != self.rx_mk
            || !(self.anc.on && self.anc.kind == Anc::Round && self.anc.mk as u32 == m.poll_id)
        {
            self.rx_mk = m.poll_id as u8;
            self.round_seen = 0;
            self.round_frames = 0;
            self.done_in_round = 0;
            self.round_fresh = false;
            self.rx_tail = false;
        }
        self.rx_frame(m, lv, true);
        self.s_prev_lv = lv as i32;
        let per = self.level_air(lv) + self.burst_gap(lv);
        let d = Self::d_of_mode(self.lmode(lv));
        self.s_anchor(
            Anc::Round,
            m.poll_id as u8,
            now + m.left as u64 * per + TAIL_MS,
            d,
            0,
            0,
        );
    }

    /// A control message from the caller on `mode`: its poll (anchor for my round, both ways, or the final ack) or its REQ.
    // [@ANCHOR: mercury_arq_s_on_ctl]
    fn s_on_ctl(&mut self, now: u64, m: &Msg, mode: Mode) {
        self.s_heard_m(now);
        self.take_peer_snr(now, m);
        let d = Self::d_of_mode(mode);
        let eh = now + TAIL_MS;
        match m.typ {
            Typ::Poll => {
                if self.pat_waiting || self.floor_waiting {
                    self.ok_lv = self.last_lv;
                }
                self.apply_need(m);
                self.peer_has_data = m.has_data;
                self.tx_poll_id = m.poll_id as u8;
                self.tx_loss = m.loss16 as f64 / 15.0;
                self.floor_waiting = false;
                self.pat_waiting = false;
                self.floor_silent = 0;
                if m.h_n != 0 {
                    if m.n != 0 {
                        self.tx_level = self.cap_tx(m.level) as i32;
                        self.tx_n = m.n;
                    }
                    self.rx_mk = m.poll_id as u8;
                    self.round_seen = 0;
                    self.round_frames = m.h_n as i32;
                    self.round_lv = m.h_level;
                    self.done_in_round = 0;
                    self.round_fresh = false;
                    self.rx_tail = false;
                    self.peer_hi = resolve16(self.rbase, m.hi as i32);
                    self.peer_hi_known = true;
                    self.peer_unopened = m.unopened;
                    let dr = Self::d_of_mode(self.lmode(m.h_level));
                    if m.inline_end != 0 {
                        self.s_anchor(Anc::Both, m.poll_id as u8, m.inline_end, dr, 0, 0);
                    } else {
                        let e = eh + CHAIN_GAP_MS + self.round_air(m.h_level, m.h_n);
                        self.s_anchor(Anc::Both, m.poll_id as u8, e, d.max(dr), 0, 0);
                    }
                } else if m.n != 0 {
                    self.tx_level = self.cap_tx(m.level) as i32;
                    self.tx_n = m.n;
                    let rp = self.s_round_ms(m.level, m.n);
                    self.s_anchor(
                        Anc::Poll,
                        m.poll_id as u8,
                        eh,
                        d,
                        Self::poll_k(m.level, m.n as i32),
                        rp,
                    );
                } else if m.ending {
                    self.anc.on = false;
                } else {
                    self.s_anchor(Anc::Done, m.poll_id as u8, eh, d, 0, 0);
                }
            }
            Typ::Req => {
                self.req_lv = m.level;
                self.req_n = m.n as i32;
                self.req_mk = m.h_id as u8;
                self.peer_has_data = m.has_data;
                self.peer_hi = resolve16(self.rbase, m.hi as i32);
                self.peer_hi_known = true;
                self.peer_unopened = m.unopened;
                self.s_anchor(Anc::Req, m.poll_id as u8, eh, d, 0, 0);
            }
            _ => {}
        }
    }
}

// ---- entry points ---------------------------------------------------------------------------------------------------------

impl Carousel {
    /// A frame of `mode` decoded `age_ms` after it ended, from the control decoder (`control`: DATAC16) or the payload decoder,
    /// with its SNR reading (`snr_db`, 0: none). True: the caller heard the callee's M_END.
    // [@ANCHOR: mercury_arq_on_frame]
    pub fn on_frame(
        &mut self,
        now: u64,
        bytes: &[u8],
        age_ms: u64,
        mode: Mode,
        control: bool,
        snr_db: f32,
    ) -> bool {
        self.last_carrier_ms = now;
        let when = if now > age_ms { now - age_ms } else { now };
        self.rx_late = age_ms > Self::d_of_mode(if control { Mode::Datac16 } else { mode });
        let now = when;
        self.take_reading(now, snr_db, mode, control);
        let ctl = if control {
            decode_ctl(&self.ladder, bytes)
        } else if bytes.len() > POLL_BYTES && bytes[0] == CTL_MARK {
            decode_ctl(&self.ladder, &bytes[1..])
        } else {
            None
        };
        if control || ctl.is_some() {
            let Some(m) = ctl else {
                return false;
            };
            self.peer_heard(now);
            self.note_peer_ctl_deaf(m.ctl_deaf);
            self.peer_short = m.short_rung;
            self.peer_backlog = m.backlog;
            if self.master {
                self.m_on_ctl(now, &m);
            } else {
                self.s_on_ctl(now, &m, if control { Mode::Datac16 } else { mode });
            }
            return m.typ == Typ::Poll && self.peer_ended(m.ending);
        }
        let Some(lv) = level_of_mode(mode) else {
            return false;
        };
        let Some(m) = decode_data(bytes, self.piece) else {
            return false;
        };
        if m.left >= self.peer_keydown_cap(lv) {
            return false;
        }
        self.peer_heard(now);
        self.note_peer_ctl_deaf(m.ctl_deaf);
        let mut ending = false;
        if m.has_ctl && lv == self.rx_level {
            if let Some(mut k) = decode_ctl(&self.ladder, &m.ctl) {
                if k.typ == Typ::Poll && k.h_n != 0 {
                    let per = self.level_air(lv) + self.burst_gap(lv);
                    k.inline_end = now + m.left as u64 * per + TAIL_MS;
                    self.peer_short = k.short_rung;
                    self.peer_backlog = k.backlog;
                    if self.master {
                        self.m_on_ctl(now, &k);
                    } else {
                        self.s_on_ctl(now, &k, mode);
                    }
                    ending = k.ending;
                }
            }
        }
        if self.master {
            self.m_on_data(now, &m, lv);
        } else {
            self.s_on_data(now, &m, lv);
        }
        self.peer_ended(ending)
    }

    /// The caller holds all the callee has and the callee's poll says its application hung up.
    // [@ANCHOR: mercury_arq_peer_ended]
    fn peer_ended(&self, ending: bool) -> bool {
        self.master && ending && !self.peer_unopened && self.peer_outstanding() == 0
    }

    /// My keydown or pattern has ended.
    // [@ANCHOR: mercury_arq_on_tx_done]
    pub fn on_tx_done(&mut self, now: u64) {
        self.tx_busy = false;
        let silent = if self.master && self.reqs >= 2 {
            S_FALLBACK_MS
        } else {
            SILENT_MS
        };
        if now >= self.heard_ms + silent && !(self.deaf != 0 && self.peer_deaf != 0) {
            if self.deaf != DEAF_MFSK_TX {
                self.deaf = DEAF_SNR;
            }
            if self.peer_deaf != DEAF_MFSK_TX {
                self.peer_deaf = DEAF_SNR;
            }
            if self.tx_level > 0 {
                self.tx_level = 0;
                self.tx_n = 1;
            }
        }
        if !self.master {
            self.s_tx_end = now;
            if self.s_asked_new {
                self.s_asked_new = false;
                let pl = self.poll_level;
                let a = self.asked_n() as usize;
                let n = if a < self.peer_keydown_cap(pl) {
                    a + 1
                } else {
                    a
                };
                let round_end = now
                    + D_OFDM_MS
                    + GUARD_MS
                    + LEAD_MAX_MS
                    + self.round_air(pl, n)
                    + TAIL_MS
                    + Self::d_of_mode(self.lmode(pl));
                self.arm(T_W, round_end);
            }
            return;
        }
        self.m_log_add(now);
        if self.m_kind == Kd::Done && self.hung_up {
            if let Some(l) = self.mlog.last_mut() {
                l.done = 0xFF;
            }
        }
        self.m_state = MState::Wait;
        let hi = self
            .mlog
            .last()
            .map(|l| Self::mslot_hi(l, 0))
            .unwrap_or(now);
        self.arm(T_M, hi + GUARD_MS);
        self.m_watch(now);
    }

    /// A pattern is taken only when it could be the answer: no sooner than its sender could key, within the slot my keydown opened.
    // [@ANCHOR: mercury_arq_pattern_in_time]
    fn pattern_in_time(&self, now: u64) -> bool {
        if self.master {
            let Some(l) = self.mlog.last() else {
                return false;
            };
            return now + PAT_LATE_END_MS >= l.e + TG_MS + PAT_MIN_MS
                && now <= Self::mslot_hi(l, 0) + D_PAT_MS;
        }
        if self.s_tx_end == 0 || now + PAT_LATE_END_MS < self.s_tx_end + GUARD_MS + PAT_MIN_MS {
            return false;
        }
        !self.anc.on || now < self.anc.eh + TG_MS + self.anc.i as u64 * self.anc.p
    }

    /// An ACK or BREAK pattern was heard.
    // [@ANCHOR: mercury_arq_on_pattern]
    pub fn on_pattern(&mut self, now: u64, kind: u8) {
        self.last_carrier_ms = now;
        self.peer_heard(now);
        self.rx_late = false;
        if self.tx_busy || !(self.floor_waiting || self.pat_waiting) {
            return;
        }
        if !self.pattern_in_time(now) {
            return;
        }
        if !self.tx_on_pattern(kind) {
            return;
        }
        if self.master {
            self.s_answered = true;
            self.ok_lv = self.last_lv;
            self.fell_back = false;
            if self.m_kind == Kd::Both {
                self.status_seen = true;
            }
            let mk = self.mlog.last().map(|l| l.mk as i32).unwrap_or(-1);
            self.m_heard_end(now, mk, false, 0);
        } else {
            self.s_heard_m(now);
            self.ok_lv = self.last_lv;
            let rp = self.r_floor_ms();
            let k = if self.tx_level == 0 { K_FLOOR } else { 0 };
            self.s_anchor(Anc::Pattern, 0xFF, now, D_PAT_MS, k, rp);
        }
    }

    /// The application queued bytes (after `app_write`).
    // [@ANCHOR: mercury_arq_on_app_data]
    pub fn on_app_data(&mut self, now: u64) {
        self.idle = false;
        if self.master && self.plan == Kd::Done && !self.tx_busy {
            self.plan_not_before = 0;
            self.m_try(now);
            return;
        }
        if !self.master && self.anc.on && self.anc.waited && self.anc.i == 0 && !self.tx_busy {
            self.s_slot(now);
            return;
        }
        if self.master && self.m_state == MState::Idle && !self.tx_busy {
            self.m_state = MState::Wait;
            self.arm(T_M, now);
        }
    }

    /// The callee's probe watch fired: no round came on the level my poll asked for.
    // [@ANCHOR: mercury_arq_s_watch]
    fn s_watch(&mut self, now: u64) {
        if self.rx_level == 0 && now >= self.heard_ms + S_FALLBACK_MS {
            return;
        }
        if self.rx_level == 0 && self.poll_level == 0 && self.deaf == DEAF_SNR {
            return;
        }
        let pl = self.poll_level;
        if self.rx_level == pl && self.s_prev_lv >= 0 && pl as i32 != self.s_prev_lv {
            if self.rung[pl].rounds == 0 && self.rung[pl].probe_at == 0 && !self.level_marginal(pl)
            {
                self.rung[pl].probe_at = if now != 0 { now } else { 1 };
            } else {
                self.round_seen = 0;
                self.round_frames = self.asked_n();
                self.rx_measure(pl, now);
            }
            self.bind_rx(self.s_prev_lv as usize);
        }
    }

    /// Fire every timer that is due, earliest first.
    // [@ANCHOR: mercury_arq_on_time]
    pub fn on_time(&mut self, now: u64) {
        loop {
            let mut due: Option<usize> = None;
            for t in 0..4 {
                if self.deadline[t] != 0
                    && self.deadline[t] <= now
                    && due.is_none_or(|d| self.deadline[t] < self.deadline[d])
                {
                    due = Some(t);
                }
            }
            let Some(t) = due else {
                return;
            };
            self.deadline[t] = 0;
            match t {
                T_M => self.m_timer(now),
                T_S => self.s_slot(now),
                T_W if self.master => self.m_watch(now),
                T_F if self.master => self.ctl_loss_expired(),
                T_W => self.s_watch(now),
                _ => {
                    if self.rx_level != 0 {
                        self.bind_rx(0);
                    }
                }
            }
        }
    }

    /// How long delivering what is left may take: three exchanges at the slower of the two directions' levels.
    // [@ANCHOR: mercury_arq_drain_budget_ms]
    pub fn drain_budget_ms(&self) -> u64 {
        let mut lv = self.tx_level.max(0) as usize;
        if self.poll_level < lv {
            lv = self.poll_level;
        }
        let exchange = self.s_round_ms(lv, self.peer_keydown_cap(lv))
            + self.s_ctl_ms()
            + 2 * TG_MS
            + D_MFSK_MS
            + 2 * GUARD_MS;
        3 * exchange
    }

    /// The caller: the earliest time from `now` at which a keydown of `len` ms misses every slot of the callee's.
    // [@ANCHOR: mercury_arq_free_at]
    pub fn free_at(&self, now: u64, len: u64) -> u64 {
        if self.master {
            self.m_free_from(now, len)
        } else {
            now
        }
    }

    /// The caller's DISCONNECT ended at `end`; the callee answers `tg` ms later as the session's control.
    // [@ANCHOR: mercury_arq_log_disconnect]
    pub fn log_disconnect(&mut self, end: u64, tg: u64) {
        if !self.master {
            return;
        }
        let ctl = self.s_ctl_for(self.deaf != 0);
        let d = self.my_ctl_d();
        self.m_note(Kd::Req, ctl, d, 0, 0);
        self.m_log_add(end);
        if let Some(l) = self.mlog.last_mut() {
            l.tg = tg;
        }
    }
}

#[cfg(test)]
#[path = "arq_tests.rs"]
mod tests;
