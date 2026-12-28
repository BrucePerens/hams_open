// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kenwood-style ASCII: command tokenizer, sans-IO client engine.
//!
//! Commands are two letters, optional digits, and `;` (`FA00014074000;`). Setting commands get
//! no reply. A refusal is the single token `?;`.
//!
//! **Sources.** The basic commands (FA, FB, MD, TX, RX, SM0, AI) come from our own
//! `tools/rig_simulator.py` and the relay's `ts2000_bridge.rs`. The rest is from Kenwood's
//! published PC command references, which carry no reuse restriction (only a "does not support
//! or warrant" disclaimer):
//!
//! * TS-590S/TS-590SG: "TS-590S TS-590SG PC CONTROL COMMAND Reference Guide", B5A-0316-00,
//!   October 23 2014 (file `ts_590_g_pc_command_e.pdf`, sha256
//!   b99787985aa4f0dd758a6301a829519a3e46f9f5354ca4199773b0557b4ad999), page 13 `ID`
//!   (021 TS-590S, 023 TS-590SG), page 14 `IF`, and the entries for `AG`, `KS`, `MG`, `ML`, `PC`,
//!   `RC`, `RD`/`RU`, `RG`, `RT`, `XT`, `SM` (alphabetical sections of the same guide).
//! * TS-2000: the TS-2000 Instruction Manual (B62-1221-10), appendix 21 "PC Control Command
//!   Tables", printed pages 115 to 140 (`IF` on page 125, `ID` 019 on page 125, `FR`/`FT` on
//!   page 124, `AG` on page 115, `KS` on page 125, `MG`/`ML` on page 127, `PC` on page 131,
//!   `RG` and `RT` on pages 134 and 135, `SM` on page 137). Kenwood's site does not host a
//!   TS-2000 command guide as a file; the text was read from the manual as transcribed (and
//!   mirrored in reverse character order) by manualsdir.com, pages 123 to 148, so the printed
//!   page numbers above come from that transcription and the transcription itself is unverified.
//!
//! The composite `IF;` answer is the same length (38 characters with `;`) on both models: P1 is
//! the 11-digit frequency of the receive VFO (the one `FR` selects), then 10 characters that are
//! P2 and P3 (TS-2000: 4-digit step and a signed 5-digit RIT/XIT offset; TS-590: 5 spaces and a
//! signed 4-digit offset), then P4 RIT, P5 XIT, P6 and P7 memory bank and channel, P8 TX (1) or RX
//! (0), P9 mode, P10 function (0 VFO A, 1 VFO B, 2 memory, 3 call), P11 scan, P12 split, P13
//! tone, P14 tone number, P15. The offset is found as the sign closest to the end of the 10
//! characters, which fits both layouts.
//!
//! Not implemented: the TS-890S dialect (its guide, Kenwood rev1 of 30 January 2019, has no `IF`
//! and sets the mode with `OM`), the 590's `ML` maximum of 20 on the SG (the engine takes 9), data
//! mode (the 590's `IF` cannot be read in data mode), the offset step for `RU`/`RD` (taken as
//! hertz from a cleared offset, which the guides do not state outright), and the bandscope.

use std::time::Duration;

use radioctl_core::description::{Family, KenwoodDialect, RigDescription};
use radioctl_core::engine::{
    Inbound, ProtocolEngine, ReplyKind, Request, Stage, PARTIAL_FRAME_TIMEOUT,
};
use radioctl_core::error::{ErrorKind, RigError};
use radioctl_core::op::{Field, Observation, Op};
use radioctl_core::units::{Function, Hz, Level, Receiver, ToneMode, Vfo};

use crate::attenuation;

/// Command terminator.
pub const TERMINATOR: u8 = b';';
/// Buffered bytes beyond this without a terminator are dropped.
const MAX_PENDING: usize = 256;
/// Largest RIT/XIT offset the engine sets, in hertz (the 590 shows 9990 at most).
const MAX_OFFSET_HZ: u16 = 9_999;
/// Largest frequency the 11-digit field holds.
const MAX_HZ: u64 = 99_999_999_999;

/// What the tokenizer found.
// [@ANCHOR: radioctl_kenwood_token]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    /// A command or reply without its terminator (`FA00014074000`).
    Command(String),
    /// Bytes that were not a printable-ASCII command.
    Junk(Vec<u8>),
}

/// Splits a byte stream on `;`. Holds a partial command between calls.
// [@ANCHOR: radioctl_kenwood_tokenizer]
#[derive(Debug, Default)]
pub struct Tokenizer {
    pending: Vec<u8>,
    last_byte_at: Duration,
    /// Bytes buffered without a terminator before the stream is called junk; 0 means
    /// [`MAX_PENDING`].
    max_pending: usize,
}

impl Tokenizer {
    // [@ANCHOR: radioctl_kenwood_tokenizer_with_max_pending]
    /// A tokenizer that holds up to `max_pending` bytes of one command (the TS-890S bandscope
    /// frame is 1286 bytes where every other command is shorter than [`MAX_PENDING`]).
    pub fn with_max_pending(max_pending: usize) -> Tokenizer {
        Tokenizer {
            max_pending,
            ..Tokenizer::default()
        }
    }

    // [@ANCHOR: radioctl_kenwood_tokenizer_feed]
    /// Adds bytes received at `now` and returns every complete token.
    ///
    /// A partial command older than [`PARTIAL_FRAME_TIMEOUT`] is discarded as junk first.
    pub fn feed(&mut self, bytes: &[u8], now: Duration) -> Vec<Token> {
        let mut out = Vec::new();
        let stale = now.saturating_sub(self.last_byte_at) > PARTIAL_FRAME_TIMEOUT;
        if stale && !self.pending.is_empty() {
            out.push(Token::Junk(std::mem::take(&mut self.pending)));
        }
        self.last_byte_at = now;
        self.pending.extend_from_slice(bytes);
        while let Some(end) = self.pending.iter().position(|b| *b == TERMINATOR) {
            let raw: Vec<u8> = self.pending.drain(..=end).collect();
            let body = raw.get(..end).unwrap_or(&[]);
            let printable = body
                .iter()
                .all(|b| (0x20..0x7F).contains(b) && *b != TERMINATOR);
            // A `KY` message is a fixed field whose trailing spaces count (an all-space field is
            // the TS-480's stop), so only its start is trimmed.
            let lossy = String::from_utf8_lossy(body);
            let text = if body.starts_with(b"KY") {
                lossy.trim_start().to_string()
            } else {
                lossy.trim().to_string()
            };
            if printable && !text.is_empty() {
                out.push(Token::Command(text));
            } else {
                out.push(Token::Junk(raw));
            }
        }
        let limit = if self.max_pending == 0 {
            MAX_PENDING
        } else {
            self.max_pending
        };
        if self.pending.len() > limit {
            out.push(Token::Junk(std::mem::take(&mut self.pending)));
        }
        out
    }
}

// [@ANCHOR: radioctl_kenwood_ts590_tone_number]
/// The TS-590S tone number for a tone in tenths of a hertz, for the virtual rig.
pub(crate) fn ts590_tone_number(tenths: u16) -> Option<usize> {
    TS590_TONES.iter().position(|t| *t == tenths)
}

// [@ANCHOR: radioctl_kenwood_ts590_tone_value]
/// The tone in tenths of a hertz behind a TS-590S tone number, for the virtual rig.
pub(crate) fn ts590_tone_value(number: usize) -> Option<u16> {
    TS590_TONES.get(number).copied()
}

// [@ANCHOR: radioctl_kenwood_parse_digits]
/// Parses a string of ASCII digits only (no sign, no spaces).
pub fn parse_digits(text: &str) -> Option<u64> {
    if text.is_empty() || text.len() > 18 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

// [@ANCHOR: radioctl_kenwood_antenna_form]
/// How a model writes the `AN` (antenna connector) command.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AntennaForm {
    /// `ANp;`, p 1 or 2.
    One,
    /// `ANp1p2p3;`, p1 0 or 1.
    Three,
    /// The TS-990S `AN0p1p2p3p4;`: p1 the band (0 main), p2 1 to 4 the connector, p3 and p4 the
    /// receive antenna and drive out (9 on a set leaves them alone).
    Four,
    /// The TS-590SG's `ANp1p2p3;` in its own guide: p1 1 or 2.
    ThreeFromOne,
}

/// The Kenwood-style client engine for one rig.
// [@ANCHOR: radioctl_kenwood_kenwood_engine]
#[derive(Debug)]
pub struct KenwoodEngine {
    desc: RigDescription,
    tokenizer: Tokenizer,
    /// The older dialect (`kenwood.dialect` `ts440` or `ts450`).
    older: bool,
    /// Split through `FN` and `SP` (the TS-440S) and not through `FR` and `FT` (the TS-450S).
    fn_sp: bool,
    /// The TS-990S dialect (`kenwood.dialect = "ts990"`): the mode through `OM0`, no `MD`.
    ts990: bool,
    /// The R-5000 dialect: the `IF` answer lacks five characters after the frequency.
    r5000: bool,
    /// The TRC-80 dialect: the frequency is read from `IF`.
    if_frequency: bool,
    /// The dialect of the description, for the TS-870S and TS-570 level forms and ranges and the
    /// `SM;` read (`kenwood.dialect` `ts870` or `ts570`).
    dialect: KenwoodDialect,
    /// The auto-information the controller turned on (`AI` set to on, [`Op::SetTransceive`]) and
    /// the rig loses with the link; sent again by [`ProtocolEngine::link_restored`].
    transceive: bool,
    /// The `TO` and `CT` flags as the last tone-mode read has collected them; the mode is
    /// reported when the second arrives.
    tone_flags: [Option<bool>; 2],
}

/// The TS-590S tone chart (its PC command reference, `TN`) in tenths of a hertz, by the tone
/// number `TN` takes: 00 is 67.0 Hz, 41 is 254.1 Hz and 42 is 1750 Hz. `CN` takes 00 to 41.
const TS590_TONES: [u16; 43] = [
    670, 693, 719, 744, 770, 797, 825, 854, 885, 915, 948, 974, 1000, 1035, 1072, 1109, 1148, 1188,
    1230, 1273, 1318, 1365, 1413, 1462, 1514, 1567, 1622, 1679, 1738, 1799, 1862, 1928, 2035, 2065,
    2107, 2181, 2257, 2291, 2336, 2418, 2503, 2541, 17500,
];

/// The highest tone number `CN` (the CTCSS squelch tone) takes on the TS-590S.
const TS590_CN_MAX: usize = 41;

impl KenwoodEngine {
    // [@ANCHOR: radioctl_kenwood_engine_new]
    /// Builds an engine from a Kenwood-style description.
    pub fn new(desc: RigDescription) -> Result<KenwoodEngine, RigError> {
        if desc.family != Family::KenwoodAscii || desc.kenwood.is_none() {
            return Err(RigError::new(
                ErrorKind::Unsupported,
                "not a Kenwood description",
            ));
        }
        // The TS-890S has its own engine (`kenwood_ts890.rs`): this one would send it `IF` and `MD`.
        if desc
            .kenwood
            .as_ref()
            .is_some_and(|k| k.dialect == KenwoodDialect::Ts890)
        {
            return Err(RigError::new(
                ErrorKind::Unsupported,
                "a TS-890S description needs Ts890Engine",
            ));
        }
        let dialect = desc.kenwood.as_ref().map(|k| k.dialect);
        let older = matches!(
            dialect,
            Some(KenwoodDialect::Ts440 | KenwoodDialect::Ts450 | KenwoodDialect::R5000)
        );
        let fn_sp = matches!(dialect, Some(KenwoodDialect::Ts440 | KenwoodDialect::R5000));
        let ts990 = dialect == Some(KenwoodDialect::Ts990);
        Ok(KenwoodEngine {
            desc,
            tokenizer: Tokenizer::default(),
            older,
            fn_sp,
            ts990,
            r5000: dialect == Some(KenwoodDialect::R5000),
            if_frequency: dialect == Some(KenwoodDialect::Trc80),
            dialect: dialect.unwrap_or_default(),
            transceive: false,
            tone_flags: [None; 2],
        })
    }

    /// Whether this model takes the TS-870S-style `nnn` levels and `SM;` (`ts870` or `ts570`).
    fn nnn_forms(&self) -> bool {
        matches!(self.dialect, KenwoodDialect::Ts870 | KenwoodDialect::Ts570)
    }

    // [@ANCHOR: radioctl_kenwood_engine_antenna_form]
    /// The `AN` form of this model: the TS-480 (ID 20) takes `ANp;` with 1 or 2 (its PC command
    /// reference, `AN`, PDF p. 4), and so does the TS-2000 (ID 19; its instruction manual's PC
    /// control command table, `AN`, p. 116); the TS-590S (ID 21) takes `ANp1p2p3;` with p1 0 or 1 (its PC
    /// command reference, `AN`, PDF p. 4). Any other model, or a description with no port count,
    /// is refused: no other Kenwood guide has been read. The TS-590SG (ID 23) takes `ANp1p2p3;` with p1 1 or 2 in the TS-590S_SG guide. The TS-990S (ID 22) takes `AN0p1p2p3p4;` with four connectors (its PC command reference, `AN0`, PDF p. 4).
    fn antenna_form(&self) -> Result<AntennaForm, RigError> {
        let id = self.desc.kenwood.as_ref().map(|k| k.model_id);
        match (self.desc.levels.antenna_ports, id) {
            (2, Some(19 | 20)) => Ok(AntennaForm::One),
            (2, Some(21)) => Ok(AntennaForm::Three),
            (2, Some(23)) => Ok(AntennaForm::ThreeFromOne),
            (4, Some(22)) => Ok(AntennaForm::Four),
            _ => Err(Self::unsupported("no antenna port list on this model")),
        }
    }

    /// Whether this is the TS-2000 (ID 19), the one model whose `NB`, `NR`, `SQ` and `GT` forms
    /// have been read.
    fn is_ts2000(&self) -> bool {
        self.desc.kenwood.as_ref().map(|k| k.model_id) == Some(19)
    }

    // [@ANCHOR: radioctl_kenwood_engine_encode_ts2000_receive]
    /// The noise blanker (`NB`), noise reduction (`NR`; on is NR1), main receiver squelch (`SQ0`)
    /// and AGC time constant (`GT`), from the TS-2000 instruction manual's PC control command
    /// tables. AGC speed 0 is off; 1, 2 and 3 (fast, mid, slow) are our choice of `GT` 017, 010
    /// and 004 (the manual's scale runs from 1, slowest, to 20, fastest). `None` for every other
    /// op; refused on every other model and on a description that does not claim the level.
    fn encode_ts2000_receive(&self, op: &Op) -> Option<Result<Request, RigError>> {
        let ts2000 = self.is_ts2000();
        let levels = &self.desc.levels;
        let read =
            |text: &str, field| Ok(Self::command(text.into(), ReplyKind::Observation(field)));
        let set = |text: String| Ok(Self::command(text, ReplyKind::None));
        let refused = || Err(Self::unsupported("not available on this model"));
        Some(match op {
            Op::GetFunction(f) if ts2000 => read(
                match f {
                    Function::NoiseBlanker => "NB;",
                    Function::NoiseReduction => "NR;",
                },
                Field::Function(*f),
            ),
            Op::SetFunction(f, on) if ts2000 => {
                let name = match f {
                    Function::NoiseBlanker => "NB",
                    Function::NoiseReduction => "NR",
                };
                set(format!("{name}{};", u8::from(*on)))
            }
            Op::GetLevel(Level::Squelch) if ts2000 && levels.squelch => {
                read("SQ0;", Field::Level(Level::Squelch))
            }
            Op::SetLevel(Level::Squelch, v @ 0..=255) if ts2000 && levels.squelch => {
                set(format!("SQ0{v:03};"))
            }
            Op::GetLevel(Level::Agc) if ts2000 && levels.agc => {
                read("GT;", Field::Level(Level::Agc))
            }
            Op::SetLevel(Level::Agc, speed) if ts2000 && levels.agc => match ts2000_gt(*speed) {
                Some(gt) => set(format!("GT{gt:03};")),
                None => refused(),
            },
            Op::GetLevel(Level::Squelch | Level::Agc)
            | Op::SetLevel(Level::Squelch | Level::Agc, _) => refused(),
            _ => return None,
        })
    }

    // [@ANCHOR: radioctl_kenwood_engine_decode_ts2000_receive]
    /// An `NB`, `NR`, `SQ0` or `GT` answer of the TS-2000. In FM `GT` answers three spaces,
    /// which is a refusal. `None` for anything else.
    fn decode_ts2000_receive(&self, text: &str) -> Option<Inbound> {
        if !self.is_ts2000() {
            return None;
        }
        let observation = match (text.get(..2)?, text.get(2..)?) {
            ("NB", on @ ("0" | "1")) => Observation::Function(Function::NoiseBlanker, on == "1"),
            ("NR", on @ ("0" | "1" | "2")) => {
                Observation::Function(Function::NoiseReduction, on != "0")
            }
            ("SQ", rest) => {
                let digits = rest.strip_prefix('0').filter(|d| d.len() == 3)?;
                let value = u16::try_from(parse_digits(digits)?).ok()?;
                Observation::Level(Level::Squelch, (value <= 255).then_some(value)?)
            }
            ("GT", "") => return Some(Inbound::Nak), // the tokenizer trims the spaces
            ("GT", digits) if digits.len() == 3 => {
                let speed = match parse_digits(digits)? {
                    0 => 0,
                    1..=6 => 3,
                    7..=13 => 2,
                    14..=20 => 1,
                    _ => return None,
                };
                Observation::Level(Level::Agc, speed)
            }
            _ => return None,
        };
        Some(Inbound::Observation(observation))
    }

    // [@ANCHOR: radioctl_kenwood_engine_monitor_max]
    /// The largest `ML` value: 9 in the TS-590S, TS-480 and TS-2000 guides, 20 on the TS-590SG
    /// (ID 23; TS-590S/SG guide, `ML`: 001 ~ 009 (TS-590S), 001 ~ 020 (TS-590SG)).
    fn monitor_max(&self) -> u16 {
        if self.dialect == KenwoodDialect::Ts870 {
            return 255; // the TS-870S guide: ML 000-255
        }
        match self.desc.kenwood.as_ref().map(|k| k.model_id) {
            Some(23) => 20,
            _ => 9,
        }
    }

    // [@ANCHOR: radioctl_kenwood_engine_tone_chart]
    /// The tone chart of this model, or `None` where no Kenwood guide with a chart has been
    /// read: only the TS-590S (ID 21) has one.
    fn tone_chart(&self) -> Option<&'static [u16]> {
        match self.desc.kenwood.as_ref().map(|k| k.model_id) {
            Some(21) => Some(&TS590_TONES),
            _ => None,
        }
    }

    // [@ANCHOR: radioctl_kenwood_engine_encode_repeater]
    /// The tone ops of the `repeater` capability on a model with a chart (the TS-590S). The tone
    /// mode is the two flags `TO` (tone) and `CT` (CTCSS, that is tone squelch): a set sends both
    /// (`TO1;CT0;` is `Tone`, `TO0;CT1;` is `Tsql`), a read sends `TO;CT;` and reports the mode when
    /// the second answer arrives. The tone is `TN` (encode) and `CN` (squelch, up to number 41),
    /// both set together and `TN` read. The TS-590S has no DCS and no repeater shift or offset
    /// command: those are refused. Facts from the TS-590S PC command reference; unverified.
    fn encode_repeater(&mut self, op: &Op) -> Option<Result<Request, RigError>> {
        let is_repeater_op = matches!(
            op,
            Op::GetRepeaterShift
                | Op::SetRepeaterShift(_)
                | Op::GetRepeaterOffset
                | Op::SetRepeaterOffset(_)
                | Op::GetToneMode
                | Op::SetToneMode(_)
                | Op::GetCtcssTone
                | Op::SetCtcssTone(_)
                | Op::GetDcsCode
                | Op::SetDcsCode(_)
        );
        if !is_repeater_op {
            return None;
        }
        let Some(chart) = self.tone_chart() else {
            return Some(Err(Self::unsupported(
                "no repeater commands are known for this Kenwood model",
            )));
        };
        let none = ReplyKind::None;
        Some(match op {
            Op::GetToneMode => {
                self.tone_flags = [None; 2];
                Ok(Self::command(
                    "TO;CT;".into(),
                    ReplyKind::Observation(Field::ToneMode),
                ))
            }
            Op::SetToneMode(mode) => match mode {
                ToneMode::Off => Ok(Self::command("TO0;CT0;".into(), none)),
                ToneMode::Tone => Ok(Self::command("TO1;CT0;".into(), none)),
                ToneMode::Tsql => Ok(Self::command("TO0;CT1;".into(), none)),
                ToneMode::Dcs => Err(Self::unsupported("the TS-590S has no DCS")),
            },
            Op::GetCtcssTone => Ok(Self::command(
                "TN;".into(),
                ReplyKind::Observation(Field::CtcssTone),
            )),
            Op::SetCtcssTone(tenths) => match chart.iter().position(|t| t == tenths) {
                Some(n) if n <= TS590_CN_MAX => {
                    Ok(Self::command(format!("TN{n:02};CN{n:02};"), none))
                }
                Some(n) => Ok(Self::command(format!("TN{n:02};"), none)),
                None => Err(Self::unsupported("the rig's tone chart has no such tone")),
            },
            _ => Err(Self::unsupported(
                "the TS-590S has no DCS, repeater shift or offset command",
            )),
        })
    }

    // [@ANCHOR: radioctl_kenwood_engine_decode_tone_flag]
    /// Keeps a `TO` or `CT` answer of a tone-mode read; the `CT` answer, the second one asked
    /// for, completes the mode when both flags were collected since the read. `None` for any
    /// other answer, and for a flag on a model without a tone chart.
    fn decode_tone_flag(&mut self, text: &str) -> Option<Vec<Inbound>> {
        self.tone_chart()?;
        let (index, state) = match text.as_bytes() {
            [b'T', b'O', s @ (b'0' | b'1')] => (0, *s == b'1'),
            [b'C', b'T', s @ (b'0' | b'1')] => (1, *s == b'1'),
            _ => return None,
        };
        self.tone_flags[index] = Some(state);
        if index == 0 {
            return Some(Vec::new());
        }
        let [Some(tone), Some(tsql)] = self.tone_flags else {
            return Some(Vec::new());
        };
        let mode = if tsql {
            ToneMode::Tsql
        } else if tone {
            ToneMode::Tone
        } else {
            ToneMode::Off
        };
        Some(vec![Inbound::Observation(Observation::ToneMode(mode))])
    }

    // [@ANCHOR: radioctl_kenwood_engine_ky]
    /// The model's `KY` record, or "not supported" where its manuals document none.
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

    // [@ANCHOR: radioctl_kenwood_engine_decode]
    fn decode(&self, text: &str) -> Vec<Inbound> {
        if text == "?" {
            return vec![Inbound::Nak];
        }
        if let Some(power) = crate::ps_power::decode(text) {
            return vec![Inbound::Observation(power)];
        }
        if let Some(inbound) = self.decode_ts2000_receive(text) {
            return vec![inbound];
        }
        // The older dialect has no read form of MD, FR, FT, SM or the levels: such an answer is not
        // one this rig gives.
        if self.older
            && matches!(
                text.get(..2),
                Some(
                    "MD" | "FR"
                        | "FT"
                        | "SM"
                        | "AG"
                        | "RG"
                        | "MG"
                        | "ML"
                        | "PC"
                        | "KS"
                        | "RA"
                        | "PA"
                )
            )
        {
            return vec![Inbound::Unrecognised(format!("{text};").into_bytes())];
        }
        if self.ts990 {
            // `CB<n>` (PDF p. 12): the operating band, 0 Main or 1 Sub.
            if let Some(band) = text.strip_prefix("CB") {
                return vec![match band {
                    "0" => Inbound::Observation(Observation::Receiver(Receiver::Main)),
                    "1" => Inbound::Observation(Observation::Receiver(Receiver::Sub)),
                    _ => Inbound::Unrecognised(format!("{text};").into_bytes()),
                }];
            }
            // `FA`/`FB` (PDF p. 29) and `SM0<nnnn>`/`SM1<nnnn>` (PDF p. 54): per band.
            if let Some(digits) = text.strip_prefix("FA").or_else(|| text.strip_prefix("FB")) {
                let rx = if text.starts_with("FB") {
                    Receiver::Sub
                } else {
                    Receiver::Main
                };
                let Some(hz) = parse_digits(digits).filter(|_| digits.len() == 11) else {
                    return vec![Inbound::Unrecognised(format!("{text};").into_bytes())];
                };
                // The main band is also VFO A for the callers that read `FA`.
                let mut seen = vec![Inbound::Observation(Observation::ReceiverFrequency(
                    rx,
                    Hz(hz),
                ))];
                if rx == Receiver::Main {
                    seen.push(Inbound::Observation(Observation::Frequency(Vfo::A, Hz(hz))));
                }
                return seen;
            }
            if let Some(rest) = text.strip_prefix("SM") {
                let band = match rest.get(..1) {
                    Some("0") => Some(Receiver::Main),
                    Some("1") => Some(Receiver::Sub),
                    _ => None,
                };
                let value = rest
                    .get(1..)
                    .filter(|d| d.len() == 4)
                    .and_then(parse_digits)
                    .and_then(|v| u16::try_from(v).ok());
                let (Some(rx), Some(v)) = (band, value) else {
                    return vec![Inbound::Unrecognised(format!("{text};").into_bytes())];
                };
                let mut seen = vec![Inbound::Observation(Observation::ReceiverSignal(rx, v))];
                if rx == Receiver::Main {
                    seen.push(Inbound::Observation(Observation::Signal(v)));
                }
                return seen;
            }
            // `OM0<m>`: the operating mode of the main band (the PC command reference, OM). It has
            // no `MD`, `FR` or `FT`, and the levels and front end have other forms here.
            if let Some(code) = text.strip_prefix("OM0").filter(|c| c.len() == 1) {
                let mode = code.bytes().next().and_then(|c| self.desc.code_mode(c));
                return vec![mode.map_or_else(
                    || Inbound::Unrecognised(format!("{text};").into_bytes()),
                    |m| Inbound::Observation(Observation::Mode(m)),
                )];
            }
            if matches!(
                text.get(..2),
                Some("MD" | "FR" | "FT" | "AG" | "RG" | "MG" | "ML" | "PC" | "KS" | "RA" | "PA")
            ) {
                return vec![Inbound::Unrecognised(format!("{text};").into_bytes())];
            }
        }
        if let Some(rest) = text.strip_prefix("IF") {
            return self
                .decode_if(rest)
                .unwrap_or_else(|| vec![Inbound::Unrecognised(format!("{text};").into_bytes())]);
        }
        let observation = match (text.get(..2), text.get(2..)) {
            (Some("FA"), Some(digits)) if digits.len() == 11 => {
                parse_digits(digits).map(|hz| Observation::Frequency(Vfo::A, Hz(hz)))
            }
            (Some("FB"), Some(digits)) if digits.len() == 11 => {
                parse_digits(digits).map(|hz| Observation::Frequency(Vfo::B, Hz(hz)))
            }
            (Some("MD"), Some(code)) if code.len() == 1 => code
                .bytes()
                .next()
                .and_then(|c| self.desc.code_mode(c))
                .map(Observation::Mode),
            // TS-870S (manual PDF p. 100, format 22): `SMnnnn`, 0000-0030, no leading P1.
            (Some("SM"), Some(rest)) if self.nnn_forms() && rest.len() == 4 => parse_digits(rest)
                .and_then(|v| u16::try_from(v).ok())
                .map(Observation::Signal),
            (Some("SM"), Some(rest)) if rest.len() == 5 && rest.starts_with('0') => rest
                .get(1..)
                .and_then(parse_digits)
                .and_then(|v| u16::try_from(v).ok())
                .map(Observation::Signal),
            (Some("ID"), Some(digits)) if digits.len() == 3 => parse_digits(digits)
                .and_then(|v| u16::try_from(v).ok())
                .map(Observation::ModelId),
            (Some("FR"), Some(vfo @ ("0" | "1"))) => Some(Observation::RxVfo(vfo_of(vfo))),
            (Some("FT"), Some(vfo @ ("0" | "1"))) => Some(Observation::TxVfo(vfo_of(vfo))),
            (Some("RT"), Some(flag @ ("0" | "1"))) => Some(Observation::Rit(*flag == *"1")),
            (Some("XT"), Some(flag @ ("0" | "1"))) => Some(Observation::Xit(*flag == *"1")),
            (Some(name @ ("RA" | "PA")), Some(digits)) => self.decode_front_end(name, digits),
            (Some("AN"), Some(digits)) => self.antenna_form().ok().and_then(|form| {
                let port = match (form, digits.as_bytes()) {
                    (AntennaForm::One, [p @ (b'1' | b'2')]) => p - b'0',
                    (AntennaForm::Three, [p @ (b'0' | b'1'), b'0' | b'1', b'0' | b'1']) => {
                        p - b'0' + 1
                    }
                    (AntennaForm::ThreeFromOne, [p @ (b'1' | b'2'), b'0' | b'1', b'0' | b'1']) => {
                        p - b'0'
                    }
                    // `AN0p1p2p3p4;`: the main band's answer only.
                    (
                        AntennaForm::Four,
                        [b'0', b'0', p @ b'1'..=b'4', b'0' | b'1', b'0' | b'1'],
                    ) => p - b'0',
                    _ => return None,
                };
                Some(Observation::Level(Level::Antenna, u16::from(port)))
            }),
            (Some("TN"), Some(digits)) if digits.len() == 2 => self
                .tone_chart()
                .zip(parse_digits(digits))
                .and_then(|(chart, n)| chart.get(usize::try_from(n).ok()?))
                .map(|tenths| Observation::CtcssTone(*tenths)),
            (Some(name), Some(digits)) => {
                decode_level(name, digits, self.dialect, self.monitor_max())
            }
            _ => None,
        };
        vec![match observation {
            Some(value) => Inbound::Observation(value),
            None => Inbound::Unrecognised(format!("{text};").into_bytes()),
        }]
    }

    // [@ANCHOR: radioctl_kenwood_engine_encode_ts440]
    /// The operations whose wire form differs in the older dialects (TS-440S: IC-10 manual, printed
    /// pages 13 to 29; TS-450S and TS-690S: their external-control manual, pages 8 to 18): `None`
    /// where the classic form is also theirs.
    fn encode_ts440(&mut self, op: &Op) -> Option<Result<Request, RigError>> {
        let none = ReplyKind::None;
        Some(match op {
            // `MD` has no read form: the mode is P9 of `IF`.
            Op::GetMode => Ok(Self::command(
                "IF;".into(),
                ReplyKind::Observation(Field::Mode),
            )),
            // `FT` has no read form: the transmit VFO follows from `IF` (split and P10).
            Op::GetTxVfo => Ok(Self::command(
                "IF;".into(),
                ReplyKind::Observation(Field::TxVfo),
            )),
            // TS-440S: `FN0` selects VFO A and `SP` sets split on or off. TS-450S and TS-690S: `FR0`
            // then `FT` (set only). Neither can be read back but by `IF`.
            Op::SetSplit(on) if self.fn_sp => {
                Ok(Self::command(format!("FN0;SP{};", u8::from(*on)), none))
            }
            Op::SetSplit(on) => Ok(Self::command(format!("FR0;FT{};", u8::from(*on)), none)),
            // `AI` has one parameter digit (page 13): 1 for on.
            Op::SetTransceive(on) => {
                self.transceive = *on;
                Ok(Self::command(format!("AI{};", u8::from(*on)), none))
            }
            // `RU` and `RD` carry no parameter and move the RIT by an unstated step, so an exact
            // offset cannot be set; there is no `SM`, level or `KY` either.
            Op::SetRitOffset(_)
            | Op::GetSignal
            | Op::GetLevel(_)
            | Op::SetLevel(..)
            | Op::StopCw => Err(Self::unsupported("not in the TS-440S command set")),
            _ => return None,
        })
    }

    // [@ANCHOR: radioctl_kenwood_engine_encode_ts990]
    /// The operations whose wire form differs in the TS-990S dialect (PC command reference, `OM`
    /// PDF page 45): the mode is `OM0;` and `OM0<m>;`; there is no `MD`, `FR`, `FT` or level
    /// form the engine can use (`KY` follows the description's `[kenwood.ky]` block). `None` where the classic form is also the TS-990S form.
    fn encode_ts990(&self, op: &Op) -> Option<Result<Request, RigError>> {
        // The antenna connector (`AN0`, PDF p. 4) is the one level this dialect has.
        if matches!(
            op,
            Op::GetLevel(Level::Antenna) | Op::SetLevel(Level::Antenna, _)
        ) {
            return None;
        }
        Some(match op {
            Op::GetMode => Ok(Self::command(
                "OM0;".into(),
                ReplyKind::Observation(Field::Mode),
            )),
            Op::SetMode(mode) => self
                .desc
                .mode_code(*mode)
                .map(|code| Self::command(format!("OM0{};", char::from(code)), ReplyKind::None))
                .ok_or_else(|| Self::unsupported("mode not in the description")),
            // `CB`, Operating Band (PDF p. 12): P1 0 Main, 1 Sub; the band later commands act on.
            Op::SelectReceiver(rx) => Ok(Self::command(
                format!("CB{};", u8::from(*rx == Receiver::Sub)),
                ReplyKind::None,
            )),
            Op::GetReceiver => Ok(Self::command(
                "CB;".into(),
                ReplyKind::Observation(Field::Receiver),
            )),
            // `FA`/`FB` (PDF p. 29) and `SM0`/`SM1` (PDF p. 54): a band's frequency and S-meter.
            Op::GetReceiverFrequency(rx) => Ok(Self::command(
                if *rx == Receiver::Sub { "FB;" } else { "FA;" }.into(),
                ReplyKind::Observation(Field::ReceiverFrequency(*rx)),
            )),
            Op::GetReceiverSignal(rx) => Ok(Self::command(
                format!("SM{};", u8::from(*rx == Receiver::Sub)),
                ReplyKind::Observation(Field::ReceiverSignal(*rx)),
            )),
            // The sub band is a second receiver, `SP` starts a split-frequency setting and the
            // transmit state is not in `IF`: none of these is a VFO B, a split flag or a read of PTT.
            Op::GetTxVfo
            | Op::SetSplit(_)
            | Op::GetSplit
            | Op::GetPtt
            | Op::GetLevel(_)
            | Op::SetLevel(..)
            | Op::SetTxReceiver(_)
            | Op::GetTxReceiver
            | Op::SetDualWatch(_)
            | Op::GetDualWatch => Err(Self::unsupported("not in the TS-990S command set")),
            _ => return None,
        })
    }

    // [@ANCHOR: radioctl_kenwood_engine_decode_front_end]
    /// An `RA` (attenuator: `P1P1` then an always-zero `P2P2`) or `PA` (preamplifier: `P1` then an
    /// always-zero `P2`) answer, mapped to a level by the description's steps.
    fn decode_front_end(&self, name: &str, digits: &str) -> Option<Observation> {
        let (level, width) = if name == "RA" {
            (Level::Attenuator, 2)
        } else {
            (Level::Preamp, 1)
        };
        if !(digits.len() == width || digits.len() == 2 * width) {
            return None;
        }
        let step = u8::try_from(parse_digits(digits.get(..width)?)?).ok()?;
        attenuation::value_of(&self.desc, level, step).map(|v| Observation::Level(level, v))
    }

    // [@ANCHOR: radioctl_kenwood_engine_front_end_set]
    /// The set command for the attenuator (`RA01;`) or preamplifier (`PA1;`).
    fn front_end_set(&self, level: Level, value: u16) -> Result<Request, RigError> {
        let step = attenuation::step_of(&self.desc, level, value)?;
        let text = if level == Level::Attenuator {
            format!("RA{step:02};")
        } else {
            format!("PA{step};")
        };
        Ok(Self::command(text, ReplyKind::None))
    }

    // [@ANCHOR: radioctl_kenwood_engine_decode_if]
    /// The observations in an `IF` answer (without `IF` and `;`): 35 characters, laid out as the
    /// module note says. `None` when the length or a field is wrong.
    fn decode_if(&self, body: &str) -> Option<Vec<Inbound>> {
        // The R-5000's answer is five characters shorter (Hamlib `if_len` 32 against 37): the
        // five missing characters are taken to follow the frequency, and the rest to be laid out
        // as the TS-440S's from there on.
        let widened;
        let body = if self.r5000 && body.len() == 30 && body.is_ascii() {
            widened = format!("{}00000{}", &body[..11], &body[11..]);
            widened.as_str()
        } else {
            body
        };
        let field = |from: usize, to: usize| body.get(from..to);
        if body.len() != 35 || !body.is_ascii() {
            return None;
        }
        let frequency = parse_digits(field(0, 11)?)?;
        let offset = parse_if_offset(field(11, 21)?)?;
        let flag = |at: usize| match field(at, at + 1) {
            Some("0") => Some(false),
            Some("1") => Some(true),
            _ => None,
        };
        let (rit, xit, tx, split) = (flag(21)?, flag(22)?, flag(26)?, flag(30)?);
        let mode = field(27, 28)?
            .bytes()
            .next()
            .and_then(|c| self.desc.code_mode(c))?;
        if self.ts990 {
            // TS-990S: P1 is the main band's frequency (what `FA` sets), P8 (transmit) and P10 are
            // always 0 and so are not read, and the sub band is a second receiver, not a VFO B.
            return Some(
                [
                    Observation::Frequency(Vfo::A, Hz(frequency)),
                    Observation::Mode(mode),
                    Observation::Rit(rit),
                    Observation::Xit(xit),
                    Observation::RitOffset(offset),
                ]
                .into_iter()
                .map(Inbound::Observation)
                .collect(),
            );
        }
        let mut out = Vec::new();
        // P10 is the receive VFO (`FR`): the frequency is that VFO's. The transmit VFO is not in
        // `IF`; it is the other VFO when the split flag is set and the same one otherwise (`FT;`
        // reads it directly).
        let receive = match field(28, 29)? {
            "0" => Some(Vfo::A),
            "1" => Some(Vfo::B),
            _ => None,
        };
        if let Some(vfo) = receive {
            out.push(Observation::Frequency(vfo, Hz(frequency)));
            out.push(Observation::RxVfo(vfo));
            out.push(Observation::TxVfo(if split { vfo.other() } else { vfo }));
        }
        out.extend([
            Observation::Mode(mode),
            Observation::Ptt(tx),
            Observation::Rit(rit),
            Observation::Xit(xit),
            Observation::RitOffset(offset),
            Observation::Split(split),
        ]);
        Some(out.into_iter().map(Inbound::Observation).collect())
    }
}

// [@ANCHOR: radioctl_kenwood_vfo_of]
/// The VFO named by an `FR`/`FT` digit (`0` is A).
fn vfo_of(digit: &str) -> Vfo {
    if digit == "1" {
        Vfo::B
    } else {
        Vfo::A
    }
}

/// How a level is written on the wire: the command, whether a leading `0` (main receiver)
/// follows it, and the largest value.
// [@ANCHOR: radioctl_kenwood_level_wire_struct]
struct LevelWire {
    name: &'static str,
    main_digit: bool,
    min: u16,
    max: u16,
}

// [@ANCHOR: radioctl_kenwood_ts2000_gt]
/// The `GT` value sent for an AGC speed: 0 off, 1 fast, 2 mid, 3 slow.
pub(crate) fn ts2000_gt(speed: u16) -> Option<u8> {
    match speed {
        0 => Some(0),
        1 => Some(17),
        2 => Some(10),
        3 => Some(4),
        _ => None,
    }
}

// [@ANCHOR: radioctl_kenwood_level_wire]
/// The wire form of a level. Ranges are the intersection of the TS-2000 and TS-590 guides.
fn level_wire(level: Level, dialect: KenwoodDialect) -> LevelWire {
    // TS-870S (instruction manual, appendix D, PDF pp. 90-91 formats 31, 42, 46, 47; command
    // pages 95 AG, 97 KS, 98 MG and ML, 99 PC, 100 RG): `nnn` with no leading `0` on AG, gains and
    // monitor 000-255, KS 001-100, PC 010-100. Unverified on a radio.
    let nnn = matches!(dialect, KenwoodDialect::Ts870 | KenwoodDialect::Ts570);
    let (name, main_digit, min, max) = match level {
        Level::AfGain if nnn => ("AG", false, 0, 255),
        Level::MicGain if dialect == KenwoodDialect::Ts870 => ("MG", false, 0, 255),
        Level::MonitorLevel if dialect == KenwoodDialect::Ts870 => ("ML", false, 0, 255),
        Level::KeyerSpeed if dialect == KenwoodDialect::Ts870 => ("KS", false, 1, 100),
        Level::RfPower if dialect == KenwoodDialect::Ts870 => ("PC", false, 10, 100),
        // TS-570 (its manual, PDF p. 79 formats 31, 42, 47; AG p. 81, KS p. 83, MG p. 84, PC and
        // RG p. 85): MG 000-100, KS 010-060, PC 005-100 (the guide's own ranges, which the
        // classic table shares); the TS-570 has no ML command.
        Level::MicGain | Level::KeyerSpeed | Level::RfPower if dialect == KenwoodDialect::Ts570 => {
            match level {
                Level::MicGain => ("MG", false, 0, 100),
                Level::KeyerSpeed => ("KS", false, 10, 60),
                _ => ("PC", false, 5, 100),
            }
        }
        Level::MonitorLevel if dialect == KenwoodDialect::Ts570 => ("", false, 0, 0),
        Level::AfGain => ("AG", true, 0, 255),
        Level::RfGain => ("RG", false, 0, 255),
        Level::MicGain => ("MG", false, 0, 100),
        Level::MonitorLevel => ("ML", false, 0, 9),
        Level::KeyerSpeed => ("KS", false, 10, 60),
        Level::RfPower => ("PC", false, 5, 100),
        // Not read through this table: the attenuator and preamplifier have their own two-digit
        // and one-digit forms (`front_end_command`); the names are kept for `decode`.
        Level::Attenuator => ("RA", false, 0, 0),
        Level::Preamp => ("PA", false, 0, 0),
        // Receiver-board levels with no Kenwood command; the encoder refuses both first.
        Level::Dither | Level::Preselector | Level::Antenna | Level::Squelch | Level::Agc => {
            ("", false, 0, 0)
        }
    };
    LevelWire {
        name,
        main_digit,
        min,
        max,
    }
}

// [@ANCHOR: radioctl_kenwood_decode_level]
/// A level answer: the command name and its digits (`AG0128` is name `AG`, digits `0128`).
fn decode_level(
    name: &str,
    digits: &str,
    dialect: KenwoodDialect,
    monitor_max: u16,
) -> Option<Observation> {
    let level = [
        Level::AfGain,
        Level::RfGain,
        Level::MicGain,
        Level::MonitorLevel,
        Level::KeyerSpeed,
        Level::RfPower,
    ]
    .into_iter()
    .find(|l| level_wire(*l, dialect).name == name)?;
    let mut wire = level_wire(level, dialect);
    if level == Level::MonitorLevel {
        wire.max = monitor_max;
    }
    let number = if wire.main_digit {
        digits.strip_prefix('0')?
    } else {
        digits
    };
    if number.len() != 3 {
        return None;
    }
    let value = u16::try_from(parse_digits(number)?)
        .ok()
        .filter(|value| *value <= wire.max)?;
    Some(Observation::Level(level, value))
}

// [@ANCHOR: radioctl_kenwood_parse_if_offset]
/// The RIT/XIT offset in the 10 characters that hold P2 and P3 of an `IF` answer: the sign nearest
/// the end, then 4 or 5 digits to the end.
pub fn parse_if_offset(region: &str) -> Option<i16> {
    let at = region.rfind(['+', '-'])?;
    let digits = region.get(at + 1..)?;
    if !(4..=5).contains(&digits.len()) || at < 4 {
        return None;
    }
    let magnitude = i16::try_from(parse_digits(digits)?).ok()?;
    Some(if region.get(at..=at) == Some("-") {
        -magnitude
    } else {
        magnitude
    })
}

impl ProtocolEngine for KenwoodEngine {
    fn description(&self) -> &RigDescription {
        &self.desc
    }

    // [@ANCHOR: radioctl_kenwood_engine_encode]
    fn encode(&mut self, op: &Op) -> Result<Request, RigError> {
        if !self.desc.capabilities.has(op.required_capability()) {
            return Err(Self::unsupported("capability not in the rig description"));
        }
        if self.older {
            if let Some(result) = self.encode_ts440(op) {
                return result;
            }
        }
        if self.ts990 {
            if let Some(result) = self.encode_ts990(op) {
                return result;
            }
        }
        if let Some(result) = self.encode_repeater(op) {
            return result;
        }
        if let Some(result) = self.encode_ts2000_receive(op) {
            return result;
        }
        let none = ReplyKind::None;
        let request = match op {
            Op::GetFrequency(Vfo::A) if self.if_frequency => Self::command(
                "IF;".into(),
                ReplyKind::Observation(Field::Frequency(Vfo::A)),
            ),
            Op::GetFrequency(vfo) => {
                let name = if *vfo == Vfo::A { "FA" } else { "FB" };
                Self::command(
                    format!("{name};"),
                    ReplyKind::Observation(Field::Frequency(*vfo)),
                )
            }
            Op::SetFrequency(vfo, hz) => {
                if hz.0 > MAX_HZ {
                    return Err(Self::unsupported("frequency above 11 digits"));
                }
                let name = if *vfo == Vfo::A { "FA" } else { "FB" };
                Self::command(format!("{name}{:011};", hz.0), none)
            }
            Op::GetMode => Self::command("MD;".into(), ReplyKind::Observation(Field::Mode)),
            Op::SetMode(mode) => {
                let code = self
                    .desc
                    .mode_code(*mode)
                    .ok_or_else(|| Self::unsupported("mode not in the description"))?;
                Self::command(format!("MD{};", char::from(code)), none)
            }
            Op::SetPtt(true) => Self::command("TX;".into(), none),
            Op::SetPtt(false) => Self::command("RX;".into(), none),
            Op::GetSignal => Self::command(
                if self.nnn_forms() { "SM;" } else { "SM0;" }.into(),
                ReplyKind::Observation(Field::Signal),
            ),
            // AI2 (extended format) is the "on" of both guides; AI1 and AI3, the old format, are
            // refused by the TS-2000 and are not offered by the TS-590.
            Op::SetTransceive(on) => {
                self.transceive = *on;
                Self::command(format!("AI{};", if *on { 2 } else { 0 }), none)
            }
            Op::SetPowerState(on) => crate::ps_power::set(*on),
            Op::GetPowerState => crate::ps_power::read(),
            Op::GetPtt => Self::command("IF;".into(), ReplyKind::Observation(Field::Ptt)),
            Op::GetSplit => Self::command("IF;".into(), ReplyKind::Observation(Field::Split)),
            Op::GetTxVfo => Self::command("FT;".into(), ReplyKind::Observation(Field::TxVfo)),
            Op::GetRit => Self::command("IF;".into(), ReplyKind::Observation(Field::Rit)),
            Op::GetXit => Self::command("IF;".into(), ReplyKind::Observation(Field::Xit)),
            Op::GetRitOffset => {
                Self::command("IF;".into(), ReplyKind::Observation(Field::RitOffset))
            }
            Op::SetSplit(on) => Self::command(format!("FR0;FT{};", u8::from(*on)), none),
            Op::SetRit(on) => Self::command(format!("RT{};", u8::from(*on)), none),
            Op::SetXit(on) => Self::command(format!("XT{};", u8::from(*on)), none),
            Op::SetRitOffset(hz) => {
                if hz.unsigned_abs() > MAX_OFFSET_HZ {
                    return Err(Self::unsupported("RIT offset beyond 9999 Hz"));
                }
                // Clear, then move by the whole offset: the guides do not say whether RU/RD's
                // five digits are a delta or a target, and from zero the two are the same.
                let step = match hz {
                    0 => String::new(),
                    h if *h > 0 => format!("RU{:05};", h.unsigned_abs()),
                    h => format!("RD{:05};", h.unsigned_abs()),
                };
                Self::command(format!("RC;{step}"), none)
            }
            Op::GetLevel(Level::Dither | Level::Preselector)
            | Op::SetLevel(Level::Dither | Level::Preselector, _) => {
                return Err(Self::unsupported("no such level on this rig"));
            }
            Op::GetLevel(Level::Antenna) => {
                let form = self.antenna_form()?;
                Self::command(
                    if form == AntennaForm::Four {
                        "AN0;"
                    } else {
                        "AN;"
                    }
                    .into(),
                    ReplyKind::Observation(Field::Level(Level::Antenna)),
                )
            }
            Op::SetLevel(Level::Antenna, port) => {
                let text = match (self.antenna_form()?, port) {
                    (AntennaForm::One, 1 | 2) => format!("AN{port};"),
                    // P1 0 or 1, P2 and P3 9 (no change): the receive antenna and the drive
                    // output are left alone.
                    (AntennaForm::Three, 1 | 2) => format!("AN{}99;", port - 1),
                    (AntennaForm::ThreeFromOne, 1 | 2) => format!("AN{port}99;"),
                    (AntennaForm::Four, 1..=4) => format!("AN00{port}99;"),
                    _ => return Err(Self::unsupported("no such antenna port on this model")),
                };
                Self::command(text, none)
            }
            Op::GetLevel(level @ (Level::Attenuator | Level::Preamp)) => {
                attenuation::step_of(&self.desc, *level, 0)?;
                let name = level_wire(*level, self.dialect).name;
                Self::command(
                    format!("{name};"),
                    ReplyKind::Observation(Field::Level(*level)),
                )
            }
            Op::SetLevel(level @ (Level::Attenuator | Level::Preamp), value) => {
                return self.front_end_set(*level, *value);
            }
            Op::GetLevel(Level::MonitorLevel) | Op::SetLevel(Level::MonitorLevel, _)
                if self.dialect == KenwoodDialect::Ts570 =>
            {
                return Err(Self::unsupported("no ML command on the TS-570"));
            }
            Op::GetLevel(level) => {
                let wire = level_wire(*level, self.dialect);
                let digit = if wire.main_digit { "0" } else { "" };
                Self::command(
                    format!("{}{digit};", wire.name),
                    ReplyKind::Observation(Field::Level(*level)),
                )
            }
            Op::SetLevel(level, value) => {
                let mut wire = level_wire(*level, self.dialect);
                if *level == Level::MonitorLevel {
                    wire.max = self.monitor_max();
                }
                if *value < wire.min || *value > wire.max {
                    return Err(Self::unsupported("level outside the range of the guides"));
                }
                let digit = if wire.main_digit { "0" } else { "" };
                Self::command(format!("{}{digit}{value:03};", wire.name), none)
            }
            Op::GetModelId => Self::command("ID;".into(), ReplyKind::Observation(Field::ModelId)),
            // `KY` is used only on a model whose manual documents it, in the form, width, character
            // table and stop that manual gives (`KyParams`, one `[kenwood.ky]` block and fact per
            // description); every other model refuses with "not supported". `KY;` (is there room
            // in the buffer) is not sent: a message is one field of at most the model's width, and
            // a full buffer is an error from the rig ("KY" in the TS-480, TS-590 and TS-990 guides).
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
            _ => {
                return Err(Self::unsupported("not implemented for the Kenwood engine"));
            }
        };
        Ok(request)
    }

    // [@ANCHOR: radioctl_kenwood_engine_encode_stages]
    fn encode_stages(&mut self, op: &Op) -> Result<Option<Vec<Stage>>, RigError> {
        if !matches!(op, Op::SetPowerState(true)) {
            return Ok(None);
        }
        if !self.desc.capabilities.has(op.required_capability()) {
            return Err(Self::unsupported("capability not in the rig description"));
        }
        Ok(Some(crate::ps_power::on_stages(
            Duration::from_millis(250),
            1,
            Duration::ZERO,
        )))
    }

    // [@ANCHOR: radioctl_kenwood_engine_feed]
    fn feed(&mut self, bytes: &[u8], now: Duration) -> Vec<Inbound> {
        self.tokenizer
            .feed(bytes, now)
            .into_iter()
            .flat_map(|token| match token {
                Token::Command(text) => match self.decode_tone_flag(&text) {
                    Some(done) => done,
                    None => self.decode(&text),
                },
                Token::Junk(junk) => vec![Inbound::Unrecognised(junk)],
            })
            .collect()
    }

    // [@ANCHOR: radioctl_kenwood_engine_link_restored]
    fn link_restored(&mut self) -> Vec<Request> {
        // A half frame from the old link must not be joined to the new link's first bytes.
        self.tokenizer = Tokenizer::default();
        if !self.transceive {
            return Vec::new();
        }
        // The rig forgot its auto-information with the link: turn it on again.
        match self.encode(&Op::SetTransceive(true)) {
            Ok(request) => vec![request],
            Err(_) => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: radioctl_kenwood_token]
    // Tests [@ANCHOR: radioctl_kenwood_tokenizer]
    // Tests [@ANCHOR: radioctl_kenwood_kenwood_engine]
    // Tests [@ANCHOR: radioctl_kenwood_level_wire_struct]
    use super::*;
    use radioctl_core::capability::{Capability, CapabilitySet};
    use radioctl_core::units::{Level, Mode};

    const T0: Duration = Duration::from_secs(1);

    fn engine() -> KenwoodEngine {
        KenwoodEngine::new(RigDescription::ts2000()).expect("engine")
    }

    // Tests [@ANCHOR: radioctl_kenwood_parse_digits]
    #[test]
    fn digits_only() {
        assert_eq!(parse_digits("00014074000"), Some(14_074_000));
        assert_eq!(parse_digits("+1"), None);
        assert_eq!(parse_digits(""), None);
        assert_eq!(parse_digits("1 2"), None);
        assert_eq!(parse_digits("1234567890123456789"), None);
    }

    // Tests [@ANCHOR: radioctl_kenwood_tokenizer_feed]
    #[test]
    fn tokenizer_splits_joins_and_flags_junk() {
        let mut tok = Tokenizer::default();
        assert!(tok.feed(b"FA0001", T0).is_empty());
        assert_eq!(
            tok.feed(b"4074000;MD2;", T0),
            vec![
                Token::Command("FA00014074000".into()),
                Token::Command("MD2".into())
            ]
        );
        assert_eq!(
            tok.feed(&[0x01, b';'], T0),
            vec![Token::Junk(vec![0x01, b';'])]
        );
        assert_eq!(tok.feed(b";", T0), vec![Token::Junk(vec![b';'])]);
        assert!(tok.feed(b"FA", T0).is_empty());
        let later = T0 + PARTIAL_FRAME_TIMEOUT + Duration::from_millis(1);
        assert_eq!(
            tok.feed(b"MD2;", later),
            vec![Token::Junk(b"FA".to_vec()), Token::Command("MD2".into())]
        );
        let flood = vec![b'A'; MAX_PENDING + 1];
        assert!(matches!(
            tok.feed(&flood, later).as_slice(),
            [Token::Junk(_)]
        ));
    }

    // Tests [@ANCHOR: radioctl_kenwood_engine_new]
    #[test]
    fn engine_refuses_a_civ_description() {
        let err = KenwoodEngine::new(RigDescription::ic7300()).expect_err("must refuse");
        assert_eq!(err.kind, ErrorKind::Unsupported);
    }

    // Tests [@ANCHOR: radioctl_kenwood_engine_encode]
    // Tests [@ANCHOR: radioctl_kenwood_engine_ky]
    #[test]
    fn encode_matches_the_ts2000_commands() {
        let mut engine = engine();
        let get = engine.encode(&Op::GetFrequency(Vfo::A)).expect("get");
        assert_eq!(get.bytes, b"FA;");
        let set = engine
            .encode(&Op::SetFrequency(Vfo::B, Hz(7_040_000)))
            .expect("set");
        assert_eq!(set.bytes, b"FB00007040000;");
        assert_eq!(set.reply, ReplyKind::None);
        assert_eq!(
            engine.encode(&Op::SetMode(Mode::Usb)).expect("mode").bytes,
            b"MD2;"
        );
        assert_eq!(engine.encode(&Op::SetPtt(true)).expect("tx").bytes, b"TX;");
        assert_eq!(engine.encode(&Op::SetPtt(false)).expect("rx").bytes, b"RX;");
        assert_eq!(engine.encode(&Op::GetSignal).expect("sm").bytes, b"SM0;");
        assert_eq!(
            engine.encode(&Op::SetTransceive(true)).expect("ai").bytes,
            b"AI2;"
        );
        assert!(
            engine.encode(&Op::GetPtt).is_err(),
            "the built-in lacks ReadPtt"
        );
        assert!(engine.encode(&Op::SendCw("cq".into())).is_err());
        assert_eq!(
            engine.encode(&Op::StopCw).expect_err("no send-cw").kind,
            ErrorKind::Unsupported,
            "no Kenwood description carries send-cw"
        );
        // A description that records a documented KY (here the TS-590 form) encodes it.
        let mut with_cw = RigDescription::ts2000();
        let mut list: Vec<_> = with_cw.capabilities.iter().collect();
        list.push(Capability::SendCw);
        with_cw.capabilities = CapabilitySet::of(&list);
        // Without a `ky` record the capability alone does not make KY reachable.
        let mut engine = KenwoodEngine::new(with_cw.clone()).expect("engine");
        assert!(engine.encode(&Op::SendCw("cq".into())).is_err());
        assert!(engine.encode(&Op::StopCw).is_err());
        if let Some(k) = with_cw.kenwood.as_mut() {
            k.ky = Some(radioctl_core::description::KyParams {
                form: radioctl_core::description::KyForm::Padded,
                width: 24,
                lowercase: true,
                at_sign: true,
                stop: radioctl_core::description::KyStop::Ky0,
            });
        }
        let mut engine = KenwoodEngine::new(with_cw).expect("engine");
        assert_eq!(engine.encode(&Op::StopCw).expect("stop").bytes, b"KY0;");
        assert_eq!(
            engine.encode(&Op::SendCw("cq".into())).expect("send").bytes,
            b"KY cq                      ;"
        );
        assert!(engine
            .encode(&Op::SetFrequency(Vfo::A, Hz(100_000_000_000)))
            .is_err());
    }

    // Tests [@ANCHOR: radioctl_kenwood_engine_feed]
    // Tests [@ANCHOR: radioctl_kenwood_engine_decode]
    #[test]
    fn feed_decodes_replies_and_refusals() {
        let mut engine = engine();
        assert_eq!(
            engine.feed(b"FA00014074000;MD2;SM00012;?;", T0),
            vec![
                Inbound::Observation(Observation::Frequency(Vfo::A, Hz(14_074_000))),
                Inbound::Observation(Observation::Mode(Mode::Usb)),
                Inbound::Observation(Observation::Signal(12)),
                Inbound::Nak,
            ]
        );
        assert!(matches!(
            engine.feed(b"FA123;", T0).as_slice(),
            [Inbound::Unrecognised(_)]
        ));
        assert!(matches!(
            engine.feed(b"MD8;", T0).as_slice(),
            [Inbound::Unrecognised(_)]
        ));
        assert_eq!(
            engine.feed(b"ID019;", T0),
            vec![Inbound::Observation(Observation::ModelId(19))]
        );
    }

    fn shipped(id: &str) -> RigDescription {
        let path = format!("{}/../../rigs/{id}.toml", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(path).expect("rig file");
        radioctl_core::rigfile::parse(&text)
            .expect("loads")
            .description
    }

    // Tests [@ANCHOR: radioctl_kenwood_engine_antenna_form]
    // Tests [@ANCHOR: radioctl_kenwood_antenna_form]
    // Tests [@ANCHOR: radioctl_kenwood_engine_encode]
    // Tests [@ANCHOR: radioctl_kenwood_engine_feed]
    #[test]
    fn the_ts480_and_ts590s_antenna_commands_follow_their_guides() {
        let mut ts480 = KenwoodEngine::new(shipped("kenwood-ts-480")).expect("ts480");
        assert_eq!(
            ts480
                .encode(&Op::GetLevel(Level::Antenna))
                .expect("get")
                .bytes,
            b"AN;"
        );
        assert_eq!(
            ts480
                .encode(&Op::SetLevel(Level::Antenna, 2))
                .expect("set")
                .bytes,
            b"AN2;"
        );
        assert!(ts480.encode(&Op::SetLevel(Level::Antenna, 3)).is_err());
        assert!(ts480.encode(&Op::SetLevel(Level::Antenna, 0)).is_err());
        assert_eq!(
            ts480.feed(b"AN2;", Duration::ZERO),
            vec![Inbound::Observation(Observation::Level(Level::Antenna, 2))]
        );
        assert!(matches!(
            ts480.feed(b"AN0;", Duration::ZERO)[0],
            Inbound::Unrecognised(_)
        ));

        let mut ts590s = KenwoodEngine::new(shipped("kenwood-ts-590s")).expect("ts590s");
        assert_eq!(
            ts590s
                .encode(&Op::SetLevel(Level::Antenna, 1))
                .expect("set")
                .bytes,
            b"AN099;"
        );
        assert_eq!(
            ts590s
                .encode(&Op::SetLevel(Level::Antenna, 2))
                .expect("set")
                .bytes,
            b"AN199;"
        );
        assert!(ts590s.encode(&Op::SetLevel(Level::Antenna, 3)).is_err());
        assert_eq!(
            ts590s.feed(b"AN101;", Duration::ZERO),
            vec![Inbound::Observation(Observation::Level(Level::Antenna, 2))]
        );
        assert!(matches!(
            ts590s.feed(b"AN2;", Duration::ZERO)[0],
            Inbound::Unrecognised(_)
        ));

        // The TS-990S: `AN0p1p2p3p4;`, ANT1 to ANT4 on the main band (PDF p. 4).
        let mut ts990 = KenwoodEngine::new(shipped("kenwood-ts-990s")).expect("ts990s");
        assert_eq!(
            ts990.encode(&Op::GetLevel(Level::Antenna)).unwrap().bytes,
            b"AN0;"
        );
        assert_eq!(
            ts990
                .encode(&Op::SetLevel(Level::Antenna, 4))
                .unwrap()
                .bytes,
            b"AN00499;"
        );
        assert!(ts990.encode(&Op::SetLevel(Level::Antenna, 5)).is_err());
        assert!(ts990.encode(&Op::SetLevel(Level::Antenna, 0)).is_err());
        assert!(ts990.encode(&Op::GetLevel(Level::AfGain)).is_err());
        assert_eq!(
            ts990.feed(b"AN00300;", Duration::ZERO),
            vec![Inbound::Observation(Observation::Level(Level::Antenna, 3))]
        );
        // The sub band's answer is not the main band's reading.
        assert!(matches!(
            ts990.feed(b"AN01300;", Duration::ZERO)[0],
            Inbound::Unrecognised(_)
        ));

        // The TS-590SG's own guide numbers the connectors 1 and 2.
        let mut sg = KenwoodEngine::new(shipped("kenwood-ts-590sg")).expect("ts590sg");
        assert_eq!(
            sg.encode(&Op::GetLevel(Level::Antenna)).unwrap().bytes,
            b"AN;"
        );
        assert_eq!(
            sg.encode(&Op::SetLevel(Level::Antenna, 1)).unwrap().bytes,
            b"AN199;"
        );
        assert_eq!(
            sg.encode(&Op::SetLevel(Level::Antenna, 2)).unwrap().bytes,
            b"AN299;"
        );
        assert!(sg.encode(&Op::SetLevel(Level::Antenna, 3)).is_err());
        assert_eq!(
            sg.feed(b"AN201;", Duration::ZERO),
            vec![Inbound::Observation(Observation::Level(Level::Antenna, 2))]
        );
        assert!(matches!(
            sg.feed(b"AN001;", Duration::ZERO)[0],
            Inbound::Unrecognised(_)
        ));

        // The TS-2000 takes the TS-480's form (instruction manual, appendix 21, `AN`, p. 116).
        let mut ts2000 = KenwoodEngine::new(shipped("kenwood-ts-2000")).expect("ts2000");
        assert_eq!(
            ts2000
                .encode(&Op::SetLevel(Level::Antenna, 2))
                .expect("set")
                .bytes,
            b"AN2;"
        );
        assert_eq!(
            ts2000.feed(b"AN1;", Duration::ZERO),
            vec![Inbound::Observation(Observation::Level(Level::Antenna, 1))]
        );

        // A model with no port count (the TS-870S) is refused.
        let mut other = KenwoodEngine::new(shipped("kenwood-ts-870s")).expect("ts870s");
        assert!(other.encode(&Op::GetLevel(Level::Antenna)).is_err());
    }

    // Tests [@ANCHOR: radioctl_kenwood_parse_if_offset]
    #[test]
    fn the_if_offset_is_found_in_both_layouts() {
        assert_eq!(parse_if_offset("0000+00150"), Some(150));
        assert_eq!(parse_if_offset("0000-00150"), Some(-150));
        assert_eq!(parse_if_offset("     -0120"), Some(-120));
        assert_eq!(parse_if_offset("     +0000"), Some(0));
        assert_eq!(parse_if_offset("0000 00150"), None);
        assert_eq!(parse_if_offset("+000000000"), None);
        assert_eq!(parse_if_offset("0000+001"), None);
    }

    // Tests [@ANCHOR: radioctl_kenwood_engine_decode_if]
    // Tests [@ANCHOR: radioctl_kenwood_engine_decode]
    #[test]
    fn an_if_answer_gives_frequency_mode_ptt_rit_xit_offset_and_split() {
        let mut e = KenwoodEngine::new(shipped("kenwood-ts-2000")).expect("engine");
        // P1 freq, P2 step, P3 offset, RIT, XIT, bank, channel, TX, mode, function, scan, split,
        // tone, tone number, P15.
        let answer = [
            "IF",
            "00014074000",
            "0000",
            "+00150",
            "1",
            "0",
            "0",
            "00",
            "1",
            "2",
            "0",
            "0",
            "1",
            "0",
            "00",
            "0",
            ";",
        ]
        .concat();
        assert_eq!(answer.len(), 38);
        assert_eq!(
            e.feed(answer.as_bytes(), T0),
            vec![
                Inbound::Observation(Observation::Frequency(Vfo::A, Hz(14_074_000))),
                Inbound::Observation(Observation::RxVfo(Vfo::A)),
                Inbound::Observation(Observation::TxVfo(Vfo::B)),
                Inbound::Observation(Observation::Mode(Mode::Usb)),
                Inbound::Observation(Observation::Ptt(true)),
                Inbound::Observation(Observation::Rit(true)),
                Inbound::Observation(Observation::Xit(false)),
                Inbound::Observation(Observation::RitOffset(150)),
                Inbound::Observation(Observation::Split(true)),
            ]
        );
        let mut e590 = KenwoodEngine::new(shipped("kenwood-ts-590sg")).expect("engine");
        let answer = [
            "IF",
            "00007074000",
            "     ",
            "-0120",
            "0",
            "1",
            "0",
            "00",
            "0",
            "2",
            "1",
            "0",
            "0",
            "0",
            "00",
            "0",
            ";",
        ]
        .concat();
        assert_eq!(answer.len(), 38);
        let seen = e590.feed(answer.as_bytes(), T0);
        assert!(seen.contains(&Inbound::Observation(Observation::RitOffset(-120))));
        assert!(seen.contains(&Inbound::Observation(Observation::Xit(true))));
        assert!(seen.contains(&Inbound::Observation(Observation::Frequency(
            Vfo::B,
            Hz(7_074_000)
        ))));
        assert!(matches!(
            e.feed(b"IF1234;", T0).as_slice(),
            [Inbound::Unrecognised(_)]
        ));
        let long = answer.replace(';', "0;");
        assert!(matches!(
            e590.feed(long.as_bytes(), T0).as_slice(),
            [Inbound::Unrecognised(_)]
        ));
    }

    // Tests [@ANCHOR: radioctl_kenwood_decode_level]
    // Tests [@ANCHOR: radioctl_kenwood_engine_monitor_max]
    #[test]
    fn the_ts_590sg_monitor_level_runs_to_20_the_ts_590s_to_9() {
        let mut sg = KenwoodEngine::new(shipped("kenwood-ts-590sg")).expect("engine");
        assert_eq!(
            sg.encode(&Op::SetLevel(Level::MonitorLevel, 20))
                .expect("encodes")
                .bytes,
            b"ML020;"
        );
        assert!(sg.encode(&Op::SetLevel(Level::MonitorLevel, 21)).is_err());
        assert_eq!(
            sg.feed(b"ML015;", T0),
            vec![Inbound::Observation(Observation::Level(
                Level::MonitorLevel,
                15
            ))]
        );
        assert!(matches!(
            sg.feed(b"ML021;", T0).as_slice(),
            [Inbound::Unrecognised(_)]
        ));
        let mut s = KenwoodEngine::new(shipped("kenwood-ts-590s")).expect("engine");
        assert!(s.encode(&Op::SetLevel(Level::MonitorLevel, 10)).is_err());
    }

    // Tests [@ANCHOR: radioctl_kenwood_decode_level]
    #[test]
    fn a_level_answer_above_the_guide_maximum_is_unrecognised() {
        let mut e = KenwoodEngine::new(shipped("kenwood-ts-590s")).expect("engine");
        for answer in [
            &b"AG0256;"[..],
            b"RG999;",
            b"MG101;",
            b"ML010;",
            b"KS061;",
            b"PC101;",
        ] {
            let out = e.feed(answer, T0);
            assert!(
                matches!(out.as_slice(), [Inbound::Unrecognised(_)]),
                "{answer:?} is above the guide's range: {out:?}"
            );
        }
        let out = e.feed(b"AG0255;", T0);
        assert_eq!(
            out,
            vec![Inbound::Observation(Observation::Level(Level::AfGain, 255))]
        );
    }

    // Tests [@ANCHOR: radioctl_kenwood_engine_encode]
    // Tests [@ANCHOR: radioctl_kenwood_level_wire]
    // Tests [@ANCHOR: radioctl_kenwood_decode_level]
    #[test]
    fn the_extended_commands_follow_the_command_guides() {
        let mut e = KenwoodEngine::new(shipped("kenwood-ts-590s")).expect("engine");
        let b = |e: &mut KenwoodEngine, op: Op| e.encode(&op).expect("encodes").bytes;
        assert_eq!(b(&mut e, Op::GetPtt), b"IF;");
        assert_eq!(b(&mut e, Op::GetModelId), b"ID;");
        assert_eq!(b(&mut e, Op::SetSplit(true)), b"FR0;FT1;");
        assert_eq!(b(&mut e, Op::SetSplit(false)), b"FR0;FT0;");
        assert_eq!(b(&mut e, Op::SetRit(true)), b"RT1;");
        assert_eq!(b(&mut e, Op::SetXit(false)), b"XT0;");
        assert_eq!(b(&mut e, Op::SetRitOffset(150)), b"RC;RU00150;");
        assert_eq!(b(&mut e, Op::SetRitOffset(-1200)), b"RC;RD01200;");
        assert_eq!(b(&mut e, Op::SetRitOffset(0)), b"RC;");
        assert_eq!(b(&mut e, Op::GetLevel(Level::AfGain)), b"AG0;");
        assert_eq!(b(&mut e, Op::SetLevel(Level::AfGain, 128)), b"AG0128;");
        assert_eq!(b(&mut e, Op::SetLevel(Level::MicGain, 100)), b"MG100;");
        assert_eq!(b(&mut e, Op::SetLevel(Level::KeyerSpeed, 18)), b"KS018;");
        assert_eq!(b(&mut e, Op::SetLevel(Level::RfPower, 5)), b"PC005;");
        assert!(e.encode(&Op::SetLevel(Level::MicGain, 101)).is_err());
        assert!(e.encode(&Op::SetLevel(Level::KeyerSpeed, 9)).is_err());
        assert!(e.encode(&Op::SetRitOffset(10_000)).is_err());
        for (answer, level, value) in [
            (&b"AG0128;"[..], Level::AfGain, 128),
            (b"RG250;", Level::RfGain, 250),
            (b"MG025;", Level::MicGain, 25),
            (b"ML005;", Level::MonitorLevel, 5),
            (b"KS018;", Level::KeyerSpeed, 18),
            (b"PC050;", Level::RfPower, 50),
        ] {
            assert_eq!(
                e.feed(answer, T0),
                vec![Inbound::Observation(Observation::Level(level, value))]
            );
        }
        for bad in [&b"AG128;"[..], b"RG0250;", b"MG;", b"ZZ012;"] {
            assert!(
                matches!(e.feed(bad, T0).as_slice(), [Inbound::Unrecognised(_)]),
                "{bad:?}"
            );
        }
        assert_eq!(
            e.feed(b"RT1;XT0;ID021;", T0),
            vec![
                Inbound::Observation(Observation::Rit(true)),
                Inbound::Observation(Observation::Xit(false)),
                Inbound::Observation(Observation::ModelId(21)),
            ]
        );
    }
}
