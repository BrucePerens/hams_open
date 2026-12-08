// SPDX-License-Identifier: AGPL-3.0-or-later
//! Every shipped rig's protocol engine driven with a sequence of arbitrary ops (reads and sets,
//! every op kind with arbitrary arguments) and an arbitrary reply after each, as the driver does.
//! Bytes 0-1 pick the rig; then each step is: op byte, 8 argument bytes, reply length byte, reply.
//! No input may panic. Complements `all_engines_reply`, which covers only seven read ops.
#![no_main]

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use libfuzzer_sys::fuzz_target;
use radioctl_core::description::RigDescription;
use radioctl_core::op::Op;
use radioctl_core::rigfile;
use radioctl_core::scope::{ScopeAction, ScopeAxis, ScopeSetting};
use radioctl_core::units::{
    Function, Hz, Level, Meter, Mode, Receiver, RepeaterShift, ToneMode, Vfo,
};
use radioctl_protocols::conformance::engine_for;

static RIGS: OnceLock<Vec<RigDescription>> = OnceLock::new();

const MODES: [Mode; 17] = [
    Mode::Lsb,
    Mode::Usb,
    Mode::Am,
    Mode::Cw,
    Mode::CwR,
    Mode::Rtty,
    Mode::RttyR,
    Mode::Fm,
    Mode::Wfm,
    Mode::Data,
    Mode::DataR,
    Mode::DStar,
    Mode::Sam,
    Mode::SamL,
    Mode::SamU,
    Mode::Psk,
    Mode::PskR,
];
const LEVELS: [Level; 12] = [
    Level::AfGain,
    Level::RfGain,
    Level::MicGain,
    Level::MonitorLevel,
    Level::KeyerSpeed,
    Level::RfPower,
    Level::Attenuator,
    Level::Preamp,
    Level::Dither,
    Level::Preselector,
    Level::Antenna,
    Level::AfGain,
];
const SETTINGS: [ScopeSetting; 13] = [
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
    ScopeSetting::Display,
];

fn vfo(b: u8) -> Vfo {
    if b & 1 == 0 {
        Vfo::A
    } else {
        Vfo::B
    }
}
fn rx(b: u8) -> Receiver {
    if b & 1 == 0 {
        Receiver::Main
    } else {
        Receiver::Sub
    }
}

/// Builds op number `kind` from the argument bytes.
fn make_op(kind: u8, a: &[u8; 8]) -> Op {
    let hz = Hz(u64::from_le_bytes(*a));
    let small = u16::from_le_bytes([a[1], a[2]]);
    let flag = a[0] & 1 == 1;
    let level = LEVELS[usize::from(a[3]) % LEVELS.len()];
    let meter = Meter::ALL[usize::from(a[3]) % Meter::ALL.len()];
    let function = if a[3] & 1 == 0 {
        Function::NoiseBlanker
    } else {
        Function::NoiseReduction
    };
    let setting = SETTINGS[usize::from(a[4]) % SETTINGS.len()];
    match kind % 62 {
        0 => Op::GetFrequency(vfo(a[0])),
        1 => Op::SetFrequency(vfo(a[0]), hz),
        2 => Op::GetMode,
        3 => Op::SetMode(MODES[usize::from(a[0]) % MODES.len()]),
        4 => Op::GetPtt,
        5 => Op::SetPtt(flag),
        6 => Op::GetSignal,
        7 => Op::GetPower,
        8 => Op::GetSquelch,
        9 => Op::SendCw(String::from_utf8_lossy(&a[..]).into_owned()),
        10 => Op::StopCw,
        11 => Op::SetTransceive(flag),
        12 => Op::GetSplit,
        13 => Op::GetTxVfo,
        14 => Op::SetSplit(flag),
        15 => Op::GetRit,
        16 => Op::SetRit(flag),
        17 => Op::GetXit,
        18 => Op::SetXit(flag),
        19 => Op::GetRitOffset,
        20 => Op::SetRitOffset(small as i16),
        21 => Op::GetFilterWidth,
        22 => Op::SetFilterWidth(hz),
        23 => Op::GetLevel(level),
        24 => Op::SetLevel(level, small),
        25 => Op::GetMemoryChannel,
        26 => Op::SetMemoryChannel(small),
        27 => Op::GetFunction(function),
        28 => Op::SetFunction(function, flag),
        29 => Op::GetSwr,
        30 => Op::GetMeter(meter),
        31 => Op::GetModelId,
        32 => Op::GetFirmware,
        33 => Op::GetPowerAmplifier,
        34 => Op::SetScopeOutput(flag),
        35 => Op::GetScopeOutput,
        36 => Op::SetScopeAxis(
            a[0],
            [
                ScopeAxis::Center,
                ScopeAxis::Fixed,
                ScopeAxis::ScrollCenter,
                ScopeAxis::ScrollFixed,
            ][usize::from(a[1]) % 4],
        ),
        37 => Op::GetScopeAxis(a[0]),
        38 => Op::SetScopeSpan(a[0], hz),
        39 => Op::GetScopeSpan(a[0]),
        40 => Op::SetScopeEdges(
            a[0],
            a[1],
            Hz(u64::from(u32::from_le_bytes([a[2], a[3], a[4], a[5]]))),
            Hz(u64::from(u16::from_le_bytes([a[6], a[7]]))),
        ),
        41 => Op::SetScopeReference(a[0], small as i16),
        42 => Op::GetScopeReference(a[0]),
        43 => Op::SetScopeSetting(a[0], setting, a[5]),
        44 => Op::GetScopeSetting(a[0], setting),
        45 => Op::ScopeAction(
            a[0],
            if flag {
                ScopeAction::ClearWaterfall
            } else {
                ScopeAction::MarkerShift
            },
        ),
        46 => Op::SelectReceiver(rx(a[0])),
        47 => Op::GetReceiver,
        48 => Op::GetReceiverFrequency(rx(a[0])),
        49 => Op::GetReceiverSignal(rx(a[0])),
        50 => Op::SetTxReceiver(rx(a[0])),
        51 => Op::GetTxReceiver,
        52 => Op::SetDualWatch(flag),
        53 => Op::GetDualWatch,
        54 => Op::GetRepeaterShift,
        55 => Op::SetRepeaterShift(
            [
                RepeaterShift::Simplex,
                RepeaterShift::Minus,
                RepeaterShift::Plus,
            ][usize::from(a[0]) % 3],
        ),
        56 => Op::GetRepeaterOffset,
        57 => Op::SetRepeaterOffset(hz),
        58 => Op::GetToneMode,
        59 => Op::SetToneMode(
            [ToneMode::Off, ToneMode::Tone, ToneMode::Tsql, ToneMode::Dcs][usize::from(a[0]) % 4],
        ),
        60 => Op::GetCtcssTone,
        _ => {
            if flag {
                Op::SetCtcssTone(small)
            } else {
                Op::SetDcsCode(small)
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let rigs = RIGS.get_or_init(|| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rigs");
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).expect("rigs dir") {
            let path = entry.expect("entry").path();
            if path.extension().is_some_and(|e| e == "toml") {
                let text = std::fs::read_to_string(&path).expect("read");
                out.push(rigfile::parse(&text).expect("shipped rig file").description);
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    });
    let [r0, r1, body @ ..] = data else {
        return;
    };
    let index = (usize::from(*r0) << 8 | usize::from(*r1)) % rigs.len();
    let Ok(mut engine) = engine_for(&rigs[index]) else {
        return;
    };
    let mut rest: &[u8] = body;
    let mut now = Duration::from_secs(5);
    while let [kind, a0, a1, a2, a3, a4, a5, a6, a7, len, tail @ ..] = rest {
        let args = [*a0, *a1, *a2, *a3, *a4, *a5, *a6, *a7];
        let cut = usize::from(*len).min(tail.len());
        let (reply, next) = tail.split_at(cut);
        rest = next;
        let op = make_op(*kind, &args);
        let _ = engine.encode(&op);
        let _ = engine.encode_lines(&op);
        let _ = engine.encode_stages(&op);
        let _ = engine.feed(reply, now);
        now += Duration::from_millis(u64::from(*len) * 40);
    }
});
