// SPDX-License-Identifier: AGPL-3.0-or-later
//! The names and bit positions of the `rigctld` text protocol: modes, VFOs, levels and functions.
//!
//! The names and the bit positions come from the `rigctl` man page and from what Hamlib 4.6.2's
//! `rigctld` and `rigctl` print (`\dump_state`, `--dump-caps`); the tests/integration/rigctl_oracle.rs
//! differential test reads the bits back through Hamlib's own client. Nothing here is copied from
//! Hamlib source.

use radioctl_core::description::{Family, RigDescription};
use radioctl_core::units::{Level, Mode, Vfo};

// [@ANCHOR: radioctl_d_names_mode_entry]
/// One mode in Hamlib's vocabulary.
struct ModeEntry {
    mode: Mode,
    name: &'static str,
    bit: u32,
    nominal_width_hz: u32,
}

const MODES: [ModeEntry; 15] = [
    ModeEntry {
        mode: Mode::Am,
        name: "AM",
        bit: 0,
        nominal_width_hz: 6000,
    },
    ModeEntry {
        mode: Mode::Cw,
        name: "CW",
        bit: 1,
        nominal_width_hz: 500,
    },
    ModeEntry {
        mode: Mode::Usb,
        name: "USB",
        bit: 2,
        nominal_width_hz: 2400,
    },
    ModeEntry {
        mode: Mode::Lsb,
        name: "LSB",
        bit: 3,
        nominal_width_hz: 2400,
    },
    ModeEntry {
        mode: Mode::Rtty,
        name: "RTTY",
        bit: 4,
        nominal_width_hz: 500,
    },
    ModeEntry {
        mode: Mode::Fm,
        name: "FM",
        bit: 5,
        nominal_width_hz: 15000,
    },
    ModeEntry {
        mode: Mode::Wfm,
        name: "WFM",
        bit: 6,
        nominal_width_hz: 230_000,
    },
    ModeEntry {
        mode: Mode::CwR,
        name: "CWR",
        bit: 7,
        nominal_width_hz: 500,
    },
    ModeEntry {
        mode: Mode::RttyR,
        name: "RTTYR",
        bit: 8,
        nominal_width_hz: 500,
    },
    ModeEntry {
        mode: Mode::DataR,
        name: "PKTLSB",
        bit: 10,
        nominal_width_hz: 3000,
    },
    ModeEntry {
        mode: Mode::Data,
        name: "PKTUSB",
        bit: 11,
        nominal_width_hz: 3000,
    },
    ModeEntry {
        mode: Mode::DStar,
        name: "D-STAR",
        bit: 24,
        nominal_width_hz: 6250,
    },
    ModeEntry {
        mode: Mode::Sam,
        name: "SAM",
        bit: 16,
        nominal_width_hz: 6000,
    },
    ModeEntry {
        mode: Mode::SamL,
        name: "SAL",
        bit: 17,
        nominal_width_hz: 6000,
    },
    ModeEntry {
        mode: Mode::SamU,
        name: "SAH",
        bit: 18,
        nominal_width_hz: 6000,
    },
];

// [@ANCHOR: radioctld_names_mode_from_hamlib]
/// The mode a Hamlib mode name stands for (case-insensitive).
pub fn mode_from_hamlib(name: &str) -> Option<Mode> {
    MODES
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| e.mode)
}

// [@ANCHOR: radioctld_names_mode_to_hamlib]
/// Hamlib's name for a mode.
pub fn mode_to_hamlib(mode: Mode) -> &'static str {
    MODES
        .iter()
        .find(|e| e.mode == mode)
        .map_or("NONE", |e| e.name)
}

// [@ANCHOR: radioctld_names_mode_mask]
/// The bit mask of a set of modes, as `\dump_state` writes it.
pub fn mode_mask(modes: &[Mode]) -> u64 {
    modes
        .iter()
        .filter_map(|m| MODES.iter().find(|e| e.mode == *m))
        .fold(0u64, |mask, e| mask | (1u64 << e.bit))
}

// [@ANCHOR: radioctld_names_mode_bit]
/// The single mask bit of one mode.
pub fn mode_bit(mode: Mode) -> u64 {
    mode_mask(&[mode])
}

// [@ANCHOR: radioctld_names_nominal_width]
/// A typical receive bandwidth for the mode, reported when the rig cannot tell its own.
pub fn nominal_width(mode: Mode) -> u32 {
    MODES
        .iter()
        .find(|e| e.mode == mode)
        .map_or(0, |e| e.nominal_width_hz)
}

// [@ANCHOR: radioctl_d_names_vfo_sel]
/// A VFO as a client names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VfoSel {
    /// `currVFO`: the VFO selected by `V`.
    Current,
    /// `VFOA`, `Main` or `MainA`.
    A,
    /// `VFOB` or `MainB`.
    B,
    /// `RX`: the receive VFO.
    Rx,
    /// `TX`: the transmit VFO (VFO B while split is on).
    Tx,
    /// A VFO Hamlib knows that radioctl rigs do not have (`VFOC`, `Sub`, `MEM`, ...).
    Absent,
}

const ABSENT_VFOS: [&str; 7] = ["VFOC", "SubA", "SubB", "Sub", "MEM", "Mem", "None"];

// [@ANCHOR: radioctld_names_parse_vfo]
/// The VFO a token names, if it is a VFO name at all (case-insensitive).
pub fn parse_vfo(token: &str) -> Option<VfoSel> {
    let is = |name: &str| token.eq_ignore_ascii_case(name);
    if is("currVFO") {
        Some(VfoSel::Current)
    } else if is("VFOA") || is("Main") || is("MainA") {
        Some(VfoSel::A)
    } else if is("VFOB") || is("MainB") {
        Some(VfoSel::B)
    } else if is("RX") {
        Some(VfoSel::Rx)
    } else if is("TX") {
        Some(VfoSel::Tx)
    } else if ABSENT_VFOS.iter().any(|n| is(n)) {
        Some(VfoSel::Absent)
    } else {
        None
    }
}

// [@ANCHOR: radioctld_names_vfo_name]
/// Hamlib's name for a VFO.
pub fn vfo_name(vfo: Vfo) -> &'static str {
    match vfo {
        Vfo::A => "VFOA",
        Vfo::B => "VFOB",
    }
}

// [@ANCHOR: radioctl_d_names_level_source]
/// Where a level's value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelSource {
    /// A numeric level of the rig, scaled by the rig family's range.
    Radio(Level),
    /// The SWR meter: tenths of a unit from `read-swr`, else the raw meter via `meter_cal`.
    Swr,
    /// The raw S-meter reading.
    RawStr,
    /// The signal strength in decibels relative to S9 (Hamlib's `STRENGTH`), from the engine's
    /// signal reading through the family's table; served only where the family has one.
    Strength,
    /// The output power in watts from the engine's power reading and the description's calibration.
    PowerWatts,
    /// The output power as a fraction of the meter's scale (calibrated when the description has points).
    PowerFraction,
    /// A raw transmitter meter converted by the unverified [`crate::meter_cal`] points.
    Meter(radioctl_core::units::Meter),
}

// [@ANCHOR: radioctl_d_names_level_info]
/// A level radioctld can serve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelInfo {
    /// Hamlib's name.
    pub name: &'static str,
    /// Bit in the `has_get_level` / `has_set_level` masks and index in `level_gran`.
    pub bit: u32,
    /// Where the value comes from.
    pub source: LevelSource,
    /// True when the client sees a 0..1 fraction; false when it sees the rig's own integer.
    pub fraction: bool,
}

const LEVELS: [LevelInfo; 19] = [
    // Hamlib's PREAMP and ATT are integer levels in decibels. radioctld serves the attenuator in
    // decibels but the preamplifier as a step number (1, 2): a stage's gain varies by band and
    // model and no source we may use states it. The `\dump_state` lists carry the step numbers.
    LevelInfo {
        name: "PREAMP",
        bit: 0,
        source: LevelSource::Radio(Level::Preamp),
        fraction: false,
    },
    LevelInfo {
        name: "ATT",
        bit: 1,
        source: LevelSource::Radio(Level::Attenuator),
        fraction: false,
    },
    LevelInfo {
        name: "AF",
        bit: 3,
        source: LevelSource::Radio(Level::AfGain),
        fraction: true,
    },
    LevelInfo {
        name: "RF",
        bit: 4,
        source: LevelSource::Radio(Level::RfGain),
        fraction: true,
    },
    LevelInfo {
        name: "RFPOWER",
        bit: 12,
        source: LevelSource::Radio(Level::RfPower),
        fraction: true,
    },
    LevelInfo {
        name: "MICGAIN",
        bit: 13,
        source: LevelSource::Radio(Level::MicGain),
        fraction: true,
    },
    LevelInfo {
        name: "KEYSPD",
        bit: 14,
        source: LevelSource::Radio(Level::KeyerSpeed),
        fraction: false,
    },
    LevelInfo {
        name: "RAWSTR",
        bit: 26,
        source: LevelSource::RawStr,
        fraction: false,
    },
    // Hamlib's STRENGTH: decibels relative to S9 as an integer (-54 at S0, 0 at S9, +60 at S9+60 on
    // an Elecraft). Served only for a family with a signal table (see `strength_db`).
    LevelInfo {
        name: "STRENGTH",
        bit: 30,
        source: LevelSource::Strength,
        fraction: false,
    },
    LevelInfo {
        name: "ALC",
        bit: 29,
        source: LevelSource::Meter(radioctl_core::units::Meter::Alc),
        fraction: true,
    },
    LevelInfo {
        name: "SWR",
        bit: 28,
        source: LevelSource::Swr,
        fraction: true,
    },
    // Hamlib's COMP_METER (decibels), VD_METER (volts) and ID_METER (amperes) are floats in those
    // units, read-only; the CI-V rigs give a raw 0 to 255 deflection, converted by unverified
    // points (`meter_cal`).
    LevelInfo {
        name: "COMP_METER",
        bit: 33,
        source: LevelSource::Meter(radioctl_core::units::Meter::Comp),
        fraction: false,
    },
    LevelInfo {
        name: "VD_METER",
        bit: 34,
        source: LevelSource::Meter(radioctl_core::units::Meter::Vd),
        fraction: false,
    },
    LevelInfo {
        name: "ID_METER",
        bit: 35,
        source: LevelSource::Meter(radioctl_core::units::Meter::Id),
        fraction: false,
    },
    // Hamlib's RFPOWER_METER is the output power as a 0 to 1 fraction of the meter's scale and
    // RFPOWER_METER_WATTS the same in watts; the watts level is served only with a calibration.
    LevelInfo {
        name: "RFPOWER_METER",
        bit: 32,
        source: LevelSource::PowerFraction,
        fraction: true,
    },
    LevelInfo {
        name: "RFPOWER_METER_WATTS",
        bit: 39,
        source: LevelSource::PowerWatts,
        fraction: false,
    },
    LevelInfo {
        name: "MONITOR_GAIN",
        bit: 37,
        source: LevelSource::Radio(Level::MonitorLevel),
        fraction: true,
    },
    LevelInfo {
        name: "SQL",
        bit: 5,
        source: LevelSource::Radio(Level::Squelch),
        fraction: true,
    },
    LevelInfo {
        name: "AGC",
        bit: 17,
        source: LevelSource::Radio(Level::Agc),
        fraction: false,
    },
];

/// Level names Hamlib has that radioctld does not serve: asking for one is "not available".
const OTHER_LEVELS: [&str; 16] = [
    "VOXDELAY",
    "IF",
    "APF",
    "NR",
    "PBT_IN",
    "PBT_OUT",
    "CWPITCH",
    "NOTCHF",
    "COMP",
    "BKINDL",
    "BAL",
    "METER",
    "VOXGAIN",
    "ANTIVOX",
    "NB",
    "TEMP_METER",
];

// [@ANCHOR: radioctl_d_names_level_lookup]
/// A level name lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelLookup {
    /// A level radioctld can serve (if the rig has it).
    Known(LevelInfo),
    /// A level Hamlib has that radioctld does not serve.
    Unserved,
    /// Not a level name at all.
    Unknown,
}

// [@ANCHOR: radioctld_names_level_lookup]
/// Finds a level by its Hamlib name (case-insensitive).
pub fn level_lookup(name: &str) -> LevelLookup {
    if let Some(info) = LEVELS.iter().find(|l| l.name.eq_ignore_ascii_case(name)) {
        LevelLookup::Known(*info)
    } else if OTHER_LEVELS.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        LevelLookup::Unserved
    } else {
        LevelLookup::Unknown
    }
}

// [@ANCHOR: radioctld_names_level_range]
/// The rig's own range for a level, when radioctld knows it for the rig's family. These are the
/// ranges the engines enforce (the Elecraft one is read from the engine; the CI-V and Kenwood
/// tables are private to their engines, so they are repeated here and the test
/// `level_ranges_match_what_each_engine_accepts` pins them to the engines' own limits).
pub fn level_range(description: &RigDescription, level: Level) -> Option<(u16, u16)> {
    // The front-end levels come from the description's `[levels]` block, whatever the family.
    // Squelch and AGC: CI-V and the TS-2000 (Kenwood ID 19), and only for a model whose block
    // says so.
    let ts2000 = description.kenwood.as_ref().map(|k| k.model_id) == Some(19);
    let has_both = description.family == Family::IcomCiv || ts2000;
    match level {
        Level::Squelch => return (description.levels.squelch && has_both).then_some((0, 255)),
        // The engine's range; `agc_to_hamlib` gives the client's numbers.
        Level::Agc => {
            // The TS-2000 also turns the AGC off (speed 0).
            return (description.levels.agc && has_both).then_some((u16::from(!ts2000), 3));
        }
        Level::Attenuator => {
            return description
                .levels
                .max_attenuation_db()
                .map(|max| (0, u16::from(max)))
        }
        Level::Preamp => {
            return (description.levels.preamp_steps > 0)
                .then(|| (0, u16::from(description.levels.preamp_steps)))
        }
        _ => {}
    }
    match description.family {
        Family::ElecraftAscii => {
            let wire = radioctl_protocols::elecraft::level_wire_for(description, level);
            Some((wire.min, wire.max))
        }
        Family::IcomCiv => match level {
            Level::KeyerSpeed => Some((
                radioctl_protocols::civ::KEYER_WPM_MIN,
                radioctl_protocols::civ::KEYER_WPM_MAX,
            )),
            _ => Some((0, 255)),
        },
        // The TS-890S dialect has no monitor-level command and a keyer speed from 4.
        Family::KenwoodAscii
            if description.kenwood.as_ref().is_some_and(|k| {
                k.dialect == radioctl_core::description::KenwoodDialect::Ts890
            }) =>
        {
            match level {
                Level::AfGain | Level::RfGain => Some((0, 255)),
                Level::MicGain => Some((0, 100)),
                Level::KeyerSpeed => Some((4, 60)),
                Level::RfPower => Some((5, 100)),
                Level::MonitorLevel
                | Level::Attenuator
                | Level::Preamp
                | Level::Dither
                | Level::Preselector
                | Level::Antenna
                | Level::Squelch
                | Level::Agc => None,
            }
        }
        // The TS-870S dialect (its manual, Appendix D, PDF pp. 95-100: AG, MG, ML, RG 000-255, KS
        // 001-100, PC 010-100) and the TS-570 dialect (PDF pp. 81-85: MG 000-100, KS 010-060, PC
        // 005-100, no ML command), as the engine's `level_wire` takes them.
        Family::KenwoodAscii
            if description.kenwood.as_ref().is_some_and(|k| {
                k.dialect == radioctl_core::description::KenwoodDialect::Ts870
            }) =>
        {
            Some(match level {
                Level::AfGain | Level::RfGain | Level::MicGain | Level::MonitorLevel => (0, 255),
                Level::KeyerSpeed => (1, 100),
                Level::RfPower => (10, 100),
                Level::Attenuator
                | Level::Preamp
                | Level::Dither
                | Level::Preselector
                | Level::Antenna
                | Level::Squelch
                | Level::Agc => (0, 0),
            })
        }
        Family::KenwoodAscii
            if description.kenwood.as_ref().is_some_and(|k| {
                k.dialect == radioctl_core::description::KenwoodDialect::Ts570
            }) =>
        {
            match level {
                Level::AfGain | Level::RfGain => Some((0, 255)),
                Level::MicGain => Some((0, 100)),
                Level::KeyerSpeed => Some((10, 60)),
                Level::RfPower => Some((5, 100)),
                Level::MonitorLevel
                | Level::Attenuator
                | Level::Preamp
                | Level::Dither
                | Level::Preselector
                | Level::Antenna
                | Level::Squelch
                | Level::Agc => None,
            }
        }
        Family::KenwoodAscii => Some(match level {
            Level::AfGain | Level::RfGain => (0, 255),
            Level::MicGain => (0, 100),
            // ML runs to 20 on the TS-590SG (ID 23), 9 on the other models (as the engine's monitor_max).
            Level::MonitorLevel => (
                0,
                if description
                    .kenwood
                    .as_ref()
                    .is_some_and(|k| k.model_id == 23)
                {
                    20
                } else {
                    9
                },
            ),
            Level::KeyerSpeed => (10, 60),
            Level::RfPower => (5, 100),
            Level::Attenuator
            | Level::Preamp
            | Level::Dither
            | Level::Preselector
            | Level::Antenna
            | Level::Squelch
            | Level::Agc => (0, 0),
        }),
        Family::YaesuNewcat => radioctl_protocols::yaesu::level_range(description, level),
        // The legacy five-byte engine has no level commands, so no level has a range.
        Family::YaesuLegacy | Family::KenwoodHh => None,
        // The OpenHPSDR control plane has no level commands.
        Family::Hpsdr => None,
        // A radiod channel has no level commands (the front end's gain is not a channel's to set).
        Family::Radiod => None,
        // The vendor serial engines have no level commands yet.
        Family::SerialVendor => None,
        // The receiver engines have no level commands yet.
        Family::Receiver => None,
        // The USB engines have no level commands.
        Family::UsbDevice => None,
        // SmartSDR levels are percentages (0-100) in the engine.
        Family::Flex => match level {
            Level::AfGain | Level::MicGain | Level::RfPower => Some((0, 100)),
            Level::RfGain
            | Level::KeyerSpeed
            | Level::MonitorLevel
            | Level::Attenuator
            | Level::Preamp
            | Level::Dither
            | Level::Preselector
            | Level::Antenna
            | Level::Squelch
            | Level::Agc => None,
        },
    }
}

// [@ANCHOR: radioctld_names_strength_db]
/// The signal strength in decibels relative to S9 for the rig's raw signal reading, when the
/// rig's family has a table for it (the Elecraft `SM` scale, Hamlib's `K3_SM_CAL`; the CI-V
/// S-meter points of `strength_icom`; the Yaesu newcat tables of `strength_yaesu`; the Kenwood HF
/// tables of `strength_kenwood`); `None` for a family or model without one, which then does not
/// serve `STRENGTH`.
pub fn strength_db(description: &RigDescription, raw: u16) -> Option<i32> {
    match description.family {
        Family::ElecraftAscii => radioctl_protocols::elecraft::strength_db(raw),
        Family::IcomCiv => crate::strength_icom::strength_db(&description.id, raw),
        Family::YaesuNewcat | Family::YaesuLegacy => {
            crate::strength_yaesu::strength_db(&description.id, raw)
        }
        Family::KenwoodAscii => crate::strength_kenwood::strength_db(&description.id, raw),
        _ => None,
    }
}

/// Hamlib's `RIG_AGC_*` number for radioctl's AGC speed (1 fast, 2 mid, 3 slow).
// [@ANCHOR: radioctld_names_agc_to_hamlib]
pub fn agc_to_hamlib(speed: u16) -> Option<u16> {
    match speed {
        0 => Some(0),
        1 => Some(2),
        2 => Some(5),
        3 => Some(3),
        _ => None,
    }
}

/// radioctl's AGC speed for Hamlib's number; `None` for off, super fast, user and auto.
// [@ANCHOR: radioctld_names_agc_from_hamlib]
pub fn agc_from_hamlib(value: u16) -> Option<u16> {
    (0..=3).find(|speed| agc_to_hamlib(*speed) == Some(value))
}

// [@ANCHOR: radioctld_names_served_levels]
/// The levels this rig can serve: its capabilities, and a known range for numeric levels.
pub fn served_levels(description: &RigDescription) -> Vec<LevelInfo> {
    use radioctl_core::capability::Capability;
    LEVELS
        .iter()
        .filter(|info| match info.source {
            LevelSource::Radio(level) => {
                description.capabilities.has(Capability::Levels)
                    && !description.levels.lacks(level)
                    && level_range(description, level).is_some()
            }
            LevelSource::Swr => {
                description.capabilities.has(Capability::ReadSwr)
                    || description.capabilities.has(Capability::ReadMeters)
            }
            LevelSource::Meter(_) => description.capabilities.has(Capability::ReadMeters),
            LevelSource::PowerFraction => description.capabilities.has(Capability::ReadPower),
            LevelSource::PowerWatts => {
                description.capabilities.has(Capability::ReadPower)
                    && description
                        .power_meter
                        .as_ref()
                        .is_some_and(|p| p.cal().is_some())
            }
            LevelSource::RawStr => description.capabilities.has(Capability::ReadSignal),
            LevelSource::Strength => {
                description.capabilities.has(Capability::ReadSignal)
                    && strength_db(description, 0).is_some()
            }
        })
        .copied()
        .collect()
}

// [@ANCHOR: radioctl_d_names_func_kind]
/// A function (on/off switch) in Hamlib's vocabulary that radioctld serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FuncKind {
    /// RIT on or off.
    Rit,
    /// XIT on or off.
    Xit,
    /// Noise blanker on or off.
    NoiseBlanker,
    /// Noise reduction on or off.
    NoiseReduction,
}

/// Bit positions and names of the functions radioctld serves.
const FUNCS: [(&str, u32, FuncKind); 4] = [
    ("NB", 1, FuncKind::NoiseBlanker),
    ("NR", 9, FuncKind::NoiseReduction),
    ("RIT", 24, FuncKind::Rit),
    ("XIT", 31, FuncKind::Xit),
];

/// Function names Hamlib has that radioctld does not serve.
const OTHER_FUNCS: [&str; 28] = [
    "FAGC", "COMP", "VOX", "TONE", "TSQL", "SBKIN", "FBKIN", "ANF", "AIP", "APF", "MON", "MN",
    "RF", "ARO", "LOCK", "MUTE", "VSC", "REV", "SQL", "ABM", "BC", "MBC", "AFC", "SATMODE",
    "SCOPE", "RESUME", "TBURST", "TUNER",
];

// [@ANCHOR: radioctl_d_names_func_lookup]
/// A function name lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FuncLookup {
    /// A function radioctld serves (if the rig has it).
    Known(FuncKind),
    /// A function Hamlib has that radioctld does not serve.
    Unserved,
    /// Not a function name at all.
    Unknown,
}

// [@ANCHOR: radioctld_names_func_lookup]
/// Finds a function by its Hamlib name (case-insensitive).
pub fn func_lookup(name: &str) -> FuncLookup {
    if let Some((_, _, kind)) = FUNCS.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(name)) {
        FuncLookup::Known(*kind)
    } else if OTHER_FUNCS.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        FuncLookup::Unserved
    } else {
        FuncLookup::Unknown
    }
}

// [@ANCHOR: radioctld_names_func_mask]
/// The `has_get_func` / `has_set_func` mask for a rig that has RIT and XIT (or not) and the
/// noise functions (or not).
pub fn func_mask(rit_xit: bool, noise: bool) -> u64 {
    FUNCS
        .iter()
        .filter(|(_, _, kind)| match kind {
            FuncKind::Rit | FuncKind::Xit => rit_xit,
            FuncKind::NoiseBlanker | FuncKind::NoiseReduction => noise,
        })
        .fold(0u64, |m, (_, bit, _)| m | (1u64 << bit))
}

// [@ANCHOR: radioctld_names_level_mask]
/// The `has_get_level` / `has_set_level` mask of a list of levels; `settable_only` leaves out
/// the read-only meters.
pub fn level_mask(levels: &[LevelInfo], settable_only: bool) -> u64 {
    levels
        .iter()
        .filter(|l| !settable_only || matches!(l.source, LevelSource::Radio(_)))
        .fold(0u64, |m, l| m | (1u64 << l.bit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use radioctl_core::capability::{Capability, CapabilitySet};

    // Tests [@ANCHOR: radioctld_names_mode_from_hamlib]
    // Tests [@ANCHOR: radioctld_names_mode_to_hamlib]
    // Tests [@ANCHOR: radioctl_d_names_mode_entry]
    #[test]
    fn every_mode_round_trips_through_its_hamlib_name() {
        for entry in &MODES {
            assert_eq!(mode_from_hamlib(entry.name), Some(entry.mode));
            assert_eq!(mode_to_hamlib(entry.mode), entry.name);
        }
        assert_eq!(mode_from_hamlib("usb"), Some(Mode::Usb));
        assert_eq!(mode_from_hamlib("SSB"), None);
    }

    // Tests [@ANCHOR: radioctld_names_mode_mask]
    // Tests [@ANCHOR: radioctld_names_mode_bit]
    #[test]
    fn mode_masks_use_hamlibs_low_bits() {
        assert_eq!(mode_bit(Mode::Usb), 0x4);
        assert_eq!(mode_bit(Mode::Lsb), 0x8);
        assert_eq!(mode_mask(&[Mode::Am, Mode::Cw, Mode::Fm]), 0x23);
        assert_eq!(mode_mask(&[]), 0);
        // Synchronous AM: Hamlib's SAM, SAL and SAH are bits 16, 17 and 18.
        assert_eq!(mode_bit(Mode::Sam), 1 << 16);
        assert_eq!(mode_bit(Mode::SamL), 1 << 17);
        assert_eq!(mode_bit(Mode::SamU), 1 << 18);
        assert_eq!(mode_from_hamlib("sah"), Some(Mode::SamU));
    }

    // Tests [@ANCHOR: radioctld_names_nominal_width]
    #[test]
    fn nominal_widths_are_typical() {
        assert_eq!(nominal_width(Mode::Usb), 2400);
        assert_eq!(nominal_width(Mode::Cw), 500);
        assert!(nominal_width(Mode::Fm) > nominal_width(Mode::Am));
    }

    // Tests [@ANCHOR: radioctld_names_parse_vfo]
    // Tests [@ANCHOR: radioctl_d_names_vfo_sel]
    #[test]
    fn vfo_tokens_are_recognised_and_other_words_are_not() {
        assert_eq!(parse_vfo("VFOA"), Some(VfoSel::A));
        assert_eq!(parse_vfo("vfob"), Some(VfoSel::B));
        assert_eq!(parse_vfo("currVFO"), Some(VfoSel::Current));
        assert_eq!(parse_vfo("TX"), Some(VfoSel::Tx));
        assert_eq!(parse_vfo("Main"), Some(VfoSel::A));
        assert_eq!(parse_vfo("MEM"), Some(VfoSel::Absent));
        assert_eq!(parse_vfo("14074000"), None);
        assert_eq!(parse_vfo("USB"), None);
    }

    // Tests [@ANCHOR: radioctld_names_vfo_name]
    #[test]
    fn vfo_names() {
        assert_eq!(vfo_name(Vfo::A), "VFOA");
        assert_eq!(vfo_name(Vfo::B), "VFOB");
    }

    // Tests [@ANCHOR: radioctld_names_level_lookup]
    // Tests [@ANCHOR: radioctl_d_names_level_lookup]
    // Tests [@ANCHOR: radioctl_d_names_level_info]
    #[test]
    fn level_names_are_known_unserved_or_unknown() {
        assert!(matches!(level_lookup("keyspd"), LevelLookup::Known(i) if i.bit == 14));
        assert!(matches!(level_lookup("STRENGTH"), LevelLookup::Known(_)));
        assert_eq!(level_lookup("TEMP_METER"), LevelLookup::Unserved);
        assert_eq!(level_lookup("NOSUCH"), LevelLookup::Unknown);
    }

    // Tests [@ANCHOR: radioctld_names_level_range]
    // Tests [@ANCHOR: radioctld_names_served_levels]
    // Tests [@ANCHOR: radioctld_names_strength_db]
    // Tests [@ANCHOR: radioctld_names_level_mask]
    #[test]
    fn only_a_rig_with_ranges_and_the_capability_serves_levels() {
        let ic = RigDescription::ic7300();
        let served = served_levels(&ic);
        let names: Vec<_> = served.iter().map(|l| l.name).collect();
        // The IC-7300 reads its power (RFPOWER_METER, a fraction); no calibration, so no watts level.
        // STRENGTH comes from the IC-7300's printed S-meter points (`strength_icom`).
        assert_eq!(names, ["RAWSTR", "STRENGTH", "RFPOWER_METER"]);
        // Raw meters add ALC, SWR, COMP_METER, VD_METER and ID_METER (converted by the unverified `meter_cal` points).
        let mut metered = ic.clone();
        metered.capabilities = CapabilitySet::of(&[Capability::ReadSignal, Capability::ReadMeters]);
        let names: Vec<_> = served_levels(&metered).iter().map(|l| l.name).collect();
        assert_eq!(
            names,
            [
                "RAWSTR",
                "STRENGTH",
                "ALC",
                "SWR",
                "COMP_METER",
                "VD_METER",
                "ID_METER"
            ]
        );
        assert_eq!(level_range(&ic, Level::AfGain), Some((0, 255)));
        assert_eq!(level_range(&ic, Level::KeyerSpeed), Some((6, 48)));
        let mut kx = RigDescription::ic7300();
        kx.family = Family::ElecraftAscii;
        kx.capabilities = CapabilitySet::of(&[
            Capability::Levels,
            Capability::ReadSwr,
            Capability::ReadSignal,
        ]);
        assert_eq!(level_range(&kx, Level::KeyerSpeed), Some((8, 50)));
        assert_eq!(level_range(&kx, Level::RfPower), Some((0, 110)), "K3 range");
        // The KX3 description carries its own ranges (measured on MCU 3.02, 2026-11-05).
        let kx3 = radioctl_core::rigfile::parse(include_str!("../../../rigs/elecraft-kx3.toml"))
            .expect("kx3")
            .description;
        assert_eq!(level_range(&kx3, Level::RfPower), Some((0, 15)));
        assert_eq!(level_range(&kx3, Level::AfGain), Some((0, 60)));
        assert_eq!(level_range(&kx3, Level::RfGain), Some((190, 250)));
        assert_eq!(level_range(&kx3, Level::MicGain), Some((0, 80)));
        let served = served_levels(&kx);
        assert!(
            served.iter().any(|l| l.name == "STRENGTH"),
            "Elecraft has a table"
        );
        assert!(served_levels(&ic).iter().any(|l| l.name == "STRENGTH"));
        assert_eq!(strength_db(&kx, 6), Some(0));
        assert_eq!(strength_db(&kx, 16), None);
        assert_eq!(strength_db(&ic, 120), Some(0), "S9 on the IC-7300");
        let mut other = ic.clone();
        other.id = "icom-ic-905".into();
        assert_eq!(strength_db(&other, 120), None, "no table");
        let mut yaesu = ic.clone();
        yaesu.family = Family::YaesuNewcat;
        yaesu.id = "yaesu-ft-991a".into();
        assert_eq!(strength_db(&yaesu, 130), Some(0), "S9 on the FT-991A");
        yaesu.id = "yaesu-ft-857d".into();
        yaesu.family = Family::YaesuLegacy;
        assert_eq!(strength_db(&yaesu, 9), None, "no table for the FT-857D");
        yaesu.id = "yaesu-ft-817".into();
        assert_eq!(strength_db(&yaesu, 9), Some(0), "S9 on the FT-817");
        let mut kenwood = ic.clone();
        kenwood.family = Family::KenwoodAscii;
        kenwood.id = "kenwood-ts-590s".into();
        assert_eq!(strength_db(&kenwood, 15), Some(0), "S9 on the TS-590S");
        kenwood.id = "kenwood-ts-890s".into();
        assert_eq!(strength_db(&kenwood, 15), None, "no table for the TS-890S");
        assert_eq!(
            served.len(),
            LEVELS.len() - 10,
            "no ATT, PREAMP, SQL, AGC, power meter or raw meters without steps"
        );
        kx.levels.attenuator_db = vec![12];
        kx.levels.preamp_steps = 1;
        assert_eq!(
            served_levels(&kx).len(),
            LEVELS.len() - 8,
            "no ALC without raw meters"
        );
        assert_eq!(level_range(&kx, Level::Attenuator), Some((0, 12)));
        assert_eq!(level_range(&kx, Level::Preamp), Some((0, 1)));
        kx.levels = Default::default();
        let served = served_levels(&kx);
        let get = level_mask(&served, false);
        let set = level_mask(&served, true);
        assert_ne!(get, set);
        assert_eq!(get & (1 << 28), 1 << 28);
        assert_eq!(set & (1 << 28), 0);
        assert_eq!(set & (1 << 14), 1 << 14);
    }

    // Tests [@ANCHOR: radioctld_names_func_lookup]
    // Tests [@ANCHOR: radioctld_names_func_mask]
    // Tests [@ANCHOR: radioctl_d_names_func_lookup]
    // Tests [@ANCHOR: radioctl_d_names_func_kind]
    #[test]
    fn functions_are_known_unserved_or_unknown() {
        assert_eq!(func_lookup("rit"), FuncLookup::Known(FuncKind::Rit));
        assert_eq!(func_lookup("XIT"), FuncLookup::Known(FuncKind::Xit));
        assert_eq!(func_lookup("nb"), FuncLookup::Known(FuncKind::NoiseBlanker));
        assert_eq!(
            func_lookup("NR"),
            FuncLookup::Known(FuncKind::NoiseReduction)
        );
        assert_eq!(func_lookup("VOX"), FuncLookup::Unserved);
        assert_eq!(func_lookup("NOSUCH"), FuncLookup::Unknown);
        assert_eq!(func_mask(false, false), 0);
        assert_eq!(func_mask(true, false), (1 << 24) | (1 << 31));
        assert_eq!(func_mask(false, true), (1 << 1) | (1 << 9));
    }
}
