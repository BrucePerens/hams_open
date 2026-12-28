// SPDX-License-Identifier: AGPL-3.0-or-later
//! Typed physical values. Frequencies are integer hertz, never floating point.

// [@ANCHOR: radioctl_core_units_hz]
/// A frequency in hertz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hz(pub u64);

impl Hz {
    // [@ANCHOR: radioctl_core_hz_from_khz]
    /// Builds a frequency from whole kilohertz, or `None` if the value overflows.
    pub fn from_khz(khz: u64) -> Option<Hz> {
        khz.checked_mul(1_000).map(Hz)
    }

    // [@ANCHOR: radioctl_core_hz_as_mhz]
    /// The frequency in megahertz, for display only.
    pub fn as_mhz(self) -> f64 {
        self.0 as f64 / 1_000_000.0
    }
}

// [@ANCHOR: radioctl_core_units_mode]
/// An operating mode. Per-family code tables live in the rig description, not here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mode {
    /// Lower sideband.
    Lsb,
    /// Upper sideband.
    Usb,
    /// Amplitude modulation.
    Am,
    /// CW (Morse).
    Cw,
    /// CW, reverse sideband.
    CwR,
    /// RTTY / FSK.
    Rtty,
    /// RTTY / FSK, reverse.
    RttyR,
    /// Narrow FM.
    Fm,
    /// Wide FM.
    Wfm,
    /// Data mode (a sideband mode for digital signals, e.g. Elecraft DATA).
    Data,
    /// Data mode, reverse sideband.
    DataR,
    /// D-STAR digital voice (Icom code 17); the D-STAR models only.
    DStar,
    /// Synchronous AM, both sidebands (Hamlib SAM; older Hamlib models call it AMS): the receiver locks to the carrier.
    Sam,
    /// Synchronous AM, lower sideband only (Hamlib SAL).
    SamL,
    /// Synchronous AM, upper sideband only (Hamlib SAH).
    SamU,
    /// PSK (Icom code 12): the radio's own PSK mode, with its PSK decoder; the Icom HF models only.
    Psk,
    /// PSK, reverse sideband (Icom code 13).
    PskR,
}

const MODE_NAMES: [(Mode, &str); 17] = [
    (Mode::Lsb, "lsb"),
    (Mode::Usb, "usb"),
    (Mode::Am, "am"),
    (Mode::Cw, "cw"),
    (Mode::CwR, "cw-r"),
    (Mode::Rtty, "rtty"),
    (Mode::RttyR, "rtty-r"),
    (Mode::Fm, "fm"),
    (Mode::Wfm, "wfm"),
    (Mode::Data, "data"),
    (Mode::DataR, "data-r"),
    (Mode::DStar, "d-star"),
    (Mode::Sam, "sam"),
    (Mode::SamL, "sam-l"),
    (Mode::SamU, "sam-u"),
    (Mode::Psk, "psk"),
    (Mode::PskR, "psk-r"),
];

impl Mode {
    // [@ANCHOR: radioctl_core_mode_name]
    /// The name used in rig description files.
    pub fn name(self) -> &'static str {
        MODE_NAMES
            .iter()
            .find(|(m, _)| *m == self)
            .map(|(_, n)| *n)
            .unwrap_or("unknown")
    }

    // [@ANCHOR: radioctl_core_mode_from_name]
    /// The mode with a file-format name.
    pub fn from_name(name: &str) -> Option<Mode> {
        MODE_NAMES.iter().find(|(_, n)| *n == name).map(|(m, _)| *m)
    }
}

// [@ANCHOR: radioctl_core_units_receiver]
/// A receiver (band) of a dual-receiver rig: the Main band or the Sub band (Icom Main/Sub, Yaesu
/// Main/VFO-A band and Sub/VFO-B band of the FTDX 3000/5000/9000/1200).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Receiver {
    /// The Main band.
    Main,
    /// The Sub band.
    Sub,
}

// [@ANCHOR: radioctl_core_units_function]
/// A receiver function that is switched on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Function {
    /// The noise blanker.
    NoiseBlanker,
    /// The noise reduction.
    NoiseReduction,
}

// [@ANCHOR: radioctl_core_units_repeater_shift]
/// The direction of a repeater shift: the transmit frequency is the receive frequency, lower by
/// the offset, or higher by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RepeaterShift {
    /// No shift: transmit on the receive frequency.
    Simplex,
    /// Transmit below the receive frequency (a minus shift).
    Minus,
    /// Transmit above the receive frequency (a plus shift).
    Plus,
}

// [@ANCHOR: radioctl_core_units_tone_mode]
/// What the rig does with a sub-audible tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ToneMode {
    /// No tone.
    Off,
    /// Send the CTCSS tone (to open a repeater); the receiver is not tone-squelched.
    Tone,
    /// Send the CTCSS tone and open the squelch only on the same tone (tone squelch).
    Tsql,
    /// Send and require a DCS code.
    Dcs,
}

// [@ANCHOR: radioctl_core_units_vfo]
/// A VFO. Only the VFOs a description lists are usable on a given rig.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Vfo {
    /// VFO A (the receive/operating VFO unless split).
    A,
    /// VFO B.
    B,
}

impl Vfo {
    // [@ANCHOR: radioctl_core_vfo_other]
    /// The other VFO.
    pub fn other(self) -> Vfo {
        match self {
            Vfo::A => Vfo::B,
            Vfo::B => Vfo::A,
        }
    }

    // [@ANCHOR: radioctl_core_vfo_name]
    /// The name used in rig description files.
    pub fn name(self) -> &'static str {
        match self {
            Vfo::A => "a",
            Vfo::B => "b",
        }
    }

    // [@ANCHOR: radioctl_core_vfo_from_name]
    /// The VFO with a file-format name.
    pub fn from_name(name: &str) -> Option<Vfo> {
        match name {
            "a" => Some(Vfo::A),
            "b" => Some(Vfo::B),
            _ => None,
        }
    }
}

// [@ANCHOR: radioctl_core_units_level]
/// A level the rig exposes as a number in its own units (see the rig description for ranges).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Audio (AF) gain.
    AfGain,
    /// RF gain.
    RfGain,
    /// Microphone gain.
    MicGain,
    /// Monitor (sidetone) level.
    MonitorLevel,
    /// Keyer speed in words per minute.
    KeyerSpeed,
    /// Requested transmit power setting, in the rig's units (watts on an Elecraft KX3).
    RfPower,
    /// Receive attenuator, in decibels of attenuation; 0 is off. The values a model accepts are
    /// the `levels.attenuator_db` list of its description.
    Attenuator,
    /// Receive preamplifier as a step number: 0 is off (a Yaesu "IPO"), 1 and 2 are the rig's first
    /// and second stage. The gain of a stage differs by band and model and is not stated here; a
    /// model accepts steps up to `levels.preamp_steps` of its description.
    Preamp,
    /// ADC dither of a direct-sampling receiver (the Perseus): 0 off, 1 on. Only a model whose
    /// description says so has it.
    Dither,
    /// Front-end preselector of a receiver that has one (the Perseus): 0 is the wide-band path,
    /// 1 selects the band filter for the tuned frequency automatically.
    Preselector,
    /// The rig's own antenna connector in use, numbered from 1 (ANT1, ANT2...); a model accepts
    /// 1 up to `levels.antenna_ports` of its description. Changing it moves the RF path, so the
    /// actor refuses the change unless the rig is known not to be keyed.
    Antenna,
    /// Squelch threshold, 0 to 255. Only a model whose description says so (`levels.squelch`) has it.
    Squelch,
    /// AGC speed: 1 fast, 2 mid, 3 slow. Only a model whose description says so (`levels.agc`) has
    /// it.
    Agc,
}

const LEVEL_NAMES: [(Level, &str); 13] = [
    (Level::AfGain, "af-gain"),
    (Level::RfGain, "rf-gain"),
    (Level::MicGain, "mic-gain"),
    (Level::MonitorLevel, "monitor-level"),
    (Level::KeyerSpeed, "keyer-speed"),
    (Level::RfPower, "rf-power"),
    (Level::Attenuator, "attenuator"),
    (Level::Preamp, "preamp"),
    (Level::Dither, "dither"),
    (Level::Preselector, "preselector"),
    (Level::Antenna, "antenna"),
    (Level::Squelch, "squelch"),
    (Level::Agc, "agc"),
];

// [@ANCHOR: radioctl_core_units_meter]
/// A transmitter or power-supply meter read in the rig's own raw scale. Unlike
/// [`crate::op::Observation::Swr`] (tenths of a ratio) these are not calibrated: Icom radios report a
/// 0 to 255 meter deflection and the mapping to a ratio, a fraction, volts or amperes is a per-model
/// measurement table that no source radioctl may copy provides. A reading is meaningful only while
/// the rig transmits (SWR, ALC, COMP, Id) or at any time (Vd); the read itself never transmits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Meter {
    /// SWR meter deflection.
    Swr,
    /// ALC meter deflection.
    Alc,
    /// Speech compressor meter deflection.
    Comp,
    /// Supply (drain) voltage meter deflection.
    Vd,
    /// Final-stage drain current meter deflection.
    Id,
}

const METER_NAMES: [(Meter, &str); 5] = [
    (Meter::Swr, "swr"),
    (Meter::Alc, "alc"),
    (Meter::Comp, "comp"),
    (Meter::Vd, "vd"),
    (Meter::Id, "id"),
];

impl Meter {
    /// Every meter, in a stable order.
    pub const ALL: [Meter; 5] = [Meter::Swr, Meter::Alc, Meter::Comp, Meter::Vd, Meter::Id];

    // [@ANCHOR: radioctl_core_meter_name]
    /// The name used in transcript files and consoles.
    pub fn name(self) -> &'static str {
        METER_NAMES
            .iter()
            .find(|(m, _)| *m == self)
            .map(|(_, n)| *n)
            .unwrap_or("unknown")
    }

    // [@ANCHOR: radioctl_core_meter_from_name]
    /// The meter with a file-format name.
    pub fn from_name(name: &str) -> Option<Meter> {
        METER_NAMES
            .iter()
            .find(|(_, n)| *n == name)
            .map(|(m, _)| *m)
    }
}

impl Level {
    // [@ANCHOR: radioctl_core_level_name]
    /// The name used in rig description and transcript files.
    pub fn name(self) -> &'static str {
        LEVEL_NAMES
            .iter()
            .find(|(l, _)| *l == self)
            .map(|(_, n)| *n)
            .unwrap_or("unknown")
    }

    // [@ANCHOR: radioctl_core_level_from_name]
    /// The level with a file-format name.
    pub fn from_name(name: &str) -> Option<Level> {
        LEVEL_NAMES
            .iter()
            .find(|(_, n)| *n == name)
            .map(|(l, _)| *l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: radioctl_core_mode_name]
    // Tests [@ANCHOR: radioctl_core_mode_from_name]
    // Tests [@ANCHOR: radioctl_core_units_mode]
    #[test]
    fn mode_names_round_trip() {
        for (mode, name) in MODE_NAMES {
            assert_eq!(mode.name(), name);
            assert_eq!(Mode::from_name(name), Some(mode));
        }
        assert_eq!(Mode::from_name("ssb"), None);
    }

    // Tests [@ANCHOR: radioctl_core_level_name]
    // Tests [@ANCHOR: radioctl_core_level_from_name]
    // Tests [@ANCHOR: radioctl_core_units_level]
    #[test]
    fn level_names_round_trip() {
        for (level, name) in LEVEL_NAMES {
            assert_eq!(level.name(), name);
            assert_eq!(Level::from_name(name), Some(level));
        }
        assert_eq!(Level::from_name("volume"), None);
    }

    // Tests [@ANCHOR: radioctl_core_meter_name]
    // Tests [@ANCHOR: radioctl_core_meter_from_name]
    // Tests [@ANCHOR: radioctl_core_units_meter]
    #[test]
    fn meter_names_round_trip() {
        for (meter, name) in METER_NAMES {
            assert_eq!(meter.name(), name);
            assert_eq!(Meter::from_name(name), Some(meter));
        }
        assert_eq!(Meter::ALL.len(), METER_NAMES.len());
        assert_eq!(Meter::from_name("temp"), None);
    }

    // Tests [@ANCHOR: radioctl_core_vfo_other]
    // Tests [@ANCHOR: radioctl_core_vfo_name]
    // Tests [@ANCHOR: radioctl_core_vfo_from_name]
    // Tests [@ANCHOR: radioctl_core_units_vfo]
    #[test]
    fn vfo_names_round_trip() {
        for vfo in [Vfo::A, Vfo::B] {
            assert_eq!(Vfo::from_name(vfo.name()), Some(vfo));
        }
        assert_eq!(Vfo::from_name("c"), None);
        assert_eq!(Vfo::A.other(), Vfo::B);
        assert_eq!(Vfo::B.other(), Vfo::A);
    }

    // Tests [@ANCHOR: radioctl_core_hz_from_khz]
    // Tests [@ANCHOR: radioctl_core_units_hz]
    #[test]
    fn from_khz_scales_and_detects_overflow() {
        assert_eq!(Hz::from_khz(14_074), Some(Hz(14_074_000)));
        assert_eq!(Hz::from_khz(u64::MAX), None);
    }

    // Tests [@ANCHOR: radioctl_core_hz_as_mhz]
    #[test]
    fn as_mhz_displays_megahertz() {
        assert!((Hz(14_074_000).as_mhz() - 14.074).abs() < 1e-9);
    }
}
