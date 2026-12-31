// SPDX-License-Identifier: AGPL-3.0-or-later
//! Icom CI-V: frame codec, sans-IO client engine.
//!
//! Frame: `FE FE <to> <from> <cmd> [data] FD`. A reply either echoes the command byte with data
//! or is `FB` (OK) / `FA` (NG). Frequencies are 5 bytes of BCD, least-significant pair first
//! (14,074,000 Hz is `00 40 07 14 00`, the capture recorded in `tools/rig_simulator.py`).
//! Meter values are 2 bytes of BCD (0000 to 9999; radios use 0000 to 0255).
//!
//! **Sources.** The basic commands (03, 04, 05, 06, 1C 00, 15 02, 15 11, 17, 19 00) come from our
//! own `tools/rig_simulator.py` and the relay's `civ_bridge.rs`. The rest was read from Hamlib
//! 4.6.2 for facts only (LGPL, no code or table copied): command and sub-command numbers from
//! `rigs/icom/icom_defs.h` (`C_CTL_SPLT` 0F, `C_CTL_LVL` 14 with `S_LVL_*`, `C_CTL_RIT` 21,
//! `C_SEND_SEL_FREQ` 25, `S_MEM_FILT_WDTH` 1A 03); payload layouts from `rigs/icom/icom.c`
//! (`icom_get_rit_new` and `icom_set_it_new` for the 21 00 offset: two BCD bytes least
//! significant pair first, then a sign byte; `icom_get_dsp_flt` for the 1A 03 filter index
//! tables). Icom's own CI-V reference guides (IC-7300, IC-705, IC-7610, IC-9700) were not used:
//! their download terms forbid reuse of their data and radioctl skips such sources. No radio has
//! verified this engine. Scope data (command 27) is in [`crate::civ_scope`].
//!
//! Meters (`15 12` SWR, `15 13` ALC, `15 14` COMP, `15 15` Vd, `15 16` Id: `S_SWR`, `S_ALC`,
//! `S_CMP`, `S_VD`, `S_ID` in `icom_defs.h`, the sub-command chosen per level in `icom.c`
//! `icom_get_level`) are reported raw as `Observation::Meter`: Hamlib turns the deflection into a
//! ratio or a fraction through per-model calibration tables (`swr_cal`, `alc_cal` and the rest in
//! `ic7300.c`), which are measurements this engine does not copy, so `Op::GetSwr` (tenths) stays
//! unsupported here. Data modes: a description that lists `data` and `data-r` (the sideband code
//! plus the DATA flag) makes the engine read the mode with `26 00` and set it with
//! `26 00 <mode> <data> <filter>`, the layout of `icom_set_mode_x26` and `icom_get_mode_x26` in
//! `icom.c` for the models Hamlib marks `RIG_TARGETABLE_MODE` (IC-7300, IC-7610, IC-9700,
//! IC-705); Hamlib sends no `06` first on those. The filter byte is the filter number last
//! reported by `04` or `26 00` (Hamlib resends the one it read), 1 until a reply has named one.
//! The older `1A 06` data-mode form is not sent.
//!
//! Known gaps, deliberately not guessed: the keyer-speed level (Hamlib maps 0 to 255 to words per
//! minute through a table), the calibrated SWR, power and S-meter (calibration tables are
//! per-model measurements), transceive on and off over CAT (a menu item reached through
//! `1A 05` with model-specific numbers), filter-number selection, and the
//! XIT of the IC-9700 (Hamlib lists RIT only). Transceive: Hamlib's per-model menu items were
//! found (`1A 05`: IC-7300 `00 71`, IC-9700 `01 27`, IC-705 `01 31`) but the description format has
//! no field for them yet. `Vfo::A` is the *selected* VFO (`03`, `05`, `25 00`) and `Vfo::B` the
//! *unselected* one (`25 01`); the engine does not track `07 00`/`07 01`, so after a selection
//! change the labels swap. On the Main/Sub rigs (IC-7610, IC-9700) the Main/Sub family of `07`
//! (`C2`, `D0`, `D1`, `D2`) is not modelled and Hamlib's split flow differs (see the oracle test).

use std::time::Duration;

use radioctl_core::description::{CivCommandSet, CivMainSub, CivParams, Family, RigDescription};
use radioctl_core::engine::{
    Inbound, ProtocolEngine, ReplyKind, Request, Stage, PARTIAL_FRAME_TIMEOUT,
};
use radioctl_core::error::{ErrorKind, RigError};
use radioctl_core::op::{Field, Observation, Op};
use radioctl_core::scope::ScopeFrame;
use radioctl_core::units::{
    Function, Hz, Level, Meter, Mode, Receiver, RepeaterShift, ToneMode, Vfo,
};

use crate::attenuation;

use crate::civ_scope::{self, ScopeAssembler, ScopeCommand, ScopeMode};

/// Start-of-frame byte (sent twice).
pub const PREAMBLE: u8 = 0xFE;
/// End-of-frame byte.
pub const END: u8 = 0xFD;
/// Reply meaning OK.
pub const OK: u8 = 0xFB;
/// Reply meaning NG.
pub const NG: u8 = 0xFA;
/// The broadcast address every Icom rig also answers to.
pub const BROADCAST: u8 = 0x00;
/// Buffered bytes beyond this without a frame end are dropped.
const MAX_PENDING: usize = 256;
/// Largest frequency a 5-byte BCD field holds.
const MAX_BCD_HZ: u64 = 9_999_999_999;
/// Most characters one CW text command carries.
const MAX_CW_CHARS: usize = 30;

/// One decoded frame.
// [@ANCHOR: radioctl_civ_frame]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Destination address.
    pub to: u8,
    /// Source address.
    pub from: u8,
    /// Command byte.
    pub cmd: u8,
    /// Sub-command and data bytes.
    pub data: Vec<u8>,
}

impl Frame {
    // [@ANCHOR: radioctl_civ_frame_to_bytes]
    /// The wire form of the frame.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![PREAMBLE, PREAMBLE, self.to, self.from, self.cmd];
        out.extend_from_slice(&self.data);
        out.push(END);
        out
    }
}

/// What the frame parser found.
// [@ANCHOR: radioctl_civ_parsed]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    /// A well-formed frame.
    Frame(Frame),
    /// Bytes that were not part of any frame.
    Junk(Vec<u8>),
}

// [@ANCHOR: radioctl_civ_encode_bcd_freq]
/// Encodes a frequency as 5 BCD bytes, or `None` above 9,999,999,999 Hz.
pub fn encode_bcd_freq(hz: Hz) -> Option<[u8; 5]> {
    if hz.0 > MAX_BCD_HZ {
        return None;
    }
    let mut rest = hz.0;
    let mut out = [0u8; 5];
    for byte in out.iter_mut() {
        let pair = (rest % 100) as u8;
        *byte = ((pair / 10) << 4) | (pair % 10);
        rest /= 100;
    }
    Some(out)
}

// [@ANCHOR: radioctl_civ_encode_bcd_freq_len]
/// Encodes a frequency as `len` BCD bytes (least-significant pair first): 4 for the eight-digit
/// models, 5 for ten digits, 6 for twelve. `None` when the frequency has more digits than fit.
pub fn encode_bcd_freq_len(hz: Hz, len: usize) -> Option<Vec<u8>> {
    let mut rest = hz.0;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        let pair = (rest % 100) as u8;
        out.push(((pair / 10) << 4) | (pair % 10));
        rest /= 100;
    }
    (rest == 0).then_some(out)
}

// [@ANCHOR: radioctl_civ_decode_bcd_freq]
/// Decodes up to 6 BCD bytes (least-significant pair first); `None` on a non-BCD nibble.
pub fn decode_bcd_freq(bytes: &[u8]) -> Option<Hz> {
    if bytes.is_empty() || bytes.len() > 6 {
        return None;
    }
    let mut total: u64 = 0;
    let mut scale: u64 = 1;
    for byte in bytes {
        let (high, low) = (byte >> 4, byte & 0x0F);
        if high > 9 || low > 9 {
            return None;
        }
        total += u64::from(high * 10 + low) * scale;
        scale *= 100;
    }
    Some(Hz(total))
}

// [@ANCHOR: radioctl_civ_decode_bcd_meter]
/// Decodes a 2-byte BCD meter value, most-significant pair first (`01 20` is 120).
pub fn decode_bcd_meter(bytes: &[u8]) -> Option<u16> {
    let (high, low) = (*bytes.first()?, *bytes.get(1)?);
    if bytes.len() != 2
        || [high >> 4, high & 15, low >> 4, low & 15]
            .iter()
            .any(|d| *d > 9)
    {
        return None;
    }
    let digits = |b: u8| u16::from(b >> 4) * 10 + u16::from(b & 15);
    Some(digits(high) * 100 + digits(low))
}

// [@ANCHOR: radioctl_civ_encode_bcd_meter]
/// Encodes a meter value 0 to 9999 as 2 BCD bytes, most-significant pair first.
pub fn encode_bcd_meter(value: u16) -> [u8; 2] {
    let value = value.min(9999);
    let pair = |n: u16| (((n / 10) as u8) << 4) | ((n % 10) as u8);
    [pair(value / 100), pair(value % 100)]
}

/// Splits a byte stream into CI-V frames. Holds partial frames between calls.
// [@ANCHOR: radioctl_civ_frame_parser]
#[derive(Debug, Default)]
pub struct FrameParser {
    pending: Vec<u8>,
    last_byte_at: Duration,
}

impl FrameParser {
    // [@ANCHOR: radioctl_civ_parser_feed]
    /// Adds bytes received at `now` and returns every complete frame and every run of junk.
    ///
    /// A partial frame older than [`PARTIAL_FRAME_TIMEOUT`] is discarded as junk first. A second
    /// preamble inside a frame restarts it (a collision on the bus).
    pub fn feed(&mut self, bytes: &[u8], now: Duration) -> Vec<Parsed> {
        let mut out = Vec::new();
        let stale = now.saturating_sub(self.last_byte_at) > PARTIAL_FRAME_TIMEOUT;
        if stale && !self.pending.is_empty() {
            out.push(Parsed::Junk(std::mem::take(&mut self.pending)));
        }
        self.last_byte_at = now;
        self.pending.extend_from_slice(bytes);
        // A cursor, not a drain per frame: draining the front of a large buffer once per frame
        // made a big burst of short frames quadratic.
        let mut pos = 0;
        loop {
            let Some(start) = find_preamble(&self.pending[pos..]) else {
                pos = self.drop_leading_junk(pos, &mut out);
                break;
            };
            if start > 0 {
                out.push(Parsed::Junk(self.pending[pos..pos + start].to_vec()));
                pos += start;
            }
            let Some(end) = self.pending[pos..].iter().position(|b| *b == END) else {
                if self.pending.len() - pos > MAX_PENDING {
                    out.push(Parsed::Junk(self.pending[pos..].to_vec()));
                    pos = self.pending.len();
                }
                break;
            };
            let raw = self.pending[pos..=pos + end].to_vec();
            pos += end + 1;
            out.push(frame_or_junk(raw));
        }
        self.pending.drain(..pos);
        out
    }

    // [@ANCHOR: radioctl_civ_parser_drop_leading_junk]
    /// With no preamble at or after `pos`, everything but a trailing lone `FE` is junk. Returns
    /// the position after the junk.
    fn drop_leading_junk(&self, pos: usize, out: &mut Vec<Parsed>) -> usize {
        let rest = &self.pending[pos..];
        let keep = usize::from(rest.last() == Some(&PREAMBLE));
        let cut = rest.len().saturating_sub(keep);
        if cut > 0 {
            out.push(Parsed::Junk(rest[..cut].to_vec()));
        }
        pos + cut
    }
}

fn find_preamble(bytes: &[u8]) -> Option<usize> {
    bytes.windows(2).position(|w| w == [PREAMBLE, PREAMBLE])
}

// [@ANCHOR: radioctl_civ_frame_or_junk]
/// Turns the bytes `FE FE ... FD` into a frame, or junk. A later preamble restarts the frame.
fn frame_or_junk(raw: Vec<u8>) -> Parsed {
    let restart = raw
        .windows(2)
        .enumerate()
        .skip(1)
        .filter(|(_, w)| *w == [PREAMBLE, PREAMBLE])
        .map(|(i, _)| i)
        .next_back();
    if let Some(at) = restart {
        return frame_or_junk(raw.get(at..).map(<[u8]>::to_vec).unwrap_or_default());
    }
    let body = raw.get(2..raw.len().saturating_sub(1)).unwrap_or(&[]);
    match body {
        [to, from, cmd, data @ ..] => Parsed::Frame(Frame {
            to: *to,
            from: *from,
            cmd: *cmd,
            data: data.to_vec(),
        }),
        _ => Parsed::Junk(raw),
    }
}

/// The CI-V client engine for one rig.
// [@ANCHOR: radioctl_civ_civ_engine]
#[derive(Debug)]
pub struct CivEngine {
    desc: RigDescription,
    params: CivParams,
    parser: FrameParser,
    /// The last mode the rig reported; the filter index tables depend on it.
    mode: Option<Mode>,
    /// The filter number (1 to 3) the rig last reported with its mode; resent with `26 00`.
    filter_number: u8,
    /// The band the mode commands address on a model whose command `26` selector is Main or Sub
    /// (see `mode_selector`): the last band selected by `07 D0`/`D1` or reported by `07 D2`, which
    /// every mode read asks for.
    band: Receiver,
    scope: Option<ScopeAssembler>,
    /// The state a PTT set asked for, between the set and the next reply: some Xiegu radios answer
    /// it with `1C 00 <state>` instead of `FB` (Hamlib's `x108g_set_ptt` comment), which counts as
    /// the acknowledgement only when it echoes that state. A `1C 00` of the other state (the set's
    /// reply lost, then a late read answer or a report) is the rig's state, never the ack.
    awaiting_ptt_ack: Option<bool>,
    /// A PTT read has been written and no `1C 00` frame has come since. The rig answers in order, so the next one is that read's
    /// answer and not the echo of a PTT set written after it (an emergency unkey abandons the read, not its reply).
    ptt_read_owed: bool,
    /// The tone flags (`16 42` tone, `16 43` tone squelch, `16 4B` DCS) as the last read of the
    /// tone mode has collected them; the mode is reported when the third arrives.
    tone_flags: [Option<bool>; 3],
    /// True while the first acknowledgement of a three-frame tone-mode set is still to come.
    tone_ack_first: bool,
    /// The acknowledgements of a multi-frame set still to be absorbed after the first.
    tone_ack_extra: u8,
    /// Which read of command `0F` (split or repeater shift) was asked last: the rig answers both
    /// with one byte, so the reply is only meaningful for the read that was asked.
    asked_0f: Option<Field>,
    /// The line speed the rig is opened at (0 until told), which sizes the power-on wake preamble.
    baud: u32,
}

/// How long the rig is given to boot after `18 01` before anything else is sent to it. The CI-V
/// guides give no figure; this is the time the rig needs to start answering, with margin, and a
/// command sent into a rig that is still starting is only lost, never harmful.
pub const POWER_ON_WAIT: Duration = Duration::from_secs(3);

impl CivEngine {
    // [@ANCHOR: radioctl_civ_engine_new]
    /// Builds an engine from a CI-V description.
    pub fn new(desc: RigDescription) -> Result<CivEngine, RigError> {
        let params = match (&desc.family, &desc.civ) {
            (Family::IcomCiv, Some(params)) => params.clone(),
            _ => {
                return Err(RigError::new(
                    ErrorKind::Unsupported,
                    "not a CI-V description",
                ))
            }
        };
        let scope = desc.scope.clone().map(ScopeAssembler::new);
        Ok(CivEngine {
            desc,
            params,
            parser: FrameParser::default(),
            mode: None,
            filter_number: DEFAULT_FILTER_NUMBER,
            band: Receiver::Main,
            scope,
            awaiting_ptt_ack: None,
            ptt_read_owed: false,
            tone_flags: [None; 3],
            tone_ack_first: false,
            tone_ack_extra: 0,
            asked_0f: None,
            baud: 0,
        })
    }

    // [@ANCHOR: radioctl_civ_engine_power_on_frame]
    /// The bytes of the power-on command: `FE` repeated as the model's guide says for the line
    /// speed (the count includes the two of the ordinary preamble), then `to from 18 01 FD`. A
    /// radio that is off ignores the ordinary frame; the long run of `FE` is what wakes its CI-V
    /// receiver. Bytes only: the rig answers nothing until it has started.
    pub fn power_on_frame(&self) -> Vec<u8> {
        let fe = self.params.wake_table.fe_count(self.baud);
        let frame = Frame {
            to: self.params.address,
            from: self.params.controller,
            cmd: 0x18,
            data: vec![0x01],
        }
        .to_bytes();
        let mut bytes = vec![PREAMBLE; fe.saturating_sub(2)];
        bytes.extend_from_slice(&frame);
        bytes
    }

    // [@ANCHOR: radioctl_civ_engine_scope_request]
    /// The request for a scope command (command 27). Fails when the model has no scope or a value
    /// does not fit its field. A query's answer is not waited for (`ReplyKind::None`); the
    /// operations of [`Op`] wait for it.
    pub fn scope_request(&self, command: ScopeCommand) -> Result<Request, RigError> {
        let reply = if command.is_query() {
            ReplyKind::None
        } else {
            ReplyKind::Ack
        };
        self.scope_request_for(command, reply)
    }

    // [@ANCHOR: radioctl_civ_engine_scope_request_for]
    fn scope_request_for(
        &self,
        command: ScopeCommand,
        reply: ReplyKind,
    ) -> Result<Request, RigError> {
        if self.desc.scope.is_none() {
            return Err(Self::unsupported("this model has no scope description"));
        }
        let data = civ_scope::command_data(command)
            .ok_or_else(|| Self::unsupported("scope value out of range"))?;
        let (sub, rest) = data
            .split_first()
            .ok_or_else(|| Self::unsupported("empty scope command"))?;
        let mut payload = vec![*sub];
        payload.extend_from_slice(rest);
        Ok(self.command(civ_scope::SCOPE_CMD, &payload, reply))
    }

    // [@ANCHOR: radioctl_civ_engine_encode_scope]
    /// The scope operations of the core API as command 27. A span the model's menu does not
    /// offer is refused here rather than sent for the rig to refuse.
    fn encode_scope(&self, op: &Op) -> Option<Result<Request, RigError>> {
        let ack = ReplyKind::Ack;
        let (command, reply) = match op {
            Op::SetScopeOutput(on) => (ScopeCommand::SetOutput(*on), ack),
            Op::GetScopeOutput => (
                ScopeCommand::GetOutput,
                ReplyKind::Observation(Field::ScopeOutput),
            ),
            Op::SetScopeAxis(rx, axis) => (ScopeCommand::SetMode(*rx, (*axis).into()), ack),
            Op::GetScopeAxis(rx) => (
                ScopeCommand::GetMode(*rx),
                ReplyKind::Observation(Field::ScopeAxis(*rx)),
            ),
            Op::SetScopeSpan(rx, span) => {
                let offered = self
                    .desc
                    .scope
                    .as_ref()
                    .is_none_or(|s| s.spans_hz.is_empty() || s.spans_hz.contains(&span.0));
                if !offered {
                    return Some(Err(Self::unsupported("span not offered by this scope")));
                }
                (ScopeCommand::SetSpan(*rx, *span), ack)
            }
            Op::GetScopeSpan(rx) => (
                ScopeCommand::GetSpan(*rx),
                ReplyKind::Observation(Field::ScopeSpan(*rx)),
            ),
            Op::SetScopeEdges(range, edge, low, high) => {
                (ScopeCommand::SetEdges(*range, *edge, *low, *high), ack)
            }
            Op::SetScopeReference(rx, centi_db) => {
                (ScopeCommand::SetReference(*rx, *centi_db), ack)
            }
            Op::GetScopeReference(rx) => (
                ScopeCommand::GetReference(*rx),
                ReplyKind::Observation(Field::ScopeReference(*rx)),
            ),
            _ => return None,
        };
        Some(self.scope_request_for(command, reply))
    }

    // [@ANCHOR: radioctl_civ_engine_scope_dropped]
    /// Scope frames or sweeps discarded as out of order or malformed.
    pub fn scope_dropped(&self) -> u64 {
        self.scope.as_ref().map_or(0, ScopeAssembler::dropped)
    }
}

// [@ANCHOR: radioctl_civ_level_sub]
/// Wire sub-command of a level under `14`, for the levels this engine supports.
fn level_sub(level: Level) -> Option<u8> {
    match level {
        Level::AfGain => Some(0x01),
        Level::RfGain => Some(0x02),
        Level::RfPower => Some(0x0A),
        Level::MicGain => Some(0x0B),
        Level::MonitorLevel => Some(0x15),
        Level::KeyerSpeed => Some(KEYER_SUB),
        Level::Squelch => Some(0x03),
        Level::Attenuator
        | Level::Preamp
        | Level::Dither
        | Level::Preselector
        | Level::Antenna
        | Level::Agc => None,
    }
}

// [@ANCHOR: radioctl_civ_meter_sub]
/// Wire sub-command of a raw meter under `15` (`S_SWR` to `S_ID` of Hamlib's `icom_defs.h`).
pub fn meter_sub(meter: Meter) -> u8 {
    match meter {
        Meter::Swr => 0x12,
        Meter::Alc => 0x13,
        Meter::Comp => 0x14,
        Meter::Vd => 0x15,
        Meter::Id => 0x16,
    }
}

// [@ANCHOR: radioctl_civ_sub_meter]
/// The raw meter behind a `15` sub-command.
pub fn sub_meter(sub: u8) -> Option<Meter> {
    Meter::ALL
        .into_iter()
        .find(|meter| meter_sub(*meter) == sub)
}

// [@ANCHOR: radioctl_civ_base_mode]
/// The sideband a data mode sits on and the DATA flag: `Data` is USB with DATA, `DataR` LSB
/// with DATA, every other mode itself with DATA off.
pub fn base_mode(mode: Mode) -> (Mode, bool) {
    match mode {
        Mode::Data => (Mode::Usb, true),
        Mode::DataR => (Mode::Lsb, true),
        other => (other, false),
    }
}

// [@ANCHOR: radioctl_civ_mode_with_data]
/// The mode a sideband plus the DATA flag stands for; `None` for DATA on a mode that has no
/// data variant in radioctl's vocabulary (AM-D and FM-D exist on the radios but not here).
pub fn mode_with_data(base: Mode, data: bool) -> Option<Mode> {
    match (base, data) {
        (Mode::Usb, true) => Some(Mode::Data),
        (Mode::Lsb, true) => Some(Mode::DataR),
        (_, true) => None,
        (mode, false) => Some(mode),
    }
}

/// The level behind a `14` sub-command.
fn sub_level(sub: u8) -> Option<Level> {
    [
        Level::AfGain,
        Level::RfGain,
        Level::RfPower,
        Level::MicGain,
        Level::MonitorLevel,
        Level::KeyerSpeed,
        Level::Squelch,
    ]
    .into_iter()
    .find(|level| level_sub(*level) == Some(sub))
}

/// The `14` sub-command of the CW keyer speed (`14 0C`).
const KEYER_SUB: u8 = 0x0C;
/// Slowest keyer speed in words per minute.
pub const KEYER_WPM_MIN: u16 = 6;
/// Fastest keyer speed in words per minute.
pub const KEYER_WPM_MAX: u16 = 48;
/// The raw `14 0C` value of each whole keyer speed from 6 to 48 wpm, in order. The radio's scale
/// is not linear (its raw steps are 6, 5, 7 and 6 apart): these are the values Hamlib 4.6.2 sends
/// and accepts for the IC-7300 family (facts from its behaviour, which settled the number of
/// steps, the end points 0 and 250, and that the top of the 0 to 255 range is never used).
/// Unverified on a radio.
const KEYER_RAW: [u16; 43] = [
    0, 7, 12, 19, 25, 31, 37, 43, 49, 55, 61, 67, 73, 79, 84, 91, 97, 103, 108, 114, 121, 128, 134,
    140, 144, 151, 156, 164, 169, 175, 182, 188, 192, 199, 203, 211, 215, 224, 229, 234, 239, 244,
    250,
];

// [@ANCHOR: radioctl_civ_keyer_wpm_to_raw]
/// The raw `14 0C` value for a keyer speed in words per minute; `None` outside 6 to 48.
pub fn keyer_wpm_to_raw(wpm: u16) -> Option<u16> {
    let index = usize::from(wpm.checked_sub(KEYER_WPM_MIN)?);
    KEYER_RAW.get(index).copied()
}

// [@ANCHOR: radioctl_civ_keyer_raw_to_wpm]
/// The keyer speed in words per minute for a raw `14 0C` value: the slowest speed whose raw
/// value is not below it; `None` above 250, which the radio never sends.
pub fn keyer_raw_to_wpm(raw: u16) -> Option<u16> {
    let index = KEYER_RAW.iter().position(|step| *step >= raw)?;
    u16::try_from(index).ok().map(|i| i + KEYER_WPM_MIN)
}

/// Largest level value a rig takes (levels are 0000 to 0255 in BCD).
const MAX_LEVEL: u16 = 255;
/// Largest raw meter deflection (meters are 0000 to 0255 in BCD).
const MAX_METER: u16 = 255;
/// The filter number sent with `26 00` before any reply has reported one (unverified choice:
/// the radios number their filters 1 to 3 and Hamlib resends the number it last read).
const DEFAULT_FILTER_NUMBER: u8 = 1;
/// Largest RIT/XIT offset, in hertz (4 BCD digits).
const MAX_OFFSET_HZ: u16 = 9_999;

// [@ANCHOR: radioctl_civ_encode_rit_offset]
/// The 3 data bytes of the RIT/XIT offset after `21 00`: tens and ones, thousands and hundreds,
/// then a sign byte (1 is negative).
pub fn encode_rit_offset(hz: i16) -> Option<[u8; 3]> {
    let magnitude = hz.unsigned_abs();
    if magnitude > MAX_OFFSET_HZ {
        return None;
    }
    let pair = |n: u16| (((n / 10) as u8) << 4) | ((n % 10) as u8);
    Some([
        pair(magnitude % 100),
        pair(magnitude / 100),
        u8::from(hz < 0),
    ])
}

// [@ANCHOR: radioctl_civ_decode_rit_offset]
/// The offset in hertz from the 3 data bytes after `21 00`.
pub fn decode_rit_offset(bytes: &[u8]) -> Option<i16> {
    let [low, high, sign] = bytes else {
        return None;
    };
    let digits = |b: u8| -> Option<i16> {
        let (h, l) = (b >> 4, b & 15);
        (h <= 9 && l <= 9).then(|| i16::from(h) * 10 + i16::from(l))
    };
    let magnitude = digits(*high)? * 100 + digits(*low)?;
    Some(if *sign == 0 { magnitude } else { -magnitude })
}

// [@ANCHOR: radioctl_civ_filter_index_to_hz]
/// The width in hertz of filter index `index` (command `1A 03`): 0 to 9 are 50 to 500 Hz in
/// steps of 50, 10 to 40 are 600 to 3600 Hz in steps of 100 (SSB, CW, RTTY); for AM the index
/// 0 to 49 is 200 to 10000 Hz in steps of 200. `None` outside the table.
pub fn filter_index_to_hz(am: bool, index: u8) -> Option<u32> {
    let index = u32::from(index);
    if am {
        return (index <= 49).then(|| (index + 1) * 200);
    }
    match index {
        0..=9 => Some((index + 1) * 50),
        10..=40 => Some(600 + (index - 10) * 100),
        _ => None,
    }
}

// [@ANCHOR: radioctl_civ_filter_hz_to_index]
/// The filter index whose width is exactly `hz`, or `None` when the table has no such width.
pub fn filter_hz_to_index(am: bool, hz: u32) -> Option<u8> {
    (0..=49u8).find(|index| filter_index_to_hz(am, *index) == Some(hz))
}

/// The `16` sub-commands of the three tone flags: tone, tone squelch, DCS.
const TONE_FLAGS: [u8; 3] = [0x42, 0x43, 0x4B];

// [@ANCHOR: radioctl_civ_encode_repeater_offset]
/// The 3 data bytes of the repeater offset after `0D`: units of 100 Hz as six BCD digits,
/// least-significant pair first. `None` unless `hz` is a multiple of 100 Hz below 100 MHz.
pub fn encode_repeater_offset(hz: Hz) -> Option<[u8; 3]> {
    if !hz.0.is_multiple_of(100) {
        return None;
    }
    let bytes = encode_bcd_freq_len(Hz(hz.0 / 100), 3)?;
    bytes.try_into().ok()
}

// [@ANCHOR: radioctl_civ_decode_repeater_offset]
/// The offset in hertz from the 3 data bytes after `0C`.
pub fn decode_repeater_offset(bytes: &[u8]) -> Option<Hz> {
    if bytes.len() != 3 {
        return None;
    }
    decode_bcd_freq(bytes).map(|units| Hz(units.0 * 100))
}

// [@ANCHOR: radioctl_civ_encode_tone_digits]
/// A tone (tenths of a hertz) or a DCS code as six BCD digits in three bytes, most-significant
/// pair first. `None` above 999,999.
pub fn encode_tone_digits(value: u16) -> Option<[u8; 3]> {
    let mut bytes = encode_bcd_freq_len(Hz(u64::from(value)), 3)?;
    bytes.reverse();
    bytes.try_into().ok()
}

// [@ANCHOR: radioctl_civ_decode_tone_digits]
/// The value of 2 or 3 BCD bytes, most-significant pair first (`00 08 85` is 885).
pub fn decode_tone_digits(bytes: &[u8]) -> Option<u16> {
    let mut little = bytes.to_vec();
    little.reverse();
    decode_bcd_freq(&little).and_then(|v| u16::try_from(v.0).ok())
}

fn bcd_pair(value: u16) -> u8 {
    (((value / 10) as u8) << 4) | ((value % 10) as u8)
}

// [@ANCHOR: radioctl_civ_decode_bcd_byte]
/// One BCD byte (`0x20` is 20); `None` if a nibble is not a digit.
fn decode_bcd_byte(byte: u8) -> Option<u16> {
    let (high, low) = (byte >> 4, byte & 15);
    (high <= 9 && low <= 9).then(|| u16::from(high) * 10 + u16::from(low))
}

impl CivEngine {
    fn unsupported(what: &str) -> RigError {
        RigError::new(ErrorKind::Unsupported, what.to_string())
    }

    fn command(&self, cmd: u8, data: &[u8], reply: ReplyKind) -> Request {
        let frame = Frame {
            to: self.params.address,
            from: self.params.controller,
            cmd,
            data: data.to_vec(),
        };
        Request {
            bytes: frame.to_bytes(),
            reply,
        }
    }

    fn get(&self, cmd: u8, data: &[u8], field: Field) -> Request {
        self.command(cmd, data, ReplyKind::Observation(field))
    }

    fn set(&self, cmd: u8, data: &[u8]) -> Request {
        self.command(cmd, data, ReplyKind::Ack)
    }

    // [@ANCHOR: radioctl_civ_engine_filter_table_is_am]
    fn filter_table_is_am(&self) -> Result<bool, RigError> {
        match self.mode {
            Some(Mode::Am | Mode::Sam | Mode::SamL | Mode::SamU) => Ok(true),
            Some(Mode::Fm | Mode::Wfm) => Err(Self::unsupported("no filter width in FM")),
            Some(_) => Ok(false),
            None => Err(Self::unsupported(
                "read the mode before the filter width: the index tables differ",
            )),
        }
    }

    // [@ANCHOR: radioctl_civ_engine_has_data_modes]
    /// True when the description lists `data` (USB plus DATA): the model takes command `26` for
    /// the mode, which carries the DATA flag that `04` and `06` lack.
    fn has_data_modes(&self) -> bool {
        self.desc.mode_code(Mode::Data).is_some()
    }

    // [@ANCHOR: radioctl_civ_engine_mode_selector]
    /// The selector byte of command `26`: on the models with the full Main/Sub set (IC-7610,
    /// IC-7760) it is `00` Main or `01` Sub, the band last selected; on the others it is `00`, the
    /// selected VFO.
    fn mode_selector(&self) -> u8 {
        u8::from(self.params.main_sub == CivMainSub::Full && self.band == Receiver::Sub)
    }

    // [@ANCHOR: radioctl_civ_engine_decode_mode]
    /// The mode of a `04`/`01` reply (`code filter`) or a `26 00` reply (`code data filter`):
    /// the code's plain mode, or its data variant when the DATA byte is set. The filter number
    /// is kept for the next `26 00` set.
    fn decode_mode(&mut self, code: u8, data: bool, filter: Option<u8>) -> Option<Observation> {
        let base = self.desc.code_mode(code)?;
        let base = base_mode(base).0;
        let mode = mode_with_data(base, data)?;
        if let Some(filter) = filter.filter(|f| (1..=3).contains(f)) {
            self.filter_number = filter;
        }
        Some(Observation::Mode(mode))
    }

    // [@ANCHOR: radioctl_civ_engine_freq_bytes]
    /// The frequency as the BCD field of this model: 4, 5 or 6 bytes.
    fn freq_bytes(&self, hz: Hz) -> Result<Vec<u8>, RigError> {
        let len = self.desc.civ.as_ref().map_or(5, |c| c.field_len(hz));
        encode_bcd_freq_len(hz, len)
            .ok_or_else(|| Self::unsupported("frequency has more digits than the model's field"))
    }

    // [@ANCHOR: radioctl_civ_engine_encode_f8101]
    /// The IC-F8101's own commands for the frequency set (`1A 35` and the five-byte field) and
    /// the mode read and set (`1A 34`, `1A 36`, each with a `00` byte before the mode code).
    /// Facts from Hamlib 4.6.2 `rigs/icom/icf8101.c` (`icf8101_set_freq`, `icf8101_set_mode`,
    /// `icf8101_get_mode`); the radio's own CI-V table was not read. Unverified on a radio.
    fn encode_f8101(&mut self, op: &Op) -> Option<Result<Request, RigError>> {
        Some(match op {
            Op::SetFrequency(Vfo::A, hz) => self.freq_bytes(*hz).map(|bcd| {
                let mut data = vec![0x35];
                data.extend(bcd);
                self.set(0x1A, &data)
            }),
            Op::GetMode => Ok(self.get(0x1A, &[0x34], Field::Mode)),
            Op::SetMode(mode) => match self.desc.mode_code(*mode) {
                Some(code) => {
                    self.mode = Some(*mode);
                    Ok(self.set(0x1A, &[0x36, 0x00, code]))
                }
                None => Err(Self::unsupported("mode not in the description")),
            },
            _ => return None,
        })
    }

    // [@ANCHOR: radioctl_civ_engine_encode_vfo_b_split]
    fn encode_vfo_b_or_split(&mut self, op: &Op) -> Option<Result<Request, RigError>> {
        Some(match op {
            Op::GetFrequency(Vfo::B) => Ok(self.get(0x25, &[0x01], Field::Frequency(Vfo::B))),
            Op::SetFrequency(Vfo::B, hz) => self.freq_bytes(*hz).map(|bcd| {
                let mut data = vec![0x01];
                data.extend(bcd);
                self.set(0x25, &data)
            }),
            Op::GetSplit => {
                self.asked_0f = Some(Field::Split);
                Ok(self.get(0x0F, &[], Field::Split))
            }
            Op::SetSplit(on) => Ok(self.set(0x0F, &[u8::from(*on)])),
            _ => return None,
        })
    }

    // [@ANCHOR: radioctl_civ_engine_encode_main_sub]
    /// The Main/Sub band commands of command `07` (`civ.main_sub`): `D0` selects Main and `D1` Sub
    /// on a model that has `select`, `select-read` or `full`; `D2` reads the selection on the last
    /// two, and `C0`, `C1`, `C2` set and read dual watch on `full` only (IC-7610, IC-7600,
    /// IC-7800, IC-7760; IC-9700 and IC-7851 are `select-read`). Anything else, the transmit band
    /// included, is refused as unsupported. Facts: IC-7610 CI-V guide and IC-9100 manual
    /// command tables (see the description facts). Unverified on a radio.
    fn encode_main_sub(&mut self, op: &Op) -> Option<Result<Request, RigError>> {
        let level = self.params.main_sub;
        let full = level == CivMainSub::Full;
        let readable = full || level == CivMainSub::SelectRead;
        Some(match op {
            Op::SelectReceiver(rx) if level != CivMainSub::None => {
                self.band = *rx;
                Ok(self.set(0x07, &[if *rx == Receiver::Sub { 0xD1 } else { 0xD0 }]))
            }
            Op::GetReceiver if readable => Ok(self.get(0x07, &[0xD2], Field::Receiver)),
            Op::SetDualWatch(on) if full => Ok(self.set(0x07, &[if *on { 0xC1 } else { 0xC0 }])),
            Op::GetDualWatch if full => Ok(self.get(0x07, &[0xC2], Field::DualWatch)),
            Op::SelectReceiver(_)
            | Op::GetReceiver
            | Op::SetTxReceiver(_)
            | Op::GetTxReceiver
            | Op::SetDualWatch(_)
            | Op::GetDualWatch => Err(Self::unsupported(
                "not a Main/Sub command on this Icom model",
            )),
            _ => return None,
        })
    }

    // [@ANCHOR: radioctl_civ_engine_encode_repeater]
    /// The repeater and tone ops. Shift is command `0F` with `10` simplex, `11` minus, `12` plus
    /// (the same command as split); the offset is `0C` (read) and `0D` (set), three BCD bytes in
    /// units of 100 Hz, least-significant pair first; the CTCSS tone is `1B 00` and the DCS code
    /// `1B 02` (a polarity byte, then the code as four BCD digits), the tone as three BCD bytes
    /// of tenths of a hertz, most-significant first. The tone mode is three flags, `16 42` tone,
    /// `16 43` tone squelch and `16 4B` DCS: a set sends the three frames back to back and
    /// the engine passes on the first acknowledgement and absorbs the other two; a read sends the
    /// three reads and reports the mode when the third answer arrives. Facts from Hamlib 4.6.2
    /// `rigs/icom/icom.c` (`icom_set_rptr_shift`, `icom_set_rptr_offs`, `icom_set_ctcss_tone`,
    /// `icom_set_dcs_code`, `icom_set_func`) and `icom_defs.h`; Icom's own guide was not read.
    /// Unverified on a radio; Hamlib notes that the shift read does not work on an IC-706MkIIG.
    fn encode_repeater(&mut self, op: &Op) -> Option<Result<Request, RigError>> {
        Some(match op {
            Op::GetRepeaterShift => {
                self.asked_0f = Some(Field::RepeaterShift);
                Ok(self.get(0x0F, &[], Field::RepeaterShift))
            }
            Op::SetRepeaterShift(shift) => Ok(self.set(
                0x0F,
                &[match shift {
                    RepeaterShift::Simplex => 0x10,
                    RepeaterShift::Minus => 0x11,
                    RepeaterShift::Plus => 0x12,
                }],
            )),
            Op::GetRepeaterOffset => Ok(self.get(0x0C, &[], Field::RepeaterOffset)),
            Op::SetRepeaterOffset(hz) => encode_repeater_offset(*hz)
                .map(|bytes| self.set(0x0D, &bytes))
                .ok_or_else(|| {
                    Self::unsupported("offset must be a multiple of 100 Hz below 100 MHz")
                }),
            Op::GetCtcssTone => Ok(self.get(0x1B, &[0x00], Field::CtcssTone)),
            Op::SetCtcssTone(tenths) => encode_tone_digits(*tenths)
                .map(|bytes| self.set(0x1B, &[&[0x00][..], &bytes[..]].concat()))
                .ok_or_else(|| Self::unsupported("tone does not fit six digits")),
            Op::GetDcsCode => Ok(self.get(0x1B, &[0x02], Field::DcsCode)),
            Op::SetDcsCode(code) => match encode_tone_digits(*code) {
                Some([0, high, low]) => Ok(self.set(0x1B, &[0x02, 0x00, high, low])),
                _ => Err(Self::unsupported("DCS code does not fit four digits")),
            },
            Op::GetToneMode => {
                self.tone_flags = [None; 3];
                let mut bytes = Vec::new();
                for sub in TONE_FLAGS {
                    bytes.extend(self.command(0x16, &[sub], ReplyKind::None).bytes);
                }
                Ok(Request {
                    bytes,
                    reply: ReplyKind::Observation(Field::ToneMode),
                })
            }
            Op::SetToneMode(mode) => {
                let on = match mode {
                    ToneMode::Off => [false, false, false],
                    ToneMode::Tone => [true, false, false],
                    ToneMode::Tsql => [false, true, false],
                    ToneMode::Dcs => [false, false, true],
                };
                let mut bytes = Vec::new();
                for (sub, on) in TONE_FLAGS.into_iter().zip(on) {
                    bytes.extend(
                        self.command(0x16, &[sub, u8::from(on)], ReplyKind::Ack)
                            .bytes,
                    );
                }
                self.tone_ack_first = true;
                self.tone_ack_extra = 2;
                Ok(Request {
                    bytes,
                    reply: ReplyKind::Ack,
                })
            }
            _ => return None,
        })
    }

    // [@ANCHOR: radioctl_civ_engine_encode_rit_xit]
    fn encode_rit_xit(&self, op: &Op) -> Option<Result<Request, RigError>> {
        Some(match op {
            Op::GetRit => Ok(self.get(0x21, &[0x01], Field::Rit)),
            Op::SetRit(on) => Ok(self.set(0x21, &[0x01, u8::from(*on)])),
            Op::GetXit => Ok(self.get(0x21, &[0x02], Field::Xit)),
            Op::SetXit(on) => Ok(self.set(0x21, &[0x02, u8::from(*on)])),
            Op::GetRitOffset => Ok(self.get(0x21, &[0x00], Field::RitOffset)),
            Op::SetRitOffset(hz) => match encode_rit_offset(*hz) {
                Some(bytes) => {
                    let mut data = vec![0x00];
                    data.extend(bytes);
                    Ok(self.set(0x21, &data))
                }
                None => Err(Self::unsupported("RIT offset beyond 9999 Hz")),
            },
            _ => return None,
        })
    }

    // [@ANCHOR: radioctl_civ_engine_encode_front_end]
    /// Sets the attenuator (`11`, one BCD byte of decibels) or the preamplifier (`16 02`, a step
    /// number), when the description lists the value.
    fn encode_front_end(&self, level: Level, value: u16) -> Result<Request, RigError> {
        let step = attenuation::step_of(&self.desc, level, value)?;
        if level == Level::Attenuator {
            if value > 99 {
                return Err(Self::unsupported("attenuation does not fit one BCD byte"));
            }
            Ok(self.set(0x11, &[bcd_pair(value)]))
        } else {
            Ok(self.set(0x16, &[0x02, step]))
        }
    }

    // [@ANCHOR: radioctl_civ_engine_encode_levels_and_filter]
    fn encode_levels_and_filter(&self, op: &Op) -> Option<Result<Request, RigError>> {
        Some(match op {
            Op::GetLevel(level @ Level::Attenuator) => attenuation::step_of(&self.desc, *level, 0)
                .map(|_| self.get(0x11, &[], Field::Level(*level))),
            Op::GetLevel(level @ Level::Preamp) => attenuation::step_of(&self.desc, *level, 0)
                .map(|_| self.get(0x16, &[0x02], Field::Level(*level))),
            // `12` (antenna): the read has no data; the select is sub-command ANT1..4 = 00..03
            // and RX ANT off. Models without a port list refuse.
            Op::GetLevel(Level::Antenna) if self.desc.levels.antenna_ports > 0 => {
                Ok(self.get(0x12, &[], Field::Level(Level::Antenna)))
            }
            Op::SetLevel(Level::Antenna, port)
                if (1..=u16::from(self.desc.levels.antenna_ports)).contains(port) =>
            {
                Ok(self.set(0x12, &[u8::try_from(port - 1).unwrap_or(0), 0x00]))
            }
            Op::GetLevel(Level::Antenna) | Op::SetLevel(Level::Antenna, _) => {
                Err(Self::unsupported("no such antenna port on this model"))
            }
            Op::SetLevel(level @ (Level::Attenuator | Level::Preamp), value) => {
                self.encode_front_end(*level, *value)
            }
            Op::GetLevel(Level::Agc) if self.desc.levels.agc => {
                Ok(self.get(0x16, &[0x12], Field::Level(Level::Agc)))
            }
            Op::SetLevel(Level::Agc, speed @ 1..=3) if self.desc.levels.agc => {
                Ok(self.set(0x16, &[0x12, u8::try_from(*speed).unwrap_or(1)]))
            }
            Op::GetLevel(Level::Agc) | Op::SetLevel(Level::Agc, _) => {
                Err(Self::unsupported("no such AGC setting on this model"))
            }
            Op::GetLevel(Level::Squelch) | Op::SetLevel(Level::Squelch, _)
                if !self.desc.levels.squelch =>
            {
                Err(Self::unsupported("the model has no squelch level"))
            }
            Op::GetLevel(level) | Op::SetLevel(level, _) if self.desc.levels.lacks(*level) => {
                Err(Self::unsupported("the model has no such level"))
            }
            Op::GetLevel(level) => match level_sub(*level) {
                Some(sub) => Ok(self.get(0x14, &[sub], Field::Level(*level))),
                None => Err(Self::unsupported("level not implemented for CI-V")),
            },
            Op::SetLevel(Level::KeyerSpeed, wpm) => match keyer_wpm_to_raw(*wpm) {
                Some(raw) => {
                    let mut data = vec![KEYER_SUB];
                    data.extend(encode_bcd_meter(raw));
                    Ok(self.set(0x14, &data))
                }
                None => Err(Self::unsupported("keyer speed outside 6 to 48 wpm")),
            },
            Op::SetLevel(level, value) => match (level_sub(*level), *value <= MAX_LEVEL) {
                (Some(sub), true) => {
                    let mut data = vec![sub];
                    data.extend(encode_bcd_meter(*value));
                    Ok(self.set(0x14, &data))
                }
                (None, _) => Err(Self::unsupported("level not implemented for CI-V")),
                (_, false) => Err(Self::unsupported("level above 255")),
            },
            Op::GetFilterWidth => match self.filter_table_is_am() {
                Ok(_) => Ok(self.get(0x1A, &[0x03], Field::FilterWidth)),
                Err(e) => Err(e),
            },
            Op::SetFilterWidth(hz) => self.filter_table_is_am().and_then(|am| {
                let index = u32::try_from(hz.0)
                    .ok()
                    .and_then(|width| filter_hz_to_index(am, width))
                    .ok_or_else(|| Self::unsupported("no filter of exactly that width"))?;
                Ok(self.set(0x1A, &[0x03, bcd_pair(u16::from(index))]))
            }),
            Op::GetModelId => Ok(self.get(0x19, &[0x00], Field::ModelId)),
            _ => return None,
        })
    }
}

impl ProtocolEngine for CivEngine {
    fn description(&self) -> &RigDescription {
        &self.desc
    }

    // [@ANCHOR: radioctl_civ_engine_encode]
    fn encode(&mut self, op: &Op) -> Result<Request, RigError> {
        if !self.desc.capabilities.has(op.required_capability()) {
            return Err(Self::unsupported("capability not in the rig description"));
        }
        if matches!(op, Op::GetPtt) {
            self.ptt_read_owed = true;
        }
        self.awaiting_ptt_ack = match op {
            Op::SetPtt(on) => Some(*on),
            _ => None,
        };
        let ack = ReplyKind::Ack;
        if let Some(done) = self.encode_repeater(op) {
            return done;
        }
        if let Some(done) = self
            .encode_vfo_b_or_split(op)
            .or_else(|| self.encode_main_sub(op))
            .or_else(|| self.encode_rit_xit(op))
            .or_else(|| self.encode_levels_and_filter(op))
            .or_else(|| self.encode_scope(op))
        {
            return done;
        }
        if self
            .desc
            .civ
            .as_ref()
            .is_some_and(|c| c.command_set == CivCommandSet::F8101)
        {
            if let Some(done) = self.encode_f8101(op) {
                return done;
            }
        }
        let request = match op {
            Op::GetFrequency(_) => {
                self.command(0x03, &[], ReplyKind::Observation(Field::Frequency(Vfo::A)))
            }
            Op::SetFrequency(_, hz) => {
                let bcd = self.freq_bytes(*hz)?;
                self.command(0x05, &bcd, ack)
            }
            Op::GetMode if self.has_data_modes() && self.params.main_sub == CivMainSub::Full => {
                // The operator may have changed bands on the front panel, which sends nothing:
                // ask which band is selected (`07 D2`, the reply moves `band`), then read the
                // mode of both bands; the reply of the band not selected is ignored.
                let mut bytes = self.command(0x07, &[0xD2], ReplyKind::None).bytes;
                for selector in [0x00, 0x01] {
                    bytes.extend(self.command(0x26, &[selector], ReplyKind::None).bytes);
                }
                Request {
                    bytes,
                    reply: ReplyKind::Observation(Field::Mode),
                }
            }
            Op::GetMode if self.has_data_modes() => self.command(
                0x26,
                &[self.mode_selector()],
                ReplyKind::Observation(Field::Mode),
            ),
            Op::GetMode => self.command(0x04, &[], ReplyKind::Observation(Field::Mode)),
            // `08` with two BCD bytes selects the memory channel (IC-7610 CI-V guide, command
            // table: `00 01` to `00 99`). The guide has no command that reads the channel back.
            Op::SetMemoryChannel(n @ 1..=99) => {
                self.command(0x08, &encode_bcd_meter(*n), ReplyKind::Ack)
            }
            Op::SetMemoryChannel(_) => {
                return Err(Self::unsupported("memory channels are 1 to 99"));
            }
            Op::GetMemoryChannel => {
                return Err(Self::unsupported(
                    "the rig cannot report its memory channel",
                ));
            }
            Op::SetMode(mode) => {
                let code = self
                    .desc
                    .mode_code(*mode)
                    .ok_or_else(|| Self::unsupported("mode not in the description"))?;
                // The filter index table depends on the mode (AM differs from the rest, FM has
                // none), and `M mode width` sends the width at once, before any read could
                // report the new mode: take the mode being set as the mode now. A refused set
                // is corrected by the next mode read, which is what `feed` stores.
                self.mode = Some(*mode);
                if self.has_data_modes() {
                    let (_, data) = base_mode(*mode);
                    let selector = self.mode_selector();
                    self.command(
                        0x26,
                        &[selector, code, u8::from(data), self.filter_number],
                        ack,
                    )
                } else {
                    self.command(0x06, &[code], ack)
                }
            }
            // `16 22` the noise blanker and `16 40` the noise reduction, `00` off and `01` on, read
            // by sending the command without the data byte (IC-7610 CI-V guide, command table).
            Op::GetFunction(function) | Op::SetFunction(function, _) => {
                let sub = match function {
                    Function::NoiseBlanker => 0x22,
                    Function::NoiseReduction => 0x40,
                };
                match op {
                    Op::SetFunction(_, on) => self.set(0x16, &[sub, u8::from(*on)]),
                    _ => self.get(0x16, &[sub], Field::Function(*function)),
                }
            }
            Op::GetMeter(meter) => self.command(
                0x15,
                &[meter_sub(*meter)],
                ReplyKind::Observation(Field::Meter(*meter)),
            ),
            Op::GetPtt => self.command(0x1C, &[0x00], ReplyKind::Observation(Field::Ptt)),
            Op::SetPtt(on) => self.command(0x1C, &[0x00, u8::from(*on)], ack),
            Op::GetSignal => self.command(0x15, &[0x02], ReplyKind::Observation(Field::Signal)),
            Op::GetPower => self.command(0x15, &[0x11], ReplyKind::Observation(Field::Power)),
            // `15 01`: the noise or S-meter squelch status, `00` closed and `01` open (IC-7610 CI-V
            // guide, command table, page 3).
            Op::GetSquelch => self.command(0x15, &[0x01], ReplyKind::Observation(Field::Squelch)),
            Op::SendCw(text) => {
                let ok = !text.is_empty()
                    && text.len() <= MAX_CW_CHARS
                    && text.bytes().all(|b| (0x20..0x7F).contains(&b));
                if !ok {
                    return Err(Self::unsupported("CW text must be 1 to 30 printable ASCII"));
                }
                self.command(0x17, text.as_bytes(), ack)
            }
            // Command 17 with the single byte FF stops the CW text being sent and clears the
            // buffer. Fact from Hamlib 4.6.2 `rigs/icom/icom.c` (`icom_stop_morse`: `C_SND_CW`
            // with one data byte 0xff); Icom's CI-V reference guides were not read (see the
            // module note). Unverified on a radio, like the rest of this engine.
            Op::StopCw => self.command(0x17, &[0xFF], ack),
            // `18 00` turns the radio off; it answers `FB` and goes dark (IC-7610, IC-9700, IC-705,
            // IC-7760, IC-7600, IC-7800 and IC-7850/7851 CI-V guides, command table).
            Op::SetPowerState(false) => self.command(0x18, &[0x00], ack),
            // The wake bytes with no reply to wait for; the actor runs it as a stage with the
            // post-on wait (`encode_stages`).
            Op::SetPowerState(true) => Request {
                bytes: self.power_on_frame(),
                reply: ReplyKind::None,
            },
            Op::SetTransceive(_) => {
                return Err(Self::unsupported(
                    "CI-V transceive is set in the rig's menu",
                ));
            }
            _ => {
                return Err(Self::unsupported("not implemented for the CI-V engine"));
            }
        };
        Ok(request)
    }

    // [@ANCHOR: radioctl_civ_engine_encode_stages]
    fn encode_stages(&mut self, op: &Op) -> Result<Option<Vec<Stage>>, RigError> {
        if !matches!(op, Op::SetPowerState(true)) {
            return Ok(None);
        }
        if !self.desc.capabilities.has(op.required_capability()) {
            return Err(Self::unsupported("capability not in the rig description"));
        }
        Ok(Some(vec![Stage {
            bytes: self.power_on_frame(),
            wait: POWER_ON_WAIT,
        }]))
    }

    // [@ANCHOR: radioctl_civ_engine_set_line_baud]
    fn set_line_baud(&mut self, baud: u32) {
        self.baud = baud;
    }

    // [@ANCHOR: radioctl_civ_engine_feed]
    fn feed(&mut self, bytes: &[u8], now: Duration) -> Vec<Inbound> {
        let mut out = Vec::new();
        for item in self.parser.feed(bytes, now) {
            match item {
                Parsed::Junk(junk) => out.push(Inbound::Unrecognised(junk)),
                Parsed::Frame(frame) => {
                    if let Some(event) = self.decode(&frame) {
                        if let Inbound::Observation(Observation::Mode(mode)) = &event {
                            self.mode = Some(*mode);
                        }
                        out.push(event);
                    }
                }
            }
        }
        out
    }
}

impl CivEngine {
    // [@ANCHOR: radioctl_civ_engine_decode_tone_flag]
    /// Keeps one of the three tone flags; the third read answer (`16 4B`) completes the mode,
    /// the precedence being DCS, then tone squelch, then tone. Answers that arrive without a
    /// full read (a stale flag after an unsolicited report) report nothing.
    fn decode_tone_flag(&mut self, sub: u8, state: u8) -> Option<Inbound> {
        let index = TONE_FLAGS.iter().position(|s| *s == sub)?;
        self.tone_flags[index] = Some(state != 0);
        if sub != 0x4B {
            return None;
        }
        let [Some(tone), Some(tsql), Some(dcs)] = self.tone_flags else {
            return None;
        };
        let mode = if dcs {
            ToneMode::Dcs
        } else if tsql {
            ToneMode::Tsql
        } else if tone {
            ToneMode::Tone
        } else {
            ToneMode::Off
        };
        Some(Inbound::Observation(Observation::ToneMode(mode)))
    }

    // [@ANCHOR: radioctl_civ_engine_decode]
    /// Decodes one frame; `None` for our own echoed frames, frames for other stations and scope
    /// frames (those go to the scope assembler).
    fn decode(&mut self, frame: &Frame) -> Option<Inbound> {
        if frame.from == self.params.controller {
            return None;
        }
        let for_us = frame.to == self.params.controller || frame.to == BROADCAST;
        if !for_us || frame.from != self.params.address {
            return None;
        }
        if frame.cmd == civ_scope::SCOPE_CMD {
            return self.decode_scope(&frame.data);
        }
        let data = frame.data.as_slice();
        let ptt_echo = match (frame.cmd, data) {
            (0x1C, [0x00, state]) => Some(*state != 0),
            _ => None,
        };
        let answers_a_read = ptt_echo.is_some() && std::mem::take(&mut self.ptt_read_owed);
        if !answers_a_read && ptt_echo.is_some() && ptt_echo == self.awaiting_ptt_ack {
            self.awaiting_ptt_ack = None;
            return Some(Inbound::Ack);
        }
        if matches!(frame.cmd, OK | NG) {
            self.awaiting_ptt_ack = None;
        }
        let observation = match (frame.cmd, data) {
            (OK, []) if self.tone_ack_first => {
                self.tone_ack_first = false;
                return Some(Inbound::Ack);
            }
            (OK, []) if self.tone_ack_extra > 0 => {
                self.tone_ack_extra -= 1;
                return None;
            }
            (OK, []) => return Some(Inbound::Ack),
            (NG, []) => return Some(Inbound::Nak),
            (0x00 | 0x03, bcd) => decode_bcd_freq(bcd).map(|hz| Observation::Frequency(Vfo::A, hz)),
            (0x12, [port, ..]) if *port < self.desc.levels.antenna_ports => {
                Some(Observation::Level(Level::Antenna, u16::from(*port) + 1))
            }
            (0x25, [selector, bcd @ ..]) => decode_bcd_freq(bcd).and_then(|hz| match selector {
                0x00 => Some(Observation::Frequency(Vfo::A, hz)),
                0x01 => Some(Observation::Frequency(Vfo::B, hz)),
                _ => None,
            }),
            (0x01 | 0x04, [code, rest @ ..]) => {
                self.decode_mode(*code, false, rest.first().copied())
            }
            (0x26, [selector, code, rest @ ..]) if *selector == self.mode_selector() => self
                .decode_mode(
                    *code,
                    rest.first().is_some_and(|d| *d != 0),
                    rest.get(1).copied(),
                ),
            // The mode of the band not selected, answered to the two-band read: not an error.
            (0x26, [_, _, ..]) if self.params.main_sub == CivMainSub::Full => return None,
            (0x0F, [byte]) => {
                let asked = self.asked_0f.take();
                let is_shift = matches!(*byte, 0x10..=0x13);
                match (asked, is_shift) {
                    // The byte answers the other read: this one is not readable now.
                    (Some(Field::Split), true) | (Some(Field::RepeaterShift), false) => {
                        return Some(Inbound::Nak);
                    }
                    (_, true) => Some(Observation::RepeaterShift(match *byte {
                        0x11 => RepeaterShift::Minus,
                        0x12 => RepeaterShift::Plus,
                        _ => RepeaterShift::Simplex,
                    })),
                    (_, false) => Some(Observation::Split(*byte != 0)),
                }
            }
            (0x0C, offset) => decode_repeater_offset(offset).map(Observation::RepeaterOffset),
            (0x1B, [0x00, tone @ ..]) => decode_tone_digits(tone).map(Observation::CtcssTone),
            (0x1B, [0x02, _polarity, code @ ..]) => {
                decode_tone_digits(code).map(Observation::DcsCode)
            }
            (0x16, [sub @ (0x42 | 0x43 | 0x4B), state]) => {
                return self.decode_tone_flag(*sub, *state)
            }
            (0x07, [0xD2, band]) => {
                self.band = if *band == 0 {
                    Receiver::Main
                } else {
                    Receiver::Sub
                };
                Some(Observation::Receiver(self.band))
            }
            (0x07, [0xC2, state]) => Some(Observation::DualWatch(*state != 0)),
            (0x21, [0x00, rest @ ..]) => decode_rit_offset(rest).map(Observation::RitOffset),
            (0x21, [0x01, state]) => Some(Observation::Rit(*state != 0)),
            (0x21, [0x02, state]) => Some(Observation::Xit(*state != 0)),
            (0x14, [sub, rest @ ..]) => sub_level(*sub).and_then(|level| {
                decode_bcd_meter(rest)
                    .filter(|value| *value <= MAX_LEVEL)
                    .and_then(|value| match level {
                        Level::KeyerSpeed => keyer_raw_to_wpm(value),
                        _ => Some(value),
                    })
                    .map(|value| Observation::Level(level, value))
            }),
            (0x11, [byte]) => decode_bcd_byte(*byte)
                .and_then(|db| {
                    attenuation::step_of(&self.desc, Level::Attenuator, db)
                        .ok()
                        .map(|_| db)
                })
                .map(|db| Observation::Level(Level::Attenuator, db)),
            (0x16, [0x22, state]) => {
                Some(Observation::Function(Function::NoiseBlanker, *state != 0))
            }
            (0x16, [0x40, state]) => {
                Some(Observation::Function(Function::NoiseReduction, *state != 0))
            }
            (0x16, [0x02, step]) => attenuation::value_of(&self.desc, Level::Preamp, *step)
                .map(|v| Observation::Level(Level::Preamp, v)),
            (0x16, [0x12, speed @ 1..=3]) => {
                Some(Observation::Level(Level::Agc, u16::from(*speed)))
            }
            (0x1A, [0x03, index]) => self.decode_filter(*index),
            (0x1A, [0x34, 0x00, code]) => self.decode_mode(*code, false, None),
            (0x19, [0x00, id]) => Some(Observation::ModelId(u16::from(*id))),
            (0x1C, [0x00, state]) => Some(Observation::Ptt(*state != 0)),
            (0x15, [0x01, state]) => Some(Observation::Squelch(*state != 0)),
            (0x15, [0x02, rest @ ..]) => decode_bcd_meter(rest)
                .filter(|value| *value <= MAX_METER)
                .map(Observation::Signal),
            (0x15, [0x11, rest @ ..]) => decode_bcd_meter(rest)
                .filter(|value| *value <= MAX_METER)
                .map(Observation::Power),
            (0x15, [sub, rest @ ..]) => sub_meter(*sub).and_then(|meter| {
                decode_bcd_meter(rest)
                    .filter(|value| *value <= MAX_METER)
                    .map(|value| Observation::Meter(meter, value))
            }),
            _ => None,
        };
        Some(match observation {
            Some(value) => Inbound::Observation(value),
            None => Inbound::Unrecognised(frame.to_bytes()),
        })
    }

    // [@ANCHOR: radioctl_civ_engine_decode_filter]
    /// The filter width for index byte `index`, by the mode last reported.
    fn decode_filter(&self, index: u8) -> Option<Observation> {
        let (high, low) = (index >> 4, index & 15);
        if high > 9 || low > 9 {
            return None;
        }
        let am = self.filter_table_is_am().ok()?;
        filter_index_to_hz(am, high * 10 + low)
            .map(|hz| Observation::FilterWidth(Hz(u64::from(hz))))
    }

    // [@ANCHOR: radioctl_civ_engine_decode_scope]
    /// A command 27 frame from the rig: a waveform frame goes to the assembler and comes out as
    /// a [`ScopeFrame`] when it completes a sweep; a setting's answer becomes its observation.
    fn decode_scope(&mut self, data: &[u8]) -> Option<Inbound> {
        let observation = match data {
            [civ_scope::SUB_WAVEFORM, rest @ ..] => {
                let assembler = self.scope.as_mut()?;
                return match civ_scope::parse_segment(rest) {
                    Some(segment) => {
                        let line = assembler.push(segment)?;
                        let amplitude_max = self.desc.scope.as_ref().map_or(0, |s| s.amplitude_max);
                        Some(Inbound::ScopeFrame(ScopeFrame {
                            seq: 0,
                            receiver: line.receiver,
                            axis: line.mode.into(),
                            low: line.low,
                            high: line.high,
                            out_of_range: line.out_of_range,
                            amplitude_max,
                            samples: line.samples,
                        }))
                    }
                    None => {
                        assembler.note_malformed();
                        None
                    }
                };
            }
            [civ_scope::SUB_OUTPUT, on] => Observation::ScopeOutput(*on != 0),
            [civ_scope::SUB_MODE, rx, code] => {
                Observation::ScopeAxis(*rx, ScopeMode::from_code(*code)?.into())
            }
            [civ_scope::SUB_SPAN, rx, bcd @ ..] if bcd.len() == 5 => {
                let half = decode_bcd_freq(bcd)?;
                Observation::ScopeSpan(*rx, Hz(half.0.saturating_mul(2)))
            }
            [civ_scope::SUB_REFERENCE, rx, bcd @ ..] => {
                Observation::ScopeReference(*rx, civ_scope::decode_reference(bcd)?)
            }
            _ => return None,
        };
        Some(Inbound::Observation(observation))
    }
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: radioctl_civ_frame]
    // Tests [@ANCHOR: radioctl_civ_parsed]
    // Tests [@ANCHOR: radioctl_civ_frame_parser]
    // Tests [@ANCHOR: radioctl_civ_civ_engine]
    use super::*;

    const T0: Duration = Duration::from_secs(1);

    fn engine() -> CivEngine {
        CivEngine::new(RigDescription::ic7300()).expect("engine")
    }

    // Tests [@ANCHOR: radioctl_civ_encode_bcd_freq]
    // Tests [@ANCHOR: radioctl_civ_decode_bcd_freq]
    #[test]
    fn bcd_frequency_matches_the_recorded_capture() {
        assert_eq!(
            encode_bcd_freq(Hz(14_074_000)),
            Some([0x00, 0x40, 0x07, 0x14, 0x00])
        );
        assert_eq!(
            decode_bcd_freq(&[0x00, 0x40, 0x07, 0x14, 0x00]),
            Some(Hz(14_074_000))
        );
        assert_eq!(encode_bcd_freq(Hz(10_000_000_000)), None);
        assert_eq!(decode_bcd_freq(&[0x0A]), None);
        assert_eq!(decode_bcd_freq(&[]), None);
        assert_eq!(decode_bcd_freq(&[0; 7]), None);
    }

    // Tests [@ANCHOR: radioctl_civ_encode_bcd_freq_len]
    // Tests [@ANCHOR: radioctl_civ_decode_bcd_freq]
    #[test]
    fn frequency_fields_of_four_five_and_six_bytes() {
        assert_eq!(
            encode_bcd_freq_len(Hz(7_074_000), 4),
            Some(vec![0x00, 0x40, 0x07, 0x07])
        );
        assert_eq!(encode_bcd_freq_len(Hz(100_000_000), 4), None);
        assert_eq!(
            encode_bcd_freq_len(Hz(10_368_100_000), 6),
            Some(vec![0x00, 0x00, 0x10, 0x68, 0x03, 0x01])
        );
        assert_eq!(
            decode_bcd_freq(&[0x00, 0x00, 0x10, 0x68, 0x03, 0x01]),
            Some(Hz(10_368_100_000))
        );
        assert_eq!(encode_bcd_freq_len(Hz(10_000_000_000), 5), None);
    }

    // Tests [@ANCHOR: radioctl_civ_decode_bcd_meter]
    // Tests [@ANCHOR: radioctl_civ_encode_bcd_meter]
    #[test]
    fn bcd_meter_round_trips() {
        assert_eq!(encode_bcd_meter(120), [0x01, 0x20]);
        assert_eq!(decode_bcd_meter(&[0x01, 0x20]), Some(120));
        assert_eq!(decode_bcd_meter(&[0x01]), None);
        assert_eq!(decode_bcd_meter(&[0x0F, 0x00]), None);
        assert_eq!(decode_bcd_meter(&[0, 0, 0]), None);
    }

    // Tests [@ANCHOR: radioctl_civ_frame_to_bytes]
    // Tests [@ANCHOR: radioctl_civ_parser_feed]
    // Tests [@ANCHOR: radioctl_civ_parser_drop_leading_junk]
    #[test]
    fn parser_splits_frames_across_feeds_and_reports_junk() {
        let mut parser = FrameParser::default();
        assert!(parser.feed(&[0xFE, 0xFE, 0xE0], T0).is_empty());
        let out = parser.feed(&[0x94, 0xFB, 0xFD], T0);
        let frame = Frame {
            to: 0xE0,
            from: 0x94,
            cmd: 0xFB,
            data: vec![],
        };
        assert_eq!(out, vec![Parsed::Frame(frame.clone())]);
        assert_eq!(frame.to_bytes(), vec![0xFE, 0xFE, 0xE0, 0x94, 0xFB, 0xFD]);
        let out = parser.feed(&[0x01, 0x02, 0xFE, 0xFE, 0xE0, 0x94, 0xFB, 0xFD], T0);
        assert_eq!(out.len(), 2);
        assert_eq!(out.first(), Some(&Parsed::Junk(vec![0x01, 0x02])));
    }

    // Tests [@ANCHOR: radioctl_civ_parser_feed]
    // Tests [@ANCHOR: radioctl_civ_frame_or_junk]
    #[test]
    fn parser_restarts_on_a_second_preamble_and_drops_stale_partials() {
        let mut parser = FrameParser::default();
        let out = parser.feed(&[0xFE, 0xFE, 0x01, 0xFE, 0xFE, 0xE0, 0x94, 0xFB, 0xFD], T0);
        assert_eq!(out.len(), 1);
        assert!(matches!(out.first(), Some(Parsed::Frame(f)) if f.to == 0xE0));
        assert!(parser.feed(&[0xFE, 0xFE, 0xE0], T0).is_empty());
        let later = T0 + PARTIAL_FRAME_TIMEOUT + Duration::from_millis(1);
        let out = parser.feed(&[0xFE, 0xFE, 0xE0, 0x94, 0xFA, 0xFD], later);
        assert_eq!(out.len(), 2);
        assert_eq!(out.first(), Some(&Parsed::Junk(vec![0xFE, 0xFE, 0xE0])));
    }

    // Tests [@ANCHOR: radioctl_civ_engine_new]
    #[test]
    fn engine_refuses_a_kenwood_description() {
        let err = CivEngine::new(RigDescription::ts2000()).expect_err("must refuse");
        assert_eq!(err.kind, ErrorKind::Unsupported);
    }

    // Tests [@ANCHOR: radioctl_civ_engine_encode]
    #[test]
    fn encode_produces_the_capture_bytes() {
        let mut engine = engine();
        let get = engine.encode(&Op::GetFrequency(Vfo::A)).expect("get");
        assert_eq!(get.bytes, vec![0xFE, 0xFE, 0x94, 0xE0, 0x03, 0xFD]);
        let set = engine
            .encode(&Op::SetFrequency(Vfo::A, Hz(14_074_000)))
            .expect("set");
        assert_eq!(
            set.bytes,
            vec![0xFE, 0xFE, 0x94, 0xE0, 0x05, 0x00, 0x40, 0x07, 0x14, 0x00, 0xFD]
        );
        assert_eq!(set.reply, ReplyKind::Ack);
        let ptt = engine.encode(&Op::SetPtt(false)).expect("ptt");
        assert_eq!(
            ptt.bytes,
            vec![0xFE, 0xFE, 0x94, 0xE0, 0x1C, 0x00, 0x00, 0xFD]
        );
        assert!(engine.encode(&Op::GetFrequency(Vfo::B)).is_err());
        assert!(engine.encode(&Op::SendCw(String::new())).is_err());
        assert_eq!(
            engine.encode(&Op::StopCw).expect("stop").bytes,
            vec![0xFE, 0xFE, 0x94, 0xE0, 0x17, 0xFF, 0xFD]
        );
        assert!(engine.encode(&Op::SetTransceive(true)).is_err());
    }

    // Tests [@ANCHOR: radioctl_civ_engine_feed]
    // Tests [@ANCHOR: radioctl_civ_engine_decode]
    #[test]
    fn feed_decodes_replies_skips_echo_and_ignores_other_stations() {
        let mut engine = engine();
        let echo = [0xFE, 0xFE, 0x94, 0xE0, 0x03, 0xFD];
        let reply = [
            0xFE, 0xFE, 0xE0, 0x94, 0x03, 0x00, 0x40, 0x07, 0x14, 0x00, 0xFD,
        ];
        let other = [
            0xFE, 0xFE, 0xE0, 0x70, 0x03, 0x00, 0x40, 0x07, 0x14, 0x00, 0xFD,
        ];
        let mut wire = Vec::new();
        wire.extend_from_slice(&echo);
        wire.extend_from_slice(&other);
        wire.extend_from_slice(&reply);
        assert_eq!(
            engine.feed(&wire, T0),
            vec![Inbound::Observation(Observation::Frequency(
                Vfo::A,
                Hz(14_074_000)
            ))]
        );
        let ng = [0xFE, 0xFE, 0xE0, 0x94, 0xFA, 0xFD];
        assert_eq!(engine.feed(&ng, T0), vec![Inbound::Nak]);
        let unsolicited = [0xFE, 0xFE, 0x00, 0x94, 0x01, 0x01, 0x01, 0xFD];
        assert_eq!(
            engine.feed(&unsolicited, T0),
            vec![Inbound::Observation(Observation::Mode(
                radioctl_core::units::Mode::Usb
            ))]
        );
        let strange = [0xFE, 0xFE, 0xE0, 0x94, 0x42, 0x01, 0xFD];
        assert!(matches!(
            engine.feed(&strange, T0).as_slice(),
            [Inbound::Unrecognised(_)]
        ));
    }

    fn shipped(id: &str) -> RigDescription {
        let path = format!("{}/../../rigs/{id}.toml", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(path).expect("rig file");
        radioctl_core::rigfile::parse(&text)
            .expect("loads")
            .description
    }

    fn reply(address: u8, cmd: u8, data: &[u8]) -> Vec<u8> {
        Frame {
            to: 0xE0,
            from: address,
            cmd,
            data: data.to_vec(),
        }
        .to_bytes()
    }

    // Tests [@ANCHOR: radioctl_civ_engine_decode]
    #[test]
    fn signal_and_power_replies_above_255_are_unrecognised() {
        let mut e = CivEngine::new(shipped("icom-ic-7300")).expect("engine");
        for sub in [0x02u8, 0x11] {
            let out = e.feed(&reply(0x94, 0x15, &[sub, 0x02, 0x56]), T0);
            assert!(
                matches!(out.as_slice(), [Inbound::Unrecognised(_)]),
                "0256 is above the 0 to 255 scale: {out:?}"
            );
        }
        let out = e.feed(&reply(0x94, 0x15, &[0x02, 0x02, 0x55]), T0);
        assert_eq!(out, vec![Inbound::Observation(Observation::Signal(255))]);
        let out = e.feed(&reply(0x94, 0x15, &[0x11, 0x02, 0x55]), T0);
        assert_eq!(out, vec![Inbound::Observation(Observation::Power(255))]);
    }

    // Tests [@ANCHOR: radioctl_civ_encode_rit_offset]
    // Tests [@ANCHOR: radioctl_civ_decode_rit_offset]
    #[test]
    fn rit_offset_is_two_bcd_bytes_and_a_sign() {
        assert_eq!(encode_rit_offset(150), Some([0x50, 0x01, 0x00]));
        assert_eq!(encode_rit_offset(-1200), Some([0x00, 0x12, 0x01]));
        assert_eq!(encode_rit_offset(9999), Some([0x99, 0x99, 0x00]));
        assert_eq!(encode_rit_offset(10_000), None);
        assert_eq!(decode_rit_offset(&[0x50, 0x01, 0x00]), Some(150));
        assert_eq!(decode_rit_offset(&[0x00, 0x12, 0x01]), Some(-1200));
        assert_eq!(decode_rit_offset(&[0x5A, 0x01, 0x00]), None);
        assert_eq!(decode_rit_offset(&[0x50, 0x01]), None);
    }

    // Tests [@ANCHOR: radioctl_civ_filter_index_to_hz]
    // Tests [@ANCHOR: radioctl_civ_filter_hz_to_index]
    #[test]
    fn filter_tables_match_the_two_ranges() {
        assert_eq!(filter_index_to_hz(false, 0), Some(50));
        assert_eq!(filter_index_to_hz(false, 9), Some(500));
        assert_eq!(filter_index_to_hz(false, 10), Some(600));
        assert_eq!(filter_index_to_hz(false, 40), Some(3600));
        assert_eq!(filter_index_to_hz(false, 41), None);
        assert_eq!(filter_index_to_hz(true, 0), Some(200));
        assert_eq!(filter_index_to_hz(true, 49), Some(10_000));
        assert_eq!(filter_index_to_hz(true, 50), None);
        assert_eq!(filter_hz_to_index(false, 2400), Some(28));
        assert_eq!(filter_hz_to_index(false, 575), None);
        assert_eq!(filter_hz_to_index(true, 6000), Some(29));
        for index in 0..=40u8 {
            let hz = filter_index_to_hz(false, index).expect("in table");
            assert_eq!(filter_hz_to_index(false, hz), Some(index));
        }
    }

    // Tests [@ANCHOR: radioctl_civ_engine_encode]
    // Tests [@ANCHOR: radioctl_civ_engine_decode]
    #[test]
    fn a_0f_reply_only_answers_the_read_that_was_asked() {
        let mut e = CivEngine::new(shipped("icom-ic-9700")).expect("engine");
        let seen = |e: &mut CivEngine, cmd: u8, data: &[u8]| e.feed(&reply(0xA2, cmd, data), T0);
        e.encode(&Op::GetSplit).expect("encodes");
        assert_eq!(seen(&mut e, 0x0F, &[0x11]), vec![Inbound::Nak]);
        e.encode(&Op::GetRepeaterShift).expect("encodes");
        assert_eq!(seen(&mut e, 0x0F, &[0x01]), vec![Inbound::Nak]);
        e.encode(&Op::GetRepeaterShift).expect("encodes");
        assert_eq!(
            seen(&mut e, 0x0F, &[0x12]),
            vec![Inbound::Observation(Observation::RepeaterShift(
                RepeaterShift::Plus
            ))]
        );
        e.encode(&Op::GetSplit).expect("encodes");
        assert_eq!(
            seen(&mut e, 0x0F, &[0x01]),
            vec![Inbound::Observation(Observation::Split(true))]
        );
    }

    // Tests [@ANCHOR: radioctl_civ_engine_encode_levels_and_filter]
    // Tests [@ANCHOR: radioctl_civ_engine_encode_rit_xit]
    // Tests [@ANCHOR: radioctl_civ_engine_encode_vfo_b_split]
    // Tests [@ANCHOR: radioctl_civ_engine_filter_table_is_am]
    // Tests [@ANCHOR: radioctl_civ_level_sub]
    #[test]
    fn the_extended_commands_encode_as_read_from_the_facts() {
        let mut e = CivEngine::new(shipped("icom-ic-7300")).expect("engine");
        let b = |e: &mut CivEngine, op: Op| e.encode(&op).expect("encodes").bytes;
        let head = [0xFE, 0xFE, 0x94, 0xE0];
        let with = |body: &[u8]| [&head[..], body, &[0xFD]].concat();
        assert_eq!(b(&mut e, Op::GetFrequency(Vfo::B)), with(&[0x25, 0x01]));
        assert_eq!(
            b(&mut e, Op::SetFrequency(Vfo::B, Hz(7_000_000))),
            with(&[0x25, 0x01, 0x00, 0x00, 0x00, 0x07, 0x00])
        );
        assert_eq!(b(&mut e, Op::GetSplit), with(&[0x0F]));
        assert_eq!(b(&mut e, Op::SetSplit(true)), with(&[0x0F, 0x01]));
        assert_eq!(b(&mut e, Op::SetXit(true)), with(&[0x21, 0x02, 0x01]));
        assert_eq!(b(&mut e, Op::GetRitOffset), with(&[0x21, 0x00]));
        assert_eq!(
            b(&mut e, Op::SetLevel(Level::MicGain, 255)),
            with(&[0x14, 0x0B, 0x02, 0x55])
        );
        assert_eq!(
            b(&mut e, Op::GetLevel(Level::MonitorLevel)),
            with(&[0x14, 0x15])
        );
        assert_eq!(b(&mut e, Op::GetModelId), with(&[0x19, 0x00]));
        assert!(e.encode(&Op::SetLevel(Level::AfGain, 256)).is_err());
        assert_eq!(
            b(&mut e, Op::GetLevel(Level::KeyerSpeed)),
            with(&[0x14, 0x0C])
        );
        assert!(e.encode(&Op::SetRitOffset(10_000)).is_err());
        assert!(e.encode(&Op::GetFilterWidth).is_err(), "mode unknown yet");
        assert!(e.encode(&Op::GetSwr).is_err(), "calibrated SWR is a gap");
    }

    // Tests [@ANCHOR: radioctl_civ_keyer_wpm_to_raw]
    // Tests [@ANCHOR: radioctl_civ_keyer_raw_to_wpm]
    // Tests [@ANCHOR: radioctl_civ_level_sub]
    // Tests [@ANCHOR: radioctl_civ_engine_encode_levels_and_filter]
    #[test]
    fn the_keyer_speed_is_words_per_minute_over_the_14_0c_scale() {
        assert_eq!(keyer_wpm_to_raw(6), Some(0));
        assert_eq!(keyer_wpm_to_raw(25), Some(114));
        assert_eq!(keyer_wpm_to_raw(48), Some(250));
        assert_eq!(keyer_wpm_to_raw(5), None);
        assert_eq!(keyer_wpm_to_raw(49), None);
        assert_eq!(keyer_raw_to_wpm(0), Some(6));
        assert_eq!(keyer_raw_to_wpm(250), Some(48));
        assert_eq!(keyer_raw_to_wpm(251), None);
        assert_eq!(
            keyer_raw_to_wpm(115),
            Some(26),
            "between two steps: the faster"
        );
        for wpm in KEYER_WPM_MIN..=KEYER_WPM_MAX {
            let raw = keyer_wpm_to_raw(wpm).expect("in range");
            assert_eq!(keyer_raw_to_wpm(raw), Some(wpm), "round trip of {wpm}");
        }
        let mut e = CivEngine::new(shipped("icom-ic-7300")).expect("engine");
        let sent = e
            .encode(&Op::SetLevel(Level::KeyerSpeed, 25))
            .expect("encodes")
            .bytes;
        let raw = keyer_wpm_to_raw(25).expect("in range");
        let [high, low] = encode_bcd_meter(raw);
        assert_eq!(
            sent,
            vec![0xFE, 0xFE, 0x94, 0xE0, 0x14, 0x0C, high, low, 0xFD]
        );
        assert!(e.encode(&Op::SetLevel(Level::KeyerSpeed, 5)).is_err());
        assert!(e.encode(&Op::SetLevel(Level::KeyerSpeed, 49)).is_err());
        let [high, low] = encode_bcd_meter(250);
        let heard = e.feed(&reply(0x94, 0x14, &[0x0C, high, low]), T0);
        assert_eq!(
            heard,
            vec![Inbound::Observation(Observation::Level(
                Level::KeyerSpeed,
                48
            ))]
        );
    }

    // Tests [@ANCHOR: radioctl_civ_meter_sub]
    // Tests [@ANCHOR: radioctl_civ_sub_meter]
    // Tests [@ANCHOR: radioctl_civ_engine_encode]
    // Tests [@ANCHOR: radioctl_civ_engine_decode]
    #[test]
    fn raw_meters_are_read_under_15_and_decoded_raw() {
        for (meter, sub) in [
            (Meter::Swr, 0x12),
            (Meter::Alc, 0x13),
            (Meter::Comp, 0x14),
            (Meter::Vd, 0x15),
            (Meter::Id, 0x16),
        ] {
            assert_eq!(meter_sub(meter), sub);
            assert_eq!(sub_meter(sub), Some(meter));
        }
        assert_eq!(sub_meter(0x02), None, "the S-meter is Observation::Signal");
        assert_eq!(
            sub_meter(0x11),
            None,
            "the power meter is Observation::Power"
        );
        let mut e = CivEngine::new(shipped("icom-ic-7300")).expect("engine");
        let request = e.encode(&Op::GetMeter(Meter::Swr)).expect("encodes");
        assert_eq!(
            request.bytes,
            vec![0xFE, 0xFE, 0x94, 0xE0, 0x15, 0x12, 0xFD]
        );
        assert_eq!(
            request.reply,
            ReplyKind::Observation(Field::Meter(Meter::Swr))
        );
        assert!(
            !Op::GetMeter(Meter::Alc).transmits(),
            "a read, gate or no gate"
        );
        assert_eq!(
            e.feed(&reply(0x94, 0x15, &[0x13, 0x01, 0x20]), T0),
            vec![Inbound::Observation(Observation::Meter(Meter::Alc, 120))]
        );
        assert_eq!(
            e.feed(&reply(0x94, 0x15, &[0x15, 0x00, 0x00]), T0),
            vec![Inbound::Observation(Observation::Meter(Meter::Vd, 0))]
        );
        for bad in [
            vec![0x12, 0x03, 0x00],
            vec![0x12, 0x1A, 0x00],
            vec![0x17, 0x00, 0x10],
        ] {
            assert!(
                matches!(
                    e.feed(&reply(0x94, 0x15, &bad), T0).as_slice(),
                    [Inbound::Unrecognised(_)]
                ),
                "{bad:?}"
            );
        }
        // A description without the capability refuses the read before the wire.
        let mut plain = CivEngine::new(RigDescription::ic7300()).expect("engine");
        assert!(plain.encode(&Op::GetMeter(Meter::Swr)).is_err());
    }

    // Tests [@ANCHOR: radioctl_civ_base_mode]
    // Tests [@ANCHOR: radioctl_civ_mode_with_data]
    // Tests [@ANCHOR: radioctl_civ_engine_has_data_modes]
    // Tests [@ANCHOR: radioctl_civ_engine_decode_mode]
    // Tests [@ANCHOR: radioctl_civ_engine_encode]
    // Tests [@ANCHOR: radioctl_civ_engine_decode]
    #[test]
    fn data_modes_go_through_command_26_with_the_data_flag() {
        assert_eq!(base_mode(Mode::Data), (Mode::Usb, true));
        assert_eq!(base_mode(Mode::DataR), (Mode::Lsb, true));
        assert_eq!(base_mode(Mode::Cw), (Mode::Cw, false));
        assert_eq!(mode_with_data(Mode::Usb, true), Some(Mode::Data));
        assert_eq!(mode_with_data(Mode::Lsb, true), Some(Mode::DataR));
        assert_eq!(mode_with_data(Mode::Am, true), None);
        assert_eq!(mode_with_data(Mode::Am, false), Some(Mode::Am));
        let mut e = CivEngine::new(shipped("icom-ic-7300")).expect("engine");
        let with = |body: &[u8]| [&[0xFE, 0xFE, 0x94, 0xE0][..], body, &[0xFD]].concat();
        let get = e.encode(&Op::GetMode).expect("get");
        assert_eq!(get.bytes, with(&[0x26, 0x00]));
        assert_eq!(get.reply, ReplyKind::Observation(Field::Mode));
        // Before any reply has named a filter the set sends filter 1.
        assert_eq!(
            e.encode(&Op::SetMode(Mode::Data)).expect("set").bytes,
            with(&[0x26, 0x00, 0x01, 0x01, 0x01])
        );
        assert_eq!(
            e.encode(&Op::SetMode(Mode::DataR)).expect("set").bytes,
            with(&[0x26, 0x00, 0x00, 0x01, 0x01])
        );
        assert_eq!(
            e.encode(&Op::SetMode(Mode::Cw)).expect("set").bytes,
            with(&[0x26, 0x00, 0x03, 0x00, 0x01])
        );
        // The DATA byte decides between the sideband and its data mode; the filter is kept.
        assert_eq!(
            e.feed(&reply(0x94, 0x26, &[0x00, 0x01, 0x01, 0x02]), T0),
            vec![Inbound::Observation(Observation::Mode(Mode::Data))]
        );
        assert_eq!(
            e.encode(&Op::SetMode(Mode::Usb)).expect("set").bytes,
            with(&[0x26, 0x00, 0x01, 0x00, 0x02]),
            "the filter number last read is resent"
        );
        assert_eq!(
            e.feed(&reply(0x94, 0x26, &[0x00, 0x00, 0x01, 0x03]), T0),
            vec![Inbound::Observation(Observation::Mode(Mode::DataR))]
        );
        assert_eq!(
            e.feed(&reply(0x94, 0x26, &[0x00, 0x01, 0x00, 0x03]), T0),
            vec![Inbound::Observation(Observation::Mode(Mode::Usb))]
        );
        assert_eq!(
            e.feed(&reply(0x94, 0x04, &[0x01, 0x01]), T0),
            vec![Inbound::Observation(Observation::Mode(Mode::Usb))],
            "04 has no flag: the sideband"
        );
        assert!(
            matches!(
                e.feed(&reply(0x94, 0x26, &[0x00, 0x02, 0x01, 0x01]), T0)
                    .as_slice(),
                [Inbound::Unrecognised(_)]
            ),
            "AM-D is not in the vocabulary"
        );
        // The filter width after a data-mode set uses the SSB table.
        assert!(e.encode(&Op::SetMode(Mode::Data)).is_ok());
        assert_eq!(
            e.encode(&Op::SetFilterWidth(Hz(2400)))
                .expect("width")
                .bytes,
            with(&[0x1A, 0x03, 0x28])
        );
        // A model without data modes keeps 04 and 06.
        let mut g90 = CivEngine::new(shipped("xiegu-g90")).expect("engine");
        assert_eq!(
            g90.encode(&Op::GetMode).expect("get").bytes,
            vec![0xFE, 0xFE, 0xA4, 0xE0, 0x04, 0xFD]
        );
        assert_eq!(
            g90.encode(&Op::SetMode(Mode::Cw)).expect("set").bytes,
            vec![0xFE, 0xFE, 0xA4, 0xE0, 0x06, 0x03, 0xFD]
        );
        assert!(g90.encode(&Op::SetMode(Mode::Data)).is_err());
    }

    // Tests [@ANCHOR: radioctl_civ_engine_decode]
    // Tests [@ANCHOR: radioctl_civ_engine_decode_filter]
    // Tests [@ANCHOR: radioctl_civ_engine_feed]
    #[test]
    fn the_filter_index_is_read_by_the_mode_last_reported() {
        let mut e = CivEngine::new(shipped("icom-ic-7300")).expect("engine");
        let usb = reply(0x94, 0x04, &[0x01, 0x01]);
        e.feed(&usb, T0);
        let ssb = reply(0x94, 0x1A, &[0x03, 0x28]);
        assert_eq!(
            e.feed(&ssb, T0),
            vec![Inbound::Observation(Observation::FilterWidth(Hz(2400)))]
        );
        let set = e.encode(&Op::SetFilterWidth(Hz(2400))).expect("set");
        assert_eq!(
            set.bytes,
            vec![0xFE, 0xFE, 0x94, 0xE0, 0x1A, 0x03, 0x28, 0xFD]
        );
        assert!(e.encode(&Op::SetFilterWidth(Hz(2450))).is_err());
        e.feed(&reply(0x94, 0x04, &[0x02, 0x01]), T0);
        assert_eq!(
            e.feed(&reply(0x94, 0x1A, &[0x03, 0x29]), T0),
            vec![Inbound::Observation(Observation::FilterWidth(Hz(6000)))]
        );
        e.feed(&reply(0x94, 0x04, &[0x05, 0x01]), T0);
        assert!(e.encode(&Op::GetFilterWidth).is_err(), "FM has none");
        assert!(matches!(
            e.feed(&reply(0x94, 0x1A, &[0x03, 0x29]), T0).as_slice(),
            [Inbound::Unrecognised(_)]
        ));
        assert!(matches!(
            e.feed(&reply(0x94, 0x1A, &[0x03, 0x7F]), T0).as_slice(),
            [Inbound::Unrecognised(_)]
        ));
    }

    // Tests [@ANCHOR: radioctl_civ_engine_encode]
    // Tests [@ANCHOR: radioctl_civ_engine_filter_table_is_am]
    #[test]
    fn a_width_sent_right_after_a_mode_change_uses_the_new_modes_table() {
        let mut e = CivEngine::new(shipped("icom-ic-7300")).expect("engine");
        e.feed(&reply(0x94, 0x04, &[0x01, 0x01]), T0); // the rig reports USB
        let bytes = |e: &mut CivEngine, op: Op| e.encode(&op).map(|r| r.bytes);
        let with = |body: &[u8]| [&[0xFE, 0xFE, 0x94, 0xE0][..], body, &[0xFD]].concat();
        // USB to AM, then 6000 Hz at once: index 29 of the AM table (200 Hz steps), not an
        // SSB width (the SSB table ends at 3600 Hz).
        assert!(bytes(&mut e, Op::SetMode(Mode::Am)).is_ok());
        assert_eq!(
            bytes(&mut e, Op::SetFilterWidth(Hz(6000))).expect("AM width"),
            with(&[0x1A, 0x03, 0x29])
        );
        // AM back to USB: 2400 Hz is index 28 of the SSB table, not AM index 11.
        assert!(bytes(&mut e, Op::SetMode(Mode::Usb)).is_ok());
        assert_eq!(
            bytes(&mut e, Op::SetFilterWidth(Hz(2400))).expect("SSB width"),
            with(&[0x1A, 0x03, 0x28])
        );
        // FM has no filter width; the way out of FM must not stay refused until a poll.
        assert!(bytes(&mut e, Op::SetMode(Mode::Fm)).is_ok());
        assert!(bytes(&mut e, Op::SetFilterWidth(Hz(500))).is_err());
        assert!(bytes(&mut e, Op::SetMode(Mode::Cw)).is_ok());
        assert_eq!(
            bytes(&mut e, Op::SetFilterWidth(Hz(500))).expect("CW width"),
            with(&[0x1A, 0x03, 0x09])
        );
        // A mode the description lacks is refused and leaves the known mode alone.
        assert!(bytes(&mut e, Op::SetMode(Mode::Wfm)).is_err());
        assert_eq!(
            bytes(&mut e, Op::SetFilterWidth(Hz(500))).expect("still CW"),
            with(&[0x1A, 0x03, 0x09])
        );
    }

    // Tests [@ANCHOR: radioctl_civ_engine_decode]
    #[test]
    fn the_extended_replies_decode() {
        let mut e = CivEngine::new(shipped("icom-ic-9700")).expect("engine");
        let seen = |e: &mut CivEngine, cmd: u8, data: &[u8]| e.feed(&reply(0xA2, cmd, data), T0);
        assert_eq!(
            seen(&mut e, 0x25, &[0x01, 0x00, 0x40, 0x17, 0x44, 0x01]),
            vec![Inbound::Observation(Observation::Frequency(
                Vfo::B,
                Hz(144_174_000)
            ))]
        );
        assert_eq!(
            seen(&mut e, 0x25, &[0x00, 0x00, 0x40, 0x17, 0x44, 0x01]),
            vec![Inbound::Observation(Observation::Frequency(
                Vfo::A,
                Hz(144_174_000)
            ))]
        );
        assert_eq!(
            seen(&mut e, 0x0F, &[0x01]),
            vec![Inbound::Observation(Observation::Split(true))]
        );
        assert_eq!(
            seen(&mut e, 0x21, &[0x00, 0x00, 0x12, 0x01]),
            vec![Inbound::Observation(Observation::RitOffset(-1200))]
        );
        assert_eq!(
            seen(&mut e, 0x21, &[0x01, 0x01]),
            vec![Inbound::Observation(Observation::Rit(true))]
        );
        assert_eq!(
            seen(&mut e, 0x21, &[0x02, 0x00]),
            vec![Inbound::Observation(Observation::Xit(false))]
        );
        assert_eq!(
            seen(&mut e, 0x14, &[0x0A, 0x01, 0x28]),
            vec![Inbound::Observation(Observation::Level(
                Level::RfPower,
                128
            ))]
        );
        assert_eq!(
            seen(&mut e, 0x19, &[0x00, 0xA2]),
            vec![Inbound::Observation(Observation::ModelId(0xA2))]
        );
        for bad in [
            (0x14u8, vec![0x01, 0x03, 0x00]),
            (0x14, vec![0x77, 0x00, 0x10]),
            (0x25, vec![0x07, 0x00]),
        ] {
            assert!(matches!(
                seen(&mut e, bad.0, &bad.1).as_slice(),
                [Inbound::Unrecognised(_)]
            ));
        }
    }

    // Tests [@ANCHOR: radioctl_civ_engine_scope_request]
    // Tests [@ANCHOR: radioctl_civ_engine_scope_request_for]
    // Tests [@ANCHOR: radioctl_civ_engine_scope_dropped]
    // Tests [@ANCHOR: radioctl_civ_engine_decode_scope]
    #[test]
    fn scope_frames_become_lines_and_never_surface_as_unrecognised() {
        use crate::civ_scope::{ScopeCommand, ScopeMode};
        use crate::virtual_rig::VirtualRig;
        let desc = shipped("icom-ic-7610");
        let mut e = CivEngine::new(desc.clone()).expect("engine");
        let mut rig = VirtualRig::from_description(&desc).expect("rig");
        let on = e
            .scope_request(ScopeCommand::SetOutput(true))
            .expect("request");
        assert_eq!(on.reply, ReplyKind::Ack);
        assert_eq!(
            on.bytes,
            vec![0xFE, 0xFE, 0x98, 0xE0, 0x27, 0x11, 0x01, 0xFD]
        );
        assert_eq!(rig.feed(&on.bytes, T0), reply(0x98, OK, &[]));
        let query = e.scope_request(ScopeCommand::GetMode(1)).expect("query");
        assert_eq!(query.reply, ReplyKind::None);
        let sweep = rig.scope_sweep();
        let seen = e.feed(&sweep, T0);
        let [Inbound::ScopeFrame(frame)] = seen.as_slice() else {
            panic!("one scope frame and nothing unrecognised, got {seen:?}");
        };
        assert_eq!(frame.samples.len(), 689);
        assert_eq!(ScopeMode::from(frame.axis), ScopeMode::Center);
        assert!(
            e.feed(&sweep, T0).len() == 1,
            "the next sweep is another frame"
        );
        let mut broken = sweep.clone();
        let cut = broken.len() / 2;
        broken.drain(..cut);
        assert!(
            !e.feed(&broken, T0)
                .iter()
                .any(|i| matches!(i, Inbound::ScopeFrame(_))),
            "half a sweep is never delivered"
        );
        e.feed(&reply(0x98, 0x27, &[0x00, 0x05]), T0);
        assert!(e.scope_dropped() >= 1);
        assert!(e.scope_request(ScopeCommand::GetSpan(2)).is_err());
        let plain = CivEngine::new(RigDescription::ic7300()).expect("engine");
        assert!(plain.scope_request(ScopeCommand::GetDisplay).is_err());
    }

    // Tests [@ANCHOR: radioctl_civ_engine_decode]
    // Tests [@ANCHOR: radioctl_civ_engine_encode]
    #[test]
    fn a_ptt_echo_acknowledges_a_ptt_set_but_not_a_ptt_read() {
        let mut e = CivEngine::new(shipped("xiegu-g90")).expect("engine");
        e.encode(&Op::SetPtt(false)).expect("set");
        assert_eq!(
            e.feed(&reply(0xA4, 0x1C, &[0x00, 0x00]), T0),
            vec![Inbound::Ack],
            "the Xiegu echo of the set"
        );
        assert_eq!(
            e.feed(&reply(0xA4, 0x1C, &[0x00, 0x00]), T0),
            vec![Inbound::Observation(Observation::Ptt(false))],
            "the quirk is for one reply only"
        );
        e.encode(&Op::SetPtt(true)).expect("set");
        assert_eq!(e.feed(&reply(0xA4, OK, &[]), T0), vec![Inbound::Ack]);
        e.encode(&Op::GetPtt).expect("get");
        assert_eq!(
            e.feed(&reply(0xA4, 0x1C, &[0x00, 0x01]), T0),
            vec![Inbound::Observation(Observation::Ptt(true))]
        );
    }

    // Tests [@ANCHOR: radioctl_civ_engine_decode]
    // Tests [@ANCHOR: radioctl_civ_engine_encode]
    /// A PTT set whose reply is lost leaves the echo awaited; a `1C 00` frame that then arrives
    /// saying the OTHER state (a late answer to an abandoned read, a report of the rig) is not the
    /// echo of the set: it is the rig's state, and it never acknowledges an unkey the rig did not take.
    #[test]
    fn a_ptt_frame_of_the_other_state_after_a_lost_reply_is_a_report_not_the_ack() {
        let mut e = CivEngine::new(shipped("xiegu-g90")).expect("engine");
        e.encode(&Op::SetPtt(false)).expect("unkey");
        // The unkey's reply is lost; the rig then says it is keyed.
        assert_eq!(
            e.feed(&reply(0xA4, 0x1C, &[0x00, 0x01]), T0),
            vec![Inbound::Observation(Observation::Ptt(true))],
            "a frame saying keyed acknowledged the unkey and its state was dropped"
        );
        e.encode(&Op::SetPtt(true)).expect("key");
        assert_eq!(
            e.feed(&reply(0xA4, 0x1C, &[0x00, 0x00]), T0),
            vec![Inbound::Observation(Observation::Ptt(false))],
            "a frame saying unkeyed acknowledged the key-on and its state was dropped"
        );
    }

    // Tests [@ANCHOR: radioctl_civ_engine_decode]
    // Tests [@ANCHOR: radioctl_civ_engine_encode]
    #[test]
    fn the_late_answer_of_an_abandoned_ptt_read_is_not_the_ack_of_the_unkey_after_it() {
        let mut e = CivEngine::new(RigDescription::ic7300()).expect("engine");
        e.encode(&Op::GetPtt).expect("read");
        e.encode(&Op::SetPtt(false)).expect("unkey");
        assert_eq!(
            e.feed(&reply(0x94, 0x1C, &[0x00, 0x00]), T0),
            vec![Inbound::Observation(Observation::Ptt(false))],
            "the read's answer"
        );
        assert_eq!(e.feed(&reply(0x94, OK, &[]), T0), vec![Inbound::Ack]);
    }

    // Tests [@ANCHOR: radioctl_civ_engine_decode]
    #[test]
    fn an_unsolicited_frame_before_the_ptt_echo_does_not_cancel_the_ack() {
        let mut e = CivEngine::new(shipped("xiegu-g90")).expect("engine");
        e.encode(&Op::SetPtt(true)).expect("set");
        let freq = encode_bcd_freq(Hz(14_074_000)).expect("bcd");
        let unsolicited = e.feed(&reply(0xA4, 0x00, &freq), T0);
        assert!(!unsolicited.contains(&Inbound::Ack));
        assert_eq!(
            e.feed(&reply(0xA4, 0x1C, &[0x00, 0x01]), T0),
            vec![Inbound::Ack],
            "the echo still acknowledges the set"
        );
    }
}
