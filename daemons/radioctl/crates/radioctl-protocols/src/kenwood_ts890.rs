// SPDX-License-Identifier: AGPL-3.0-or-later
//! The Kenwood TS-890S dialect: ASCII commands ended by `;`, like the TS-2000 and TS-590 family, but
//! a different command set. Sans-IO engine.
//!
//! **Source.** Kenwood "TS-890S PC CONTROL COMMAND Reference Guide", January/30/2019 (file
//! `ts890_pc_command_en_rev1.pdf`, sha256 e106050c990747234bc9bf6d5b5ca7619ebebdb0ce6f36fe3009a1304e37ea77),
//! whose only terms are a disclaimer that Kenwood "does not support nor warrant" it. Nothing here comes
//! from Hamlib source.
//!
//! Differences from the classic family (`kenwood.rs`) that this engine implements:
//!
//! * There is **no `IF`**. Split is `TB` (guide p. 64), the receive and transmit VFOs `FR` and `FT`
//!   (p. 34 and 35), RIT and XIT `RT` and `XT` (p. 59 and 70), and the RIT/XIT offset is read with
//!   `RF` (p. 58: a direction digit and four digits of hertz) and set the classic way with `RC`,
//!   `RU` and `RD` (p. 57). The transmit state cannot be read at all (`TX` has no read form, p. 67),
//!   so a TS-890S description has no `read-ptt`.
//! * The mode is `OM` (p. 52): `OM0;` reads the mode of the left frequency display and `OM0<m>;`
//!   sets it, `<m>` being 1 LSB, 2 USB, 3 CW, 4 FM, 5 AM, 6 FSK, 7 CW-R, 9 FSK-R, A PSK, B PSK-R, C LSB-D,
//!   D USB-D, E FM-D, F AM-D. There is no `MD`.
//! * Levels have no receiver digit: `AGnnn;` (p. 4), `RGnnn;`, `MGnnn;`, `KSnnn;` (4 to 60), `PCnnn;`;
//!   the meter is `SM;` answering `SMnnnn;` (p. 62). `RA` and `PA` take one digit (p. 57, 52).
//! * `ID;` answers `ID024;` (p. 36).
//!
//! **Bandscope** (guide "BS0".."BSO", "DD0", "DD2"/"DD3", "##DD2"/"##DD3"; read from the August 2018
//! edition, `ts890_pc_command_e.pdf`, sha256 47aaa103...): with the `scope` capability the core scope
//! operations map to `BS3` (axis: 0 center, 1 fixed, 2 auto scroll, read as [`ScopeAxis::ScrollFixed`]),
//! `BS4` (span, full width: 5, 10, 25, 50, 100, 200, 500 kHz), `BSC` (reference level, 000 is -20 dB,
//! 0.5 dB a step) and `DD0` (waveform output: 0 off, and our choice `2`, LAN medium cycle, on) and `DD1` (filter-scope output, which `##DD3` needs: 0 off, `1` LAN on; switched on and off with `DD0`). The LAN
//! sends the bandscope as `##DD2` + 640 two-digit hexadecimal samples (00 strongest to 8C weakest) +
//! `;`; the engine flips them to the core's "0 is the bottom" and publishes a [`ScopeFrame`] for the
//! main receiver. The frame carries no frequency: the engine keeps the last `FA`/`FB`, `FR`, `BS3`
//! and `BS4` it saw (turning output on reads them first) and gives the axis only in center mode; in
//! fixed or auto-scroll mode, or before those are known, the sweep is counted
//! ([`Ts890Engine::scope_frames_dropped`]) and not published. The guide sends nothing unless the
//! rig's auto information is on (`transceive`). `##DD3` (the filter scope, 213 samples 00 to 32) is
//! published as a [`FilterScopeFrame`] (00 strongest, flipped like the bandscope's). `BS0`, `BS1`, `BS5`
//! and `BS6` to `BS9` are [`ScopeSetting`]s (the guide's digit is the choice code). `BSM` stores the
//! edges of fixed-mode range 1 to 3 (`Op::SetScopeEdges`, 8-digit hertz); its read form, whose
//! `BSM0` answer is the edges now in use, is consumed by the engine to place fixed-mode sweeps
//! (auto scroll moves its edges: those sweeps are placed from the last `BSM0` read, flagged
//! `out_of_range` once the receive frequency is outside it, and the engine reads `BSM` again after
//! every frequency it sets while scrolling; the guide does not say the rig pushes the new edges, so
//! a dial turn on the rig leaves the placement stale until the next read). `BSA`, `BSB`, `BSO` and
//! the audio scope and oscilloscope commands `BSG` to `BSK`, `BSN` are [`ScopeSetting`]s, `BSL` (the
//! overflow state) is one that can only be read, and `BSD` (waterfall clear) and `BSE` (marker
//! shift or centre) are [`ScopeAction`]s. With `BSO` (expand) on the sweep covers a wider range than
//! the display; the guide gives that range only for a span of 100 kHz (300 kHz) and 200 kHz
//! (400 kHz), centred, so a sweep in any other expanded case, in scroll mode, or while the expand
//! state is unknown is counted and dropped.
//!
//! Not implemented: CW text, memories, the LAN session beyond the two login frames in [`lan_connect_request`] and
//! [`lan_login`] (the session that sends them, with the owner's account, and keeps the line alive is
//! [`crate::kenwood_ts890_lan::Ts890LanFraming`]), and any of the many menu commands. Never run against a radio.

use std::time::Duration;

use radioctl_core::description::{Family, KenwoodDialect, RigDescription};
use radioctl_core::engine::{Inbound, ProtocolEngine, ReplyKind, Request, Stage};
use radioctl_core::error::{ErrorKind, RigError};
use radioctl_core::op::{Field, Observation, Op};
use radioctl_core::scope::{FilterScopeFrame, ScopeAction, ScopeAxis, ScopeFrame, ScopeSetting};
use radioctl_core::units::{Hz, Level, ToneMode, Vfo};

use crate::attenuation;
use crate::kenwood::{parse_digits, Token, Tokenizer};

/// Largest frequency the 11-digit field holds.
const MAX_HZ: u64 = 99_999_999_999;
/// Largest RIT/XIT offset, in hertz (`RF` carries four digits).
const MAX_OFFSET_HZ: u16 = 9_999;

// [@ANCHOR: radioctl_ts890_tone_number]
/// The tone number `TN` takes for a tone in tenths of a hertz (the TS-890S chart: 00 is 67.0 Hz,
/// 49 is 254.1 Hz, 50 is 1750 Hz), or `None` when the chart has no such tone. `CN` takes 00 to 49.
pub(crate) fn tone_number(tenths: u16) -> Option<usize> {
    TS890_TONES.iter().position(|t| *t == tenths)
}

// [@ANCHOR: radioctl_ts890_tone_value]
/// The tone in tenths of a hertz behind a TS-890S tone number, or `None` past number 50.
pub(crate) fn tone_value(number: usize) -> Option<u16> {
    TS890_TONES.get(number).copied()
}

/// The TS-890S tone chart (its PC command reference, `TN` and `CN`) in tenths of a hertz by tone
/// number.
const TS890_TONES: [u16; 51] = [
    670, 693, 719, 744, 770, 797, 825, 854, 885, 915, 948, 974, 1000, 1035, 1072, 1109, 1148, 1188,
    1230, 1273, 1318, 1365, 1413, 1462, 1514, 1567, 1598, 1622, 1655, 1679, 1713, 1738, 1773, 1799,
    1835, 1862, 1899, 1928, 1966, 1995, 2035, 2065, 2107, 2181, 2257, 2291, 2336, 2418, 2503, 2541,
    17500,
];

/// The highest tone number `CN` (the CTCSS squelch tone) takes.
const CN_MAX: usize = 49;

/// The bandscope span choices of `BS4` in hertz, indexed by the guide's code 0 to 6.
const SCOPE_SPANS_HZ: [u64; 7] = [5_000, 10_000, 25_000, 50_000, 100_000, 200_000, 500_000];
/// Spectrum samples in one `##DD2` frame.
const SCOPE_SAMPLES: usize = 640;
/// Samples in one `##DD3` frame.
const FILTER_SCOPE_SAMPLES: usize = 213;
/// The weakest bandscope sample (-100 dB); 00 is the strongest.
pub const SCOPE_SAMPLE_MAX: u8 = 0x8C;
/// The weakest filter-scope sample (-50 dB).
const FILTER_SCOPE_SAMPLE_MAX: u8 = 0x32;
/// The longest command or frame the engine buffers (`##DD2` is 1286 bytes).
const MAX_FRAME: usize = 2048;
/// Eight digits of hertz hold a `BSM` edge.
const MAX_EDGE_HZ: u64 = 99_999_999;
/// The `DD0` value the engine sets to turn the waveform output on: LAN, medium cycle (our choice).
const SCOPE_OUTPUT_ON: u8 = 2;
/// The `DD1` value the engine sets to turn the filter-scope output on: LAN (the guide's only LAN
/// choice, p. 17); `##DD3` is sent only with it.
const FILTER_SCOPE_OUTPUT_ON: u8 = 1;
/// `DD0` for a serial link: output to COM/USB with AI linked (guide p. 17), so `DD2` splits follow
/// the AI the engine already turns on. `DD0` 5 (`DD4`, AI not linked) is not used: the guide says the
/// connector then cannot use AI, which the engine needs.
const SCOPE_OUTPUT_SERIAL: u8 = 4;
/// `DD1` for a serial link: output to COM/USB (guide p. 17).
const FILTER_SCOPE_OUTPUT_SERIAL: u8 = 2;
/// Serial `DD2` frames per sweep (split 00 to 31), each 20 samples, so 640 in all.
const DD2_SPLITS: u8 = 32;
/// Serial `DD3` frames per sweep (split 00 to 11), 19 samples each except the last, whose first
/// four samples (digits 1 to 8) are the right edge: 213 in all.
const DD3_SPLITS: u8 = 12;
/// Digits in a serial `DD2` split and a `DD3` split.
const DD2_SPLIT_DIGITS: usize = 40;
const DD3_SPLIT_DIGITS: usize = 38;
/// Digits of the last `DD3` split that carry samples.
const DD3_LAST_DIGITS: usize = 8;

/// A serial scope sweep arriving in splits: the digits so far and the split expected next.
// [@ANCHOR: radioctl_kenwood_ts890_splits]
#[derive(Debug, Default)]
struct Splits {
    next: u8,
    digits: String,
    /// A split of this sweep was bad and counted; the rest of the sweep is skipped without counting.
    broken: bool,
}

impl Splits {
    // [@ANCHOR: radioctl_ts890_splits_push]
    /// Adds split `index` (`payload` is its digits). `Err` (once per sweep) when the split is out of
    /// order or its payload is the wrong size (the sweep so far is discarded); `Ok(Some(digits))`
    /// when `index` is the last split, with the whole sweep; `Ok(None)` while more are due or the
    /// rest of a broken sweep is being skipped.
    fn push(
        &mut self,
        index: u8,
        payload: &str,
        splits: u8,
        split_digits: usize,
        last_digits: usize,
    ) -> Result<Option<String>, ()> {
        if index == 0 {
            self.next = 0;
            self.digits.clear();
            self.broken = false;
        }
        if self.broken {
            return Ok(None);
        }
        let last = index + 1 == splits;
        let want = if last { last_digits } else { split_digits };
        if index != self.next || !payload.is_ascii() || payload.len() != split_digits {
            self.digits.clear();
            self.broken = true;
            return Err(());
        }
        self.digits.push_str(&payload[..want]);
        self.next = index + 1;
        if last {
            self.next = 0;
            return Ok(Some(std::mem::take(&mut self.digits)));
        }
        Ok(None)
    }
}

/// How a level is written: the command and the guide's range.
// [@ANCHOR: radioctl_kenwood_ts890_level_wire]
struct LevelWire {
    name: &'static str,
    min: u16,
    max: u16,
}

// [@ANCHOR: radioctl_ts890_level_wire]
/// The wire form of a level, or `None` where the guide has no such level command here.
fn level_wire(level: Level) -> Option<LevelWire> {
    let (name, min, max) = match level {
        Level::AfGain => ("AG", 0, 255),
        Level::RfGain => ("RG", 0, 255),
        Level::MicGain => ("MG", 0, 100),
        Level::KeyerSpeed => ("KS", 4, 60),
        Level::RfPower => ("PC", 5, 100),
        Level::MonitorLevel
        | Level::Attenuator
        | Level::Preamp
        | Level::Dither
        | Level::Preselector
        | Level::Antenna
        | Level::Squelch
        | Level::Agc => return None,
    };
    Some(LevelWire { name, min, max })
}

// [@ANCHOR: radioctl_ts890_lan_connect_request]
/// The first LAN frame: `##CN;` asks the radio for a connection (guide p. 71); it answers `##CN1;`
/// (authorised) or `##CN0;` (denied).
pub fn lan_connect_request() -> Vec<u8> {
    b"##CN;".to_vec()
}

// [@ANCHOR: radioctl_ts890_lan_login]
/// The second LAN frame, `##ID<type><len><len><account><password>;` (guide p. 72): `administrator`
/// picks account type 0 (administrator) or 1 (user); each length is two digits, 1 to 32.
///
/// # Errors
///
/// `Unsupported` for an empty or over-long account or password, or one that holds a `;` or a
/// non-ASCII byte (the frame could not be told apart from its terminator).
pub fn lan_login(administrator: bool, account: &str, password: &str) -> Result<Vec<u8>, RigError> {
    let fits = |s: &str| {
        (1..=32).contains(&s.len()) && s.bytes().all(|b| (0x20..0x7F).contains(&b) && b != b';')
    };
    if !fits(account) || !fits(password) {
        return Err(RigError::new(
            ErrorKind::Unsupported,
            "LAN account and password are 1 to 32 printable ASCII characters without ';'",
        ));
    }
    Ok(format!(
        "##ID{}{:02}{:02}{account}{password};",
        u8::from(!administrator),
        account.len(),
        password.len()
    )
    .into_bytes())
}

// [@ANCHOR: radioctl_ts890_lan_reply]
/// What a LAN answer says: `Some(true)` for `##CN1;` and `##ID1;` (authorised), `Some(false)` for
/// `##CN0;` and `##ID0;`, `None` for anything else.
pub fn lan_reply(text: &str) -> Option<bool> {
    match text.trim_end_matches(';') {
        "##CN1" | "##ID1" => Some(true),
        "##CN0" | "##ID0" => Some(false),
        _ => None,
    }
}

/// The TS-890S client engine for one rig.
// [@ANCHOR: radioctl_kenwood_ts890_ts890_engine]
#[derive(Debug)]
pub struct Ts890Engine {
    desc: RigDescription,
    tokenizer: Tokenizer,
    /// `AI2;` was sent and the rig loses it with the LAN or serial session; sent again by
    /// [`ProtocolEngine::link_restored`]. (The LAN login itself is the framing's, repeated by
    /// `net::open_link` on every reconnect, not the engine's.)
    transceive: bool,
    /// The scope output was asked for; sent again after the link is restored.
    scope_output: bool,
    /// What the frame edges are computed from.
    scope: ScopeContext,
    /// Serial `DD2` and `DD3` sweeps being assembled.
    dd2: Splits,
    dd3: Splits,
}

/// What a `##DD2` frame (which has no frequency) is placed with.
// [@ANCHOR: radioctl_kenwood_ts890_scope_context]
#[derive(Debug, Default)]
struct ScopeContext {
    freq_a: Option<Hz>,
    freq_b: Option<Hz>,
    rx_vfo: Option<Vfo>,
    axis: Option<ScopeAxis>,
    span: Option<Hz>,
    /// The lower and upper edge of the fixed range in use, from the last `BSM` read.
    edges: Option<(Hz, Hz)>,
    /// `BSO` (expanded analysis range) as last read or set.
    expand: Option<bool>,
    dropped: u64,
}

impl Ts890Engine {
    // [@ANCHOR: radioctl_ts890_engine_new]
    /// Builds an engine from a Kenwood-family description whose dialect is `ts890`.
    ///
    /// # Errors
    ///
    /// `Unsupported` for any other description.
    pub fn new(desc: RigDescription) -> Result<Ts890Engine, RigError> {
        let is_ts890 = desc.family == Family::KenwoodAscii
            && desc
                .kenwood
                .as_ref()
                .is_some_and(|k| k.dialect == KenwoodDialect::Ts890);
        if !is_ts890 {
            return Err(RigError::new(
                ErrorKind::Unsupported,
                "not a TS-890S description",
            ));
        }
        Ok(Ts890Engine {
            desc,
            tokenizer: Tokenizer::with_max_pending(MAX_FRAME),
            transceive: false,
            scope_output: false,
            scope: ScopeContext::default(),
            dd2: Splits::default(),
            dd3: Splits::default(),
        })
    }

    // [@ANCHOR: radioctl_ts890_engine_scope_frames_dropped]
    /// Bandscope sweeps received and not published (not center mode, or the frequency, span or
    /// axis not yet known, or a malformed frame).
    pub fn scope_frames_dropped(&self) -> u64 {
        self.scope.dropped
    }

    // [@ANCHOR: radioctl_ts890_engine_ky]
    /// The model's `KY` record, or "not supported" where the description has none.
    fn ky(&self) -> Result<radioctl_core::description::KyParams, RigError> {
        self.desc
            .kenwood
            .as_ref()
            .and_then(|k| k.ky)
            .filter(|ky| ky.offers_send_cw())
            .ok_or_else(|| Self::unsupported("send-CW-text (KY) is not documented for this model"))
    }

    fn unsupported(what: &str) -> RigError {
        RigError::new(ErrorKind::Unsupported, what.to_string())
    }

    fn command(text: String, reply: ReplyKind) -> Request {
        Request {
            bytes: text.into_bytes(),
            reply,
        }
    }

    // [@ANCHOR: radioctl_ts890_engine_decode]
    fn decode(&self, text: &str) -> Inbound {
        if text == "?" {
            return Inbound::Nak;
        }
        if let Some(power) = crate::ps_power::decode(text) {
            return Inbound::Observation(power);
        }
        let observation = match (text.get(..2), text.get(2..)) {
            (Some("FA"), Some(d)) if d.len() == 11 => {
                parse_digits(d).map(|hz| Observation::Frequency(Vfo::A, Hz(hz)))
            }
            (Some("FB"), Some(d)) if d.len() == 11 => {
                parse_digits(d).map(|hz| Observation::Frequency(Vfo::B, Hz(hz)))
            }
            (Some("OM"), Some(rest)) if rest.len() == 2 && rest.starts_with('0') => rest
                .as_bytes()
                .get(1)
                .copied()
                .and_then(|c| self.desc.code_mode(c))
                .map(Observation::Mode),
            (Some("SM"), Some(d)) if d.len() == 4 => parse_digits(d)
                .and_then(|v| u16::try_from(v).ok())
                .map(Observation::Signal),
            (Some("ID"), Some(d)) if d.len() == 3 => parse_digits(d)
                .and_then(|v| u16::try_from(v).ok())
                .map(Observation::ModelId),
            (Some("BS"), Some(d)) => decode_scope(d),
            (Some("DD"), Some(d)) if d.len() == 2 && d.starts_with('0') => match d.get(1..) {
                Some("0") => Some(Observation::ScopeOutput(false)),
                Some("1" | "2" | "3" | "4" | "5") => Some(Observation::ScopeOutput(true)),
                _ => None,
            },
            (Some("FR"), Some(v @ ("0" | "1"))) => Some(Observation::RxVfo(vfo_of(v))),
            (Some("FT"), Some(v @ ("0" | "1"))) => Some(Observation::TxVfo(vfo_of(v))),
            (Some("TB"), Some(v @ ("0" | "1"))) => Some(Observation::Split(v == "1")),
            (Some("RT"), Some(v @ ("0" | "1"))) => Some(Observation::Rit(v == "1")),
            (Some("XT"), Some(v @ ("0" | "1"))) => Some(Observation::Xit(v == "1")),
            (Some("RF"), Some(d)) if d.len() == 5 => decode_offset(d),
            (Some("AN"), Some(d)) => decode_antenna(d),
            (Some("TO"), Some("0")) => Some(Observation::ToneMode(ToneMode::Off)),
            (Some("TO"), Some("1")) => Some(Observation::ToneMode(ToneMode::Tone)),
            (Some("TO"), Some("2")) => Some(Observation::ToneMode(ToneMode::Tsql)),
            (Some("TN"), Some(d)) if d.len() == 2 => parse_digits(d)
                .and_then(|n| tone_value(usize::try_from(n).ok()?))
                .map(Observation::CtcssTone),
            (Some("RA"), Some(d)) => self.decode_step(Level::Attenuator, d),
            (Some("PA"), Some(d)) => self.decode_step(Level::Preamp, d),
            (Some(name), Some(d)) => decode_level(name, d),
            _ => None,
        };
        match observation {
            Some(value) => Inbound::Observation(value),
            None => Inbound::Unrecognised(format!("{text};").into_bytes()),
        }
    }

    // [@ANCHOR: radioctl_ts890_engine_antenna_port]
    /// `port` as the digit `AN` takes, refused when the description lists no such antenna.
    fn antenna_port(&self, port: u16) -> Result<u8, RigError> {
        u8::try_from(port)
            .ok()
            .filter(|p| *p >= 1 && *p <= self.desc.levels.antenna_ports.min(2))
            .ok_or_else(|| Self::unsupported("no such antenna port on this model"))
    }

    // [@ANCHOR: radioctl_ts890_engine_decode_step]
    /// An `RA` or `PA` answer: one digit, the step, mapped by the description.
    fn decode_step(&self, level: Level, digits: &str) -> Option<Observation> {
        if digits.len() != 1 {
            return None;
        }
        let step = u8::try_from(parse_digits(digits)?).ok()?;
        attenuation::value_of(&self.desc, level, step).map(|v| Observation::Level(level, v))
    }
}

// [@ANCHOR: radioctl_ts890_vfo_of]
/// The VFO named by an `FR`/`FT` digit (`0` is A).
fn vfo_of(digit: &str) -> Vfo {
    if digit == "1" {
        Vfo::B
    } else {
        Vfo::A
    }
}

// [@ANCHOR: radioctl_ts890_decode_offset]
/// The `RF` answer after its name: a direction digit (0 plus, 1 minus) and four digits of hertz.
fn decode_offset(digits: &str) -> Option<Observation> {
    let magnitude = i16::try_from(parse_digits(digits.get(1..)?)?).ok()?;
    match digits.get(..1)? {
        "0" => Some(Observation::RitOffset(magnitude)),
        "1" => Some(Observation::RitOffset(-magnitude)),
        _ => None,
    }
}

// [@ANCHOR: radioctl_ts890_decode_level]
/// A numeric level answer: the command name and its three digits (`AG128`).
fn decode_level(name: &str, digits: &str) -> Option<Observation> {
    let level = [
        Level::AfGain,
        Level::RfGain,
        Level::MicGain,
        Level::KeyerSpeed,
        Level::RfPower,
    ]
    .into_iter()
    .find(|l| level_wire(*l).is_some_and(|w| w.name == name))?;
    if digits.len() != 3 {
        return None;
    }
    let wire = level_wire(level)?;
    let value = u16::try_from(parse_digits(digits)?)
        .ok()
        .filter(|value| *value <= wire.max)?;
    Some(Observation::Level(level, value))
}

// [@ANCHOR: radioctl_ts890_scope_axis_code]
/// The `BS3` digit of an axis mode; auto scroll is the only scrolling mode the rig has, so the core's
/// scrolling-centred mode has no digit.
fn scope_axis_code(axis: ScopeAxis) -> Option<u8> {
    match axis {
        ScopeAxis::Center => Some(0),
        ScopeAxis::Fixed => Some(1),
        ScopeAxis::ScrollFixed => Some(2),
        ScopeAxis::ScrollCenter => None,
    }
}

// [@ANCHOR: radioctl_ts890_scope_axis_of]
/// The axis mode a `BS3` digit names.
fn scope_axis_of(digit: &str) -> Option<ScopeAxis> {
    match digit {
        "0" => Some(ScopeAxis::Center),
        "1" => Some(ScopeAxis::Fixed),
        "2" => Some(ScopeAxis::ScrollFixed),
        _ => None,
    }
}

// [@ANCHOR: radioctl_ts890_scope_span_code]
/// The `BS4` digit of a span in hertz, if the rig offers it.
fn scope_span_code(span: Hz) -> Option<usize> {
    SCOPE_SPANS_HZ.iter().position(|hz| *hz == span.0)
}

// [@ANCHOR: radioctl_ts890_scope_reference_code]
/// The three `BSC` digits of a reference level in hundredths of a dB: 000 is -20 dB, 040 is 0 dB and
/// 060 is +10 dB, half a decibel a step. `None` for a level that is not a step or is out of range.
fn scope_reference_code(hundredths: i16) -> Option<u16> {
    let offset = i32::from(hundredths) + 2000;
    if offset < 0 || offset % 50 != 0 || offset / 50 > 60 {
        return None;
    }
    u16::try_from(offset / 50).ok()
}

/// How a scope setting is written: the `BS` letter, the smallest and largest digit the guide
/// allows, and whether the guide has a set form.
// [@ANCHOR: radioctl_kenwood_ts890_scope_wire]
struct ScopeWire {
    letter: char,
    min: u8,
    max: u8,
    writable: bool,
}

// [@ANCHOR: radioctl_ts890_scope_setting_wire]
/// The `BS` letter, digit range and writability of a scope setting.
fn scope_setting_wire(setting: ScopeSetting) -> ScopeWire {
    let (letter, min, max, writable) = match setting {
        ScopeSetting::Display => ('0', 0, 1, true),
        ScopeSetting::Layout => ('1', 0, 4, true),
        ScopeSetting::Range => ('5', 0, 3, true),
        ScopeSetting::Pause => ('6', 0, 1, true),
        ScopeSetting::Marker => ('7', 0, 1, true),
        ScopeSetting::Attenuator => ('8', 0, 3, true),
        ScopeSetting::MaxHold => ('9', 0, 1, true),
        ScopeSetting::Averaging => ('A', 0, 3, true),
        ScopeSetting::WaterfallSpeed => ('B', 1, 4, true),
        ScopeSetting::AudioAttenuator => ('G', 0, 3, true),
        ScopeSetting::AudioSpan => ('H', 0, 1, true),
        ScopeSetting::OscilloscopeLevel => ('I', 0, 3, true),
        ScopeSetting::OscilloscopeSweep => ('J', 0, 5, true),
        ScopeSetting::ShiftPosition => ('K', 0, 8, true),
        ScopeSetting::Overflow => ('L', 0, 1, false),
        ScopeSetting::AudioPause => ('N', 0, 1, true),
        ScopeSetting::Expand => ('O', 0, 1, true),
    };
    ScopeWire {
        letter,
        min,
        max,
        writable,
    }
}

/// Every scope setting the engine maps.
const SCOPE_SETTINGS: [ScopeSetting; 17] = [
    ScopeSetting::Display,
    ScopeSetting::Layout,
    ScopeSetting::Range,
    ScopeSetting::Pause,
    ScopeSetting::Marker,
    ScopeSetting::Attenuator,
    ScopeSetting::MaxHold,
    ScopeSetting::Averaging,
    ScopeSetting::WaterfallSpeed,
    ScopeSetting::Expand,
    ScopeSetting::AudioAttenuator,
    ScopeSetting::AudioSpan,
    ScopeSetting::OscilloscopeLevel,
    ScopeSetting::OscilloscopeSweep,
    ScopeSetting::ShiftPosition,
    ScopeSetting::AudioPause,
    ScopeSetting::Overflow,
];

// [@ANCHOR: radioctl_ts890_scope_setting_of]
/// The scope setting a `BS` letter names, if it is one of the mapped ones.
fn scope_setting_of(letter: &str) -> Option<ScopeSetting> {
    let first = letter.chars().next()?;
    SCOPE_SETTINGS
        .into_iter()
        .find(|setting| scope_setting_wire(*setting).letter == first)
}

// [@ANCHOR: radioctl_ts890_scope_action_wire]
/// The command (without `BS`) of a one-shot scope action.
fn scope_action_letter(action: ScopeAction) -> char {
    match action {
        ScopeAction::ClearWaterfall => 'D',
        ScopeAction::MarkerShift => 'E',
    }
}

// [@ANCHOR: radioctl_ts890_scope_edges_of]
/// The edges of a `BSM0` answer (`body` is what follows `BSM`: the range digit and two eight-digit
/// frequencies), or `None` for another range number, a wrong length or edges that are not low to
/// high.
fn scope_edges_of(body: &str) -> Option<(Hz, Hz)> {
    let digits = body.strip_prefix('0')?;
    if digits.len() != 16 {
        return None;
    }
    let low = parse_digits(digits.get(..8)?)?;
    let high = parse_digits(digits.get(8..)?)?;
    (low < high).then_some((Hz(low), Hz(high)))
}

// [@ANCHOR: radioctl_ts890_decode_scope]
/// A `BS` answer after the command name `BS` that is an observation (`BS3`, `BS4`, `BSC` and the
/// scope settings); other `BS` commands are not mapped.
fn decode_scope(rest: &str) -> Option<Observation> {
    let (sub, value) = (rest.get(..1)?, rest.get(1..)?);
    match sub {
        "3" => scope_axis_of(value).map(|axis| Observation::ScopeAxis(0, axis)),
        "4" => {
            let code = usize::try_from(parse_digits(value).filter(|_| value.len() == 1)?).ok()?;
            SCOPE_SPANS_HZ
                .get(code)
                .map(|hz| Observation::ScopeSpan(0, Hz(*hz)))
        }
        "C" => {
            let step = i16::try_from(parse_digits(value).filter(|_| value.len() == 3)?).ok()?;
            // `then`, not `then_some`: the product must not be computed for an out-of-range step
            // (`BSC999` overflows `i16`).
            (step <= 60).then(|| Observation::ScopeReference(0, step * 50 - 2000))
        }
        letter => {
            let setting = scope_setting_of(letter)?;
            let code = parse_digits(value).filter(|_| value.len() == 1)?;
            let code = u8::try_from(code).ok()?;
            let wire = scope_setting_wire(setting);
            (wire.min..=wire.max)
                .contains(&code)
                .then_some(Observation::ScopeSetting(0, setting, code))
        }
    }
}

// [@ANCHOR: radioctl_ts890_expanded_span]
/// The width a sweep covers with expand on, for the spans the guide gives (100 kHz is 300 kHz and
/// 200 kHz is 400 kHz); `None` for any other span, whose expanded width the guide does not say.
fn expanded_span(span: Hz) -> Option<u64> {
    match span.0 {
        100_000 => Some(300_000),
        200_000 => Some(400_000),
        _ => None,
    }
}

// [@ANCHOR: radioctl_ts890_scope_samples]
/// The samples of a `##DD2` or `##DD3` body: `count` two-digit hexadecimal values, none above `max`.
/// `None` for a wrong length, a non-hexadecimal digit or a value past the guide's range.
fn scope_samples(body: &str, count: usize, max: u8) -> Option<Vec<u8>> {
    if body.len() != count * 2 || !body.is_ascii() {
        return None;
    }
    body.as_bytes()
        .chunks(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).ok()?;
            u8::from_str_radix(text, 16).ok().filter(|v| *v <= max)
        })
        .collect()
}

impl Ts890Engine {
    // [@ANCHOR: radioctl_ts890_engine_scope_frame]
    /// A `##DD2` body as a frame placed from what the engine last saw, or `None` (and a count) when
    /// it is malformed, not in center mode, or the frequency, span or axis is not known.
    fn scope_frame(&mut self, body: &str) -> Option<ScopeFrame> {
        let samples = scope_samples(body, SCOPE_SAMPLES, SCOPE_SAMPLE_MAX);
        let centre = match self.scope.rx_vfo {
            Some(Vfo::B) => self.scope.freq_b,
            _ => self.scope.freq_a,
        };
        let centre_hz = centre.map(|hz| hz.0);
        let expand = self.scope.expand;
        let placed = match (samples, self.scope.axis, self.scope.span, centre) {
            (Some(samples), Some(ScopeAxis::Center), Some(span), Some(centre)) => {
                let swept = match expand {
                    Some(false) => Some(span.0),
                    Some(true) => expanded_span(span),
                    None => None,
                };
                swept.map(|swept| {
                    let half = swept / 2;
                    (
                        ScopeAxis::Center,
                        (
                            Hz(centre.0.saturating_sub(half)),
                            Hz(centre.0.saturating_add(half)),
                        ),
                        samples,
                    )
                })
            }
            // Expand does not apply to a fixed range.
            (Some(samples), Some(ScopeAxis::Fixed), _, _) => self
                .scope
                .edges
                .map(|edges| (ScopeAxis::Fixed, edges, samples)),
            // The edges auto scroll has moved to, as of the last `BSM0` read.
            (Some(samples), Some(ScopeAxis::ScrollFixed), _, _) if expand == Some(false) => self
                .scope
                .edges
                .map(|edges| (ScopeAxis::ScrollFixed, edges, samples)),
            _ => None,
        };
        let Some((axis, (low, high), samples)) = placed else {
            self.scope.dropped += 1;
            return None;
        };
        let out_of_range =
            axis != ScopeAxis::Center && centre_hz.is_none_or(|hz| hz < low.0 || hz > high.0);
        Some(ScopeFrame {
            seq: 0,
            receiver: 0,
            axis,
            low,
            high,
            out_of_range,
            amplitude_max: u16::from(SCOPE_SAMPLE_MAX),
            samples: samples.into_iter().map(|v| SCOPE_SAMPLE_MAX - v).collect(),
        })
    }

    // [@ANCHOR: radioctl_ts890_engine_filter_scope_frame]
    /// A `##DD3` body as a filter-scope frame (flipped to 0 at the bottom), or `None` (and a count)
    /// when it is malformed.
    fn filter_scope_frame(&mut self, body: &str) -> Option<FilterScopeFrame> {
        let Some(samples) = scope_samples(body, FILTER_SCOPE_SAMPLES, FILTER_SCOPE_SAMPLE_MAX)
        else {
            self.scope.dropped += 1;
            return None;
        };
        Some(FilterScopeFrame {
            seq: 0,
            receiver: 0,
            amplitude_max: u16::from(FILTER_SCOPE_SAMPLE_MAX),
            samples: samples
                .into_iter()
                .map(|v| FILTER_SCOPE_SAMPLE_MAX - v)
                .collect(),
        })
    }

    // [@ANCHOR: radioctl_ts890_engine_note]
    /// Keeps what the frame edges are computed from.
    fn note(&mut self, inbound: &Inbound) {
        let Inbound::Observation(observation) = inbound else {
            return;
        };
        match *observation {
            Observation::Frequency(Vfo::A, hz) => self.scope.freq_a = Some(hz),
            Observation::Frequency(Vfo::B, hz) => self.scope.freq_b = Some(hz),
            Observation::RxVfo(vfo) => self.scope.rx_vfo = Some(vfo),
            Observation::ScopeAxis(0, axis) => self.scope.axis = Some(axis),
            Observation::ScopeSpan(0, span) => self.scope.span = Some(span),
            Observation::ScopeSetting(0, ScopeSetting::Expand, code) => {
                self.scope.expand = Some(code == 1);
            }
            _ => {}
        }
    }

    // [@ANCHOR: radioctl_ts890_engine_scope_start]
    /// The commands that turn the waveform output on: first read what the frames are placed from
    /// (`FA`, `FB`, `FR`, `BS3`, `BS4`, `BSO`, `BSM`; the answers update the engine's copies as they arrive), then
    /// `DD0` and `DD1` (the bandscope and the filter scope are switched separately). Nothing here transmits.
    fn scope_start(&self) -> String {
        let (dd0, dd1) = if self.serial_scope() {
            (SCOPE_OUTPUT_SERIAL, FILTER_SCOPE_OUTPUT_SERIAL)
        } else {
            (SCOPE_OUTPUT_ON, FILTER_SCOPE_OUTPUT_ON)
        };
        format!("FA;FB;FR;BS3;BS4;BSO;BSM;DD0{dd0};DD1{dd1};")
    }

    // [@ANCHOR: radioctl_ts890_engine_serial_scope]
    /// True when the description says the scopes come over the serial link (`scope_link = "serial"`).
    fn serial_scope(&self) -> bool {
        self.desc.kenwood.as_ref().is_some_and(|k| k.scope_serial)
    }

    // [@ANCHOR: radioctl_ts890_engine_serial_split]
    /// A serial `DD2` or `DD3` split (`DD2` + two-digit split number + digits, no `;`): the sweep when
    /// this is the last split, nothing while more are due, and a count in `dropped` for a malformed or
    /// out-of-order split.
    fn serial_split(&mut self, text: &str) -> Option<Inbound> {
        let is_dd2 = text.starts_with("DD2");
        let (splits, split_digits, last_digits) = if is_dd2 {
            (DD2_SPLITS, DD2_SPLIT_DIGITS, DD2_SPLIT_DIGITS)
        } else {
            (DD3_SPLITS, DD3_SPLIT_DIGITS, DD3_LAST_DIGITS)
        };
        let index = text
            .get(3..5)
            .and_then(parse_digits)
            .and_then(|v| u8::try_from(v).ok())
            .filter(|v| *v < splits);
        let assembly = if is_dd2 { &mut self.dd2 } else { &mut self.dd3 };
        let pushed = match (index, text.get(5..)) {
            (Some(index), Some(payload)) => {
                assembly.push(index, payload, splits, split_digits, last_digits)
            }
            _ => Err(()),
        };
        match pushed {
            Ok(None) => None,
            Ok(Some(body)) if is_dd2 => self.scope_frame(&body).map(Inbound::ScopeFrame),
            Ok(Some(body)) => self
                .filter_scope_frame(&body)
                .map(Inbound::FilterScopeFrame),
            Err(()) => {
                self.scope.dropped += 1;
                None
            }
        }
    }
}

impl ProtocolEngine for Ts890Engine {
    fn description(&self) -> &RigDescription {
        &self.desc
    }

    // [@ANCHOR: radioctl_ts890_engine_encode]
    fn encode(&mut self, op: &Op) -> Result<Request, RigError> {
        if !self.desc.capabilities.has(op.required_capability()) {
            return Err(Self::unsupported("capability not in the rig description"));
        }
        let none = ReplyKind::None;
        let observe = ReplyKind::Observation;
        let request = match op {
            Op::GetFrequency(vfo) => {
                let name = if *vfo == Vfo::A { "FA" } else { "FB" };
                Self::command(format!("{name};"), observe(Field::Frequency(*vfo)))
            }
            Op::SetFrequency(vfo, hz) => {
                if hz.0 > MAX_HZ {
                    return Err(Self::unsupported("frequency above 11 digits"));
                }
                let name = if *vfo == Vfo::A { "FA" } else { "FB" };
                // What the next bandscope frame is placed from.
                self.note(&Inbound::Observation(Observation::Frequency(*vfo, *hz)));
                // Auto scroll moves its edges with the frequency, so read them again.
                let reread = if self.scope.axis == Some(ScopeAxis::ScrollFixed) {
                    "BSM;"
                } else {
                    ""
                };
                Self::command(format!("{name}{:011};{reread}", hz.0), none)
            }
            Op::GetMode => Self::command("OM0;".into(), observe(Field::Mode)),
            Op::SetMode(mode) => {
                let code = self
                    .desc
                    .mode_code(*mode)
                    .ok_or_else(|| Self::unsupported("mode not in the description"))?;
                Self::command(format!("OM0{};", char::from(code)), none)
            }
            Op::SetPtt(true) => Self::command("TX0;".into(), none),
            Op::SetPtt(false) => Self::command("RX;".into(), none),
            Op::GetSignal => Self::command("SM;".into(), observe(Field::Signal)),
            Op::SetTransceive(on) => {
                self.transceive = *on;
                Self::command(format!("AI{};", if *on { 2 } else { 0 }), none)
            }
            Op::SetPowerState(on) => crate::ps_power::set(*on),
            Op::GetPowerState => crate::ps_power::read(),
            Op::GetSplit => Self::command("TB;".into(), observe(Field::Split)),
            Op::SetSplit(on) => Self::command(format!("TB{};", u8::from(*on)), none),
            Op::GetTxVfo => Self::command("FT;".into(), observe(Field::TxVfo)),
            Op::GetRit => Self::command("RT;".into(), observe(Field::Rit)),
            Op::GetXit => Self::command("XT;".into(), observe(Field::Xit)),
            Op::SetRit(on) => Self::command(format!("RT{};", u8::from(*on)), none),
            Op::SetXit(on) => Self::command(format!("XT{};", u8::from(*on)), none),
            Op::GetRitOffset => Self::command("RF;".into(), observe(Field::RitOffset)),
            Op::SetRitOffset(hz) => {
                if hz.unsigned_abs() > MAX_OFFSET_HZ {
                    return Err(Self::unsupported("RIT offset beyond 9999 Hz"));
                }
                // Clear, then move by the whole offset (as the classic engine does).
                let step = match hz {
                    0 => String::new(),
                    h if *h > 0 => format!("RU{:05};", h.unsigned_abs()),
                    h => format!("RD{:05};", h.unsigned_abs()),
                };
                Self::command(format!("RC;{step}"), none)
            }
            Op::GetLevel(level @ (Level::Attenuator | Level::Preamp)) => {
                attenuation::step_of(&self.desc, *level, 0)?;
                let name = if *level == Level::Attenuator {
                    "RA"
                } else {
                    "PA"
                };
                Self::command(format!("{name};"), observe(Field::Level(*level)))
            }
            Op::SetLevel(level @ (Level::Attenuator | Level::Preamp), value) => {
                let step = attenuation::step_of(&self.desc, *level, *value)?;
                let name = if *level == Level::Attenuator {
                    "RA"
                } else {
                    "PA"
                };
                Self::command(format!("{name}{step};"), none)
            }
            // `AN` (guide p. 47): P1 is the antenna, 1 or 2; the other three parameters are sent as 9,
            // "no change". The answer carries all four.
            Op::GetLevel(Level::Antenna) => {
                self.antenna_port(1)?;
                Self::command("AN;".into(), observe(Field::Level(Level::Antenna)))
            }
            Op::SetLevel(Level::Antenna, port) => {
                let port = self.antenna_port(*port)?;
                Self::command(format!("AN{port}999;"), none)
            }
            Op::GetLevel(level) => {
                let wire = level_wire(*level)
                    .ok_or_else(|| Self::unsupported("level not implemented for the TS-890S"))?;
                Self::command(format!("{};", wire.name), observe(Field::Level(*level)))
            }
            Op::SetLevel(level, value) => {
                let wire = level_wire(*level)
                    .ok_or_else(|| Self::unsupported("level not implemented for the TS-890S"))?;
                if *value < wire.min || *value > wire.max {
                    return Err(Self::unsupported("level outside the range of the guide"));
                }
                Self::command(format!("{}{value:03};", wire.name), none)
            }
            Op::GetModelId => Self::command("ID;".into(), observe(Field::ModelId)),
            // The tone ops of the `repeater` capability: `TO` is 0 off, 1 tone, 2 CTCSS (tone
            // squelch), 3 cross tone; `TN` is the tone, `CN` the squelch tone, set together. The
            // guide has no DCS, repeater shift or offset command, so those are refused.
            Op::GetToneMode => Self::command("TO;".into(), observe(Field::ToneMode)),
            Op::SetToneMode(ToneMode::Off) => Self::command("TO0;".into(), none),
            Op::SetToneMode(ToneMode::Tone) => Self::command("TO1;".into(), none),
            Op::SetToneMode(ToneMode::Tsql) => Self::command("TO2;".into(), none),
            Op::GetCtcssTone => Self::command("TN;".into(), observe(Field::CtcssTone)),
            Op::SetCtcssTone(tenths) => match tone_number(*tenths) {
                Some(n) if n <= CN_MAX => Self::command(format!("TN{n:02};CN{n:02};"), none),
                Some(n) => Self::command(format!("TN{n:02};"), none),
                None => return Err(Self::unsupported("the rig's tone chart has no such tone")),
            },
            Op::SetToneMode(ToneMode::Dcs)
            | Op::GetDcsCode
            | Op::SetDcsCode(_)
            | Op::GetRepeaterShift
            | Op::SetRepeaterShift(_)
            | Op::GetRepeaterOffset
            | Op::SetRepeaterOffset(_) => {
                return Err(Self::unsupported(
                    "the TS-890S guide has no DCS, repeater shift or offset command",
                ))
            }
            // `KY` as the TS-890S guide documents it (PDF p. 38): the form, width, character table
            // and stop come from the description's `[kenwood.ky]` block.
            Op::SendCw(text) => {
                let ky = self.ky()?;
                let bytes = ky
                    .encode_text(text)
                    .map_err(|why| Self::unsupported(&why))?;
                Self::command(bytes, none)
            }
            Op::StopCw => {
                let bytes = self.ky()?.encode_stop().ok_or_else(|| {
                    Self::unsupported("no documented way to stop KY on this model")
                })?;
                Self::command(bytes, none)
            }
            Op::SetScopeOutput(on) => {
                self.scope_output = *on;
                let text = if *on {
                    self.scope_start()
                } else {
                    "DD00;DD10;".to_string()
                };
                Self::command(text, none)
            }
            Op::GetScopeOutput => Self::command("DD0;".into(), observe(Field::ScopeOutput)),
            Op::GetScopeAxis(0) => Self::command("BS3;".into(), observe(Field::ScopeAxis(0))),
            Op::SetScopeAxis(0, axis) => {
                let code = scope_axis_code(*axis)
                    .ok_or_else(|| Self::unsupported("the TS-890S scrolls in one mode only"))?;
                self.scope.axis = Some(*axis);
                // The edges in use depend on the mode, so read them again.
                Self::command(format!("BS3{code};BSM;"), none)
            }
            Op::GetScopeSpan(0) => Self::command("BS4;".into(), observe(Field::ScopeSpan(0))),
            Op::SetScopeSpan(0, span) => {
                let code = scope_span_code(*span)
                    .ok_or_else(|| Self::unsupported("span not offered by the TS-890S"))?;
                self.scope.span = Some(*span);
                Self::command(format!("BS4{code};"), none)
            }
            Op::GetScopeReference(0) => {
                Self::command("BSC;".into(), observe(Field::ScopeReference(0)))
            }
            Op::SetScopeReference(0, hundredths) => {
                let step = scope_reference_code(*hundredths).ok_or_else(|| {
                    Self::unsupported(
                        "reference level is not a half-decibel step from -20 to +10 dB",
                    )
                })?;
                Self::command(format!("BSC{step:03};"), none)
            }
            Op::GetScopeSetting(0, setting) => {
                let letter = scope_setting_wire(*setting).letter;
                Self::command(
                    format!("BS{letter};"),
                    observe(Field::ScopeSetting(0, *setting)),
                )
            }
            Op::SetScopeSetting(0, setting, code) => {
                let wire = scope_setting_wire(*setting);
                if !wire.writable {
                    return Err(Self::unsupported(
                        "the guide has no set form for this scope setting",
                    ));
                }
                if !(wire.min..=wire.max).contains(code) {
                    return Err(Self::unsupported("scope setting code outside the guide"));
                }
                let letter = wire.letter;
                if *setting == ScopeSetting::Expand {
                    self.scope.expand = Some(*code == 1);
                }
                // A new range or layout changes the edges in use.
                let reread = if *setting == ScopeSetting::Range {
                    "BSM;"
                } else {
                    ""
                };
                Self::command(format!("BS{letter}{code};{reread}"), none)
            }
            Op::ScopeAction(0, action) => {
                if *action == ScopeAction::MarkerShift && self.scope.axis == Some(ScopeAxis::Center)
                {
                    return Err(Self::unsupported(
                        "marker shift and centre are invalid in center mode",
                    ));
                }
                Self::command(format!("BS{};", scope_action_letter(*action)), none)
            }
            Op::SetScopeEdges(range @ 1..=3, 1, low, high) => {
                if low.0 >= high.0 || high.0 > MAX_EDGE_HZ {
                    return Err(Self::unsupported(
                        "fixed-mode edges are 8-digit hertz, lower below upper",
                    ));
                }
                Self::command(format!("BSM{range}{:08}{:08};BSM;", low.0, high.0), none)
            }
            _ => return Err(Self::unsupported("not implemented for the TS-890S engine")),
        };
        Ok(request)
    }

    // [@ANCHOR: radioctl_ts890_engine_encode_stages]
    fn encode_stages(&mut self, op: &Op) -> Result<Option<Vec<Stage>>, RigError> {
        if !matches!(op, Op::SetPowerState(true)) {
            return Ok(None);
        }
        if !self.desc.capabilities.has(op.required_capability()) {
            return Err(Self::unsupported("capability not in the rig description"));
        }
        Ok(Some(crate::ps_power::on_stages(
            Duration::from_millis(150),
            1,
            Duration::ZERO,
        )))
    }

    // [@ANCHOR: radioctl_ts890_engine_feed]
    fn feed(&mut self, bytes: &[u8], now: Duration) -> Vec<Inbound> {
        let mut out = Vec::new();
        for token in self.tokenizer.feed(bytes, now) {
            match token {
                Token::Command(text) => {
                    if let Some(body) = text.strip_prefix("##DD2") {
                        out.extend(self.scope_frame(body).map(Inbound::ScopeFrame));
                    } else if let Some(body) = text.strip_prefix("##DD3") {
                        out.extend(self.filter_scope_frame(body).map(Inbound::FilterScopeFrame));
                    } else if text.starts_with("DD2") || text.starts_with("DD3") {
                        out.extend(self.serial_split(&text));
                    } else if text == "BSD" {
                        // The rig's confirmation that the waterfall was cleared (sent with auto
                        // information on): nothing to report.
                    } else if let Some(body) = text.strip_prefix("BSM") {
                        // The answer to a `BSM` read: kept for placing fixed-mode sweeps; not
                        // an observation, since the core has no field for it.
                        match scope_edges_of(body) {
                            Some(edges) => self.scope.edges = Some(edges),
                            None => {
                                out.push(Inbound::Unrecognised(format!("{text};").into_bytes()))
                            }
                        }
                    } else {
                        let inbound = self.decode(&text);
                        self.note(&inbound);
                        out.push(inbound);
                    }
                }
                Token::Junk(junk) => out.push(Inbound::Unrecognised(junk)),
            }
        }
        out
    }

    // [@ANCHOR: radioctl_ts890_engine_link_restored]
    fn link_restored(&mut self) -> Vec<Request> {
        // A half frame from the old link must not be joined to the new link's first bytes.
        self.tokenizer = Tokenizer::with_max_pending(MAX_FRAME);
        let mut requests = Vec::new();
        // The rig forgot its auto-information with the link: turn it on again.
        if self.transceive {
            requests.extend(self.encode(&Op::SetTransceive(true)).ok());
        }
        if self.scope_output {
            requests.extend(self.encode(&Op::SetScopeOutput(true)).ok());
        }
        requests
    }
}

// [@ANCHOR: radioctl_ts890_decode_antenna]
/// An `AN` answer, `P1 P2 P3 P4` as four digits (guide p. 47): the antenna in use is P1, 1 or 2.
fn decode_antenna(digits: &str) -> Option<Observation> {
    let bytes = digits.as_bytes();
    if bytes.len() != 4 || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    match bytes[0] {
        b'1' => Some(Observation::Level(Level::Antenna, 1)),
        b'2' => Some(Observation::Level(Level::Antenna, 2)),
        _ => None,
    }
}
