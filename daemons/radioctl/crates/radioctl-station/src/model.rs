// SPDX-License-Identifier: AGPL-3.0-or-later
//! The station model: typed switch channels, devices with a power source and dependencies, and
//! station profiles. Everything here is data with validation; nothing touches hardware.

use crate::error::{StationError, StationErrorKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The longest any station time field (`*_ms`) may be: one hour. A larger value only comes from a
/// typo, and a `u64` of milliseconds added to an `Instant` overflows and panics.
pub const MAX_MS: u64 = 3_600_000;

// [@ANCHOR: radioctl_station_model_channel_id]
/// The name of a switch channel.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChannelId(pub String);

// [@ANCHOR: radioctl_station_model_device_id]
/// The name of a device (a radio, an amplifier and so on).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceId(pub String);

// [@ANCHOR: radioctl_station_model_value]
/// The value of a channel: a power or output channel is `Off` or `On`; a selector is `Off`
/// (every way open) or `Port(n)` with n from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Value {
    /// Off, open, released.
    Off,
    /// On, closed, asserted.
    On,
    /// Selector way n (from 1).
    Port(u32),
}

// [@ANCHOR: radioctl_station_model_amp_function]
/// What an amplifier or tuner control line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AmpFunction {
    /// Operate (on) or standby (off).
    Operate,
    /// Start the tune cycle (a pulse).
    Tune,
}

// [@ANCHOR: radioctl_station_model_channel_kind]
/// The typed kind of a switch channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChannelKind {
    /// On/off power. `inrush_stagger_ms` is the wait before the next power-on in a sequence;
    /// `min_off_ms` the shortest time it stays off before it may come on again.
    /// `shared_supply` is the opt-in shared-supply protection (Bruce, 2026-10-31): set it on a
    /// radio's power channel that also feeds an amplifier, antenna switch or other RF-path device,
    /// and powering that radio on is refused while any attached rig is keyed or its keyed state
    /// is unknown. Off (the default) means a radio's power-on passes every keyed state: an off
    /// radio cannot be keyed.
    Power {
        /// Contact or load rating, informational.
        #[serde(default)]
        rating_watts: Option<u32>,
        /// Stagger after switching on.
        #[serde(default)]
        inrush_stagger_ms: u64,
        /// Minimum off time.
        #[serde(default)]
        min_off_ms: u64,
        /// The channel also feeds an RF-path device: treat the radio's power-on as an RF-path
        /// change. Off by default.
        #[serde(default)]
        shared_supply: bool,
    },
    /// An n-way exclusive selector, break-before-make.
    Selector {
        /// Number of ways.
        ways: u32,
        /// Pause between opening the old way and closing the new one.
        #[serde(default)]
        settle_ms: u64,
    },
    /// A pulse of fixed width (a power button, a grounded line).
    Momentary {
        /// Pulse width.
        pulse_ms: u64,
    },
    /// A general digital output such as a band-decoder line.
    Output,
    /// A status sensor, debounced.
    Input {
        /// How long a new level must hold before it is believed.
        #[serde(default)]
        debounce_ms: u64,
    },
    /// An amplifier or tuner control line. `function = "operate"` is a binary output (on =
    /// operate, off = standby; standby is the safe state and must be declared); `function =
    /// "tune"` is a momentary pulse that starts a tuner or amplifier tune cycle (it only starts
    /// the device's own cycle; the station never keys a transmitter for it).
    Amplifier {
        /// The amplifier or tuner this line belongs to.
        device: DeviceId,
        /// What the line does.
        function: AmpFunction,
        /// Pulse width, for `tune` only.
        #[serde(default)]
        pulse_ms: u64,
        /// A status input (a fault or trip line, high = tripped) that must read low and known
        /// before the amplifier may be put in operate.
        #[serde(default)]
        fault_input: Option<ChannelId>,
    },
    /// A radio or amplifier key line. On a driver whose firmware times it (phase 3, the FX2) the
    /// switchboard never drives it; an amplifier key line on the CM6646 interface is driven by
    /// the host: [`crate::channel::Switchboard::amp_key`] hands it to the rig, which asserts it
    /// before the rig keys and releases it after the rig is unkeyed.
    Ptt {
        /// Longest key-down.
        max_on_ms: u64,
        /// Shortest time between key-downs.
        #[serde(default)]
        min_off_ms: u64,
        /// How the line is timed against the rig's keying.
        #[serde(default)]
        timing: KeyTiming,
    },
}

// [@ANCHOR: radioctl_station_model_key_timing]
/// How a key line is timed against the rig's keying. Only `immediate` exists: the line asserts
/// and releases together with the rig. A firmware-timed lead and tail (`lead_ms`, `tail_ms`) will
/// be a further variant once the interface's 8051 is programmed, without changing the channel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyTiming {
    /// No lead and no tail.
    #[default]
    Immediate,
}

// [@ANCHOR: radioctl_station_model_channel_def]
/// One switch channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDef {
    /// Its name.
    pub id: ChannelId,
    /// Its type.
    #[serde(flatten)]
    pub kind: ChannelKind,
    /// The name of the driver bank that carries it.
    pub driver: String,
    /// The first line on that bank (a selector uses `ways` consecutive lines).
    pub line: u32,
    /// What the channel does on host loss, at boot and on a release. Required for power and ptt.
    #[serde(default)]
    pub safe: Option<Value>,
    /// Free text.
    #[serde(default)]
    pub description: String,
    /// The rig this channel belongs to (the rig's name in the daemon configuration). A selector
    /// follows a rig's transmit band only for that rig; none means every rig.
    #[serde(default)]
    pub rig: Option<String>,
    /// Per-channel opt-out of band following (`band_follow = false`): the channel keeps whatever
    /// way is set by hand or by a profile although a `[[band_routes]]` entry names it.
    #[serde(default = "default_true")]
    pub band_follow: bool,
}

fn default_true() -> bool {
    true
}

impl ChannelDef {
    // [@ANCHOR: radioctl_station_channel_lines]
    /// The driver lines this channel uses.
    pub fn lines(&self) -> Vec<u32> {
        match self.kind {
            ChannelKind::Selector { ways, .. } => {
                (self.line..self.line.saturating_add(ways)).collect()
            }
            _ => vec![self.line],
        }
    }

    // [@ANCHOR: radioctl_station_channel_validate]
    /// Checks the channel on its own: a power or ptt channel needs a defined safe state, a safe
    /// state must fit the kind, times and sizes are sane.
    pub fn validate(&self) -> Result<(), StationError> {
        let bad = |m: String| {
            Err(StationError::new(
                StationErrorKind::Config,
                format!("channel {}: {m}", self.id.0),
            ))
        };
        if self.id.0.is_empty() || self.driver.is_empty() {
            return bad("needs a name and a driver".into());
        }
        match (&self.kind, self.safe) {
            (ChannelKind::Power { .. }, None) | (ChannelKind::Ptt { .. }, None) => {
                return bad("a power or ptt channel needs a defined safe state".into())
            }
            (ChannelKind::Power { .. }, Some(Value::Port(_))) => {
                return bad("a power channel's safe state is on or off".into())
            }
            (ChannelKind::Ptt { .. }, Some(Value::Port(_) | Value::On)) => {
                return bad("a ptt channel's safe state is off".into())
            }
            (ChannelKind::Selector { ways, .. }, Some(Value::Port(n))) if n == 0 || n > *ways => {
                return bad(format!("safe port {n} is not one of {ways} ways"))
            }
            (ChannelKind::Selector { .. }, Some(Value::On)) => {
                return bad("a selector's safe state is off or a port".into())
            }
            (ChannelKind::Momentary { .. } | ChannelKind::Input { .. }, Some(Value::Port(_))) => {
                return bad("a safe port needs a selector".into())
            }
            _ => {}
        }
        let times: &[u64] = match self.kind {
            ChannelKind::Power {
                inrush_stagger_ms,
                min_off_ms,
                ..
            } => &[inrush_stagger_ms, min_off_ms],
            ChannelKind::Selector { settle_ms, .. } => &[settle_ms],
            ChannelKind::Momentary { pulse_ms } => &[pulse_ms],
            ChannelKind::Input { debounce_ms } => &[debounce_ms],
            ChannelKind::Amplifier { pulse_ms, .. } => &[pulse_ms],
            ChannelKind::Ptt {
                max_on_ms,
                min_off_ms,
                ..
            } => &[max_on_ms, min_off_ms],
            ChannelKind::Output => &[],
        };
        if times.iter().any(|t| *t > MAX_MS) {
            return bad(format!("a time field is at most {MAX_MS} ms"));
        }
        match self.kind {
            ChannelKind::Selector { ways, .. } if !(1..=64).contains(&ways) => {
                bad("a selector has 1 to 64 ways".into())
            }
            ChannelKind::Selector { ways, .. } if self.line.checked_add(ways - 1).is_none() => {
                bad("the selector's ways run past the last line number".into())
            }
            ChannelKind::Momentary { pulse_ms } if pulse_ms == 0 || pulse_ms > 10_000 => {
                bad("a momentary pulse is 1 to 10000 ms".into())
            }
            ChannelKind::Ptt { max_on_ms: 0, .. } => {
                bad("a ptt channel needs a maximum on-time".into())
            }
            ChannelKind::Amplifier {
                function: AmpFunction::Tune,
                pulse_ms,
                ..
            } if pulse_ms == 0 || pulse_ms > 10_000 => bad("a tune pulse is 1 to 10000 ms".into()),
            ChannelKind::Amplifier {
                function: AmpFunction::Operate,
                ..
            } if self.safe != Some(Value::Off) => {
                bad("an operate channel needs safe = \"off\" (standby is the safe state)".into())
            }
            _ => Ok(()),
        }
    }
}

// [@ANCHOR: radioctl_station_model_device_kind]
/// What kind of equipment a device is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    /// A transceiver or receiver.
    Radio,
    /// A power amplifier.
    Amplifier,
    /// An antenna tuner.
    Tuner,
    /// A rotator.
    Rotator,
    /// A switch or relay box.
    Switch,
    /// The computer.
    Computer,
}

// [@ANCHOR: radioctl_station_model_power_source]
/// How a device is powered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum PowerSource {
    /// No switch: the device is always on.
    AlwaysOn,
    /// A power channel.
    Channel {
        /// The channel.
        channel: ChannelId,
    },
    /// A momentary line pulsed to power on (a power button); an optional second one to power off.
    Momentary {
        /// The pulse that powers on.
        on: ChannelId,
        /// The pulse that powers off, if the radio has one.
        #[serde(default)]
        off: Option<ChannelId>,
    },
}

// [@ANCHOR: radioctl_station_model_device_def]
/// One device in the station.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceDef {
    /// Its name.
    pub id: DeviceId,
    /// What it is.
    pub kind: DeviceKind,
    /// How it gets power.
    pub power: PowerSource,
    /// Devices that must be on before this one may be powered on, and are powered off after it.
    #[serde(default)]
    pub depends_on: Vec<DeviceId>,
    /// Selector channels that must have a way selected before this one may be powered on.
    #[serde(default)]
    pub needs_antenna: Vec<ChannelId>,
    /// Wait after power-on before the next step.
    #[serde(default)]
    pub settle_ms: u64,
    /// How long to wait for the device to answer (0: do not wait).
    #[serde(default)]
    pub ready_timeout_ms: u64,
    /// A wait before removing power in an orderly power-off (a tube amplifier cooling).
    #[serde(default)]
    pub off_delay_ms: u64,
    /// The owner states that this device has a stop path that does not depend on its power
    /// channel's driver: a hardware dead-man, or a plug-level auto-off timer. Required for an
    /// amplifier powered through a channel of the lowest assurance level (a mediated driver).
    #[serde(default)]
    pub external_deadman: bool,
}

// [@ANCHOR: radioctl_station_model_profile_step]
/// One step of a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ProfileStep {
    /// Power a device on (its dependencies must already be on).
    Power {
        /// The device.
        device: DeviceId,
    },
    /// Select a way on a selector channel.
    Select {
        /// The channel.
        channel: ChannelId,
        /// The way, from 1.
        port: u32,
    },
}

// [@ANCHOR: radioctl_station_model_profile_def]
/// A named group, for example "HF station on".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileDef {
    /// Its name.
    pub name: String,
    /// The steps in power-on order; power-off runs the power steps in reverse.
    pub steps: Vec<ProfileStep>,
    /// The longest the whole sequence may take.
    #[serde(default = "default_profile_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_profile_timeout_ms() -> u64 {
    120_000
}

// [@ANCHOR: radioctl_station_model_power_meter_def]
/// An external RF power meter: "the power meter for rig X" (`docs/DESIGN.md` decision 26).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerMeterDef {
    /// Its name, reported as the source of its readings.
    pub id: String,
    /// The rig whose transmit power it measures (the rig's name in the daemon configuration).
    pub for_rig: String,
    /// The driver: `kpa500` or `kpa1500`.
    pub driver: String,
    /// The serial port.
    pub port: String,
    /// The serial speed; the driver's default when absent.
    #[serde(default)]
    pub baud: Option<u32>,
    /// The unit the meter reports in: `w`, `dbm`, `dbw` or `dbmv50`; the driver's own when absent.
    #[serde(default)]
    pub unit: Option<String>,
    /// Loss of the coupler and attenuator in front of the meter, in tenths of a decibel (positive:
    /// the meter reads lower than the line). The amplifier meters need none.
    #[serde(default)]
    pub offset_db_tenths: i32,
    /// A reading older than this is no power.
    #[serde(default = "default_meter_stale_ms")]
    pub stale_ms: u64,
}

fn default_meter_stale_ms() -> u64 {
    3000
}

impl PowerMeterDef {
    // [@ANCHOR: radioctl_station_meterdef_validate]
    /// Checks the definition: a known driver, a unit that driver can report, sane limits.
    pub fn validate(&self) -> Result<(), StationError> {
        let bad = |m: String| {
            Err(StationError::new(
                StationErrorKind::Config,
                format!("power meter {}: {m}", self.id),
            ))
        };
        if self.id.is_empty() || self.for_rig.is_empty() || self.port.is_empty() {
            return bad("needs a name, a rig and a port".into());
        }
        let Some(driver) = crate::power_meter::MeterDriver::from_name(&self.driver) else {
            return bad(format!(
                "unknown driver {:?} (kpa500, kpa1500)",
                self.driver
            ));
        };
        if let Some(unit) = &self.unit {
            if radioctl_core::power::PowerUnit::from_name(unit) != Some(driver.unit()) {
                return bad(format!(
                    "{} reports {}, not {unit}",
                    self.driver,
                    driver.unit().name()
                ));
            }
        }
        if self.baud.is_some_and(|b| !(300..=921_600).contains(&b)) {
            return bad("baud is 300 to 921600".into());
        }
        if !(-1000..=1000).contains(&self.offset_db_tenths) {
            return bad("the offset is within 100 dB".into());
        }
        if !(100..=60_000).contains(&self.stale_ms) {
            return bad("stale_ms is 100 to 60000".into());
        }
        Ok(())
    }

    // [@ANCHOR: radioctl_station_meterdef_offset_db]
    /// The offset in decibels.
    pub fn offset_db(&self) -> f64 {
        f64::from(self.offset_db_tenths) / 10.0
    }
}

// [@ANCHOR: radioctl_station_model_station_def]
/// The whole station.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationDef {
    /// External RF power meters, one per rig at most.
    #[serde(default)]
    pub power_meters: Vec<PowerMeterDef>,
    /// Switch channels.
    #[serde(default)]
    pub channels: Vec<ChannelDef>,
    /// Devices.
    #[serde(default)]
    pub devices: Vec<DeviceDef>,
    /// Profiles.
    #[serde(default)]
    pub profiles: Vec<ProfileDef>,
    /// Band routes: which way of a selector channel serves which band (`[[band_routes]]`).
    #[serde(default)]
    pub band_routes: Vec<BandRouteDef>,
}

// [@ANCHOR: radioctl_station_model_band_route_def]
/// One `[[band_routes]]` entry: transmit frequencies from `low_hz` to `high_hz` inclusive select
/// `port` of the selector `channel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BandRouteDef {
    /// The selector channel.
    pub channel: ChannelId,
    /// Lowest frequency of the band, in hertz.
    pub low_hz: u64,
    /// Highest frequency of the band, in hertz.
    pub high_hz: u64,
    /// The way (from 1) to select.
    pub port: u32,
}

impl StationDef {
    // [@ANCHOR: radioctl_station_def_from_toml]
    /// Parses and validates a station definition.
    pub fn from_toml(text: &str) -> Result<StationDef, StationError> {
        let def: StationDef = toml::from_str(text)
            .map_err(|e| StationError::new(StationErrorKind::Config, format!("station: {e}")))?;
        def.validate()?;
        Ok(def)
    }

    // [@ANCHOR: radioctl_station_def_channel]
    /// A channel by name.
    pub fn channel(&self, id: &ChannelId) -> Option<&ChannelDef> {
        self.channels.iter().find(|c| &c.id == id)
    }

    // [@ANCHOR: radioctl_station_def_band_routes_for]
    /// The routes the rig named `rig` drives: a channel follows when it belongs to that rig (or
    /// to none in particular) and has not opted out with `band_follow = false`.
    pub fn band_routes_for(&self, rig: &str) -> Vec<crate::band_follow::BandRoute> {
        self.band_routes
            .iter()
            .filter(|r| {
                self.channel(&r.channel)
                    .is_some_and(|c| c.band_follow && c.rig.as_deref().is_none_or(|n| n == rig))
            })
            .map(|r| crate::band_follow::BandRoute {
                low: radioctl_core::units::Hz(r.low_hz),
                high: radioctl_core::units::Hz(r.high_hz),
                channel: r.channel.clone(),
                port: r.port,
            })
            .collect()
    }

    // [@ANCHOR: radioctl_station_def_device]
    /// A device by name.
    pub fn device(&self, id: &DeviceId) -> Option<&DeviceDef> {
        self.devices.iter().find(|d| &d.id == id)
    }

    // [@ANCHOR: radioctl_station_def_validate]
    /// Checks names, references, channel kinds, one device per power channel, that a
    /// `shared_supply` power channel powers a radio (anywhere else it would protect nothing),
    /// and that the dependency graph has no cycle.
    pub fn validate(&self) -> Result<(), StationError> {
        let bad = |m: String| Err(StationError::new(StationErrorKind::Config, m));
        let mut seen = BTreeSet::new();
        for c in &self.channels {
            c.validate()?;
            if !seen.insert(&c.id) {
                return bad(format!("channel {} is defined twice", c.id.0));
            }
            if matches!(
                c.kind,
                ChannelKind::Power {
                    shared_supply: true,
                    ..
                }
            ) && !self.devices.iter().any(|d| {
                d.kind == DeviceKind::Radio
                    && matches!(&d.power, PowerSource::Channel { channel } if *channel == c.id)
            }) {
                return bad(format!(
                    "channel {}: shared_supply applies to the power channel of a radio",
                    c.id.0
                ));
            }
        }
        let mut lines = BTreeSet::new();
        for c in &self.channels {
            for l in c.lines() {
                if !lines.insert((c.driver.clone(), l)) {
                    return bad(format!(
                        "driver {} line {l} is used by two channels",
                        c.driver
                    ));
                }
            }
        }
        for r in &self.band_routes {
            let ways = match self.channel(&r.channel).map(|c| &c.kind) {
                Some(ChannelKind::Selector { ways, .. }) => *ways,
                _ => {
                    return bad(format!(
                        "band route names {} which is not a selector",
                        r.channel.0
                    ))
                }
            };
            if r.low_hz > r.high_hz || r.port == 0 || r.port > ways {
                return bad(format!(
                    "band route for {}: needs low <= high and a port from 1 to {ways}",
                    r.channel.0
                ));
            }
        }
        let mut meters = BTreeSet::new();
        let mut meter_rigs = BTreeSet::new();
        for m in &self.power_meters {
            m.validate()?;
            if !meters.insert(&m.id) {
                return bad(format!("power meter {} is defined twice", m.id));
            }
            if !meter_rigs.insert(&m.for_rig) {
                return bad(format!("rig {} has two power meters", m.for_rig));
            }
        }
        let mut devs = BTreeSet::new();
        let mut powered = BTreeSet::new();
        for d in &self.devices {
            if !devs.insert(&d.id) {
                return bad(format!("device {} is defined twice", d.id.0));
            }
            if [d.settle_ms, d.ready_timeout_ms, d.off_delay_ms]
                .iter()
                .any(|t| *t > MAX_MS)
            {
                return bad(format!(
                    "device {}: a time field is at most {MAX_MS} ms",
                    d.id.0
                ));
            }
            let sources: Vec<(&ChannelId, bool)> = match &d.power {
                PowerSource::AlwaysOn => vec![],
                PowerSource::Channel { channel } => vec![(channel, false)],
                PowerSource::Momentary { on, off } => {
                    let mut v = vec![(on, true)];
                    v.extend(off.iter().map(|o| (o, true)));
                    v
                }
            };
            for (id, momentary) in sources {
                let Some(c) = self.channel(id) else {
                    return bad(format!("device {} uses unknown channel {}", d.id.0, id.0));
                };
                let ok = matches!(
                    (&c.kind, momentary),
                    (ChannelKind::Momentary { .. }, true) | (ChannelKind::Power { .. }, false)
                );
                if !ok {
                    return bad(format!(
                        "device {}: channel {} has the wrong type for a power source",
                        d.id.0, id.0
                    ));
                }
                if !powered.insert(id) {
                    return bad(format!("channel {} powers two devices", id.0));
                }
            }
            for a in &d.needs_antenna {
                match self.channel(a).map(|c| &c.kind) {
                    Some(ChannelKind::Selector { .. }) => {}
                    _ => {
                        return bad(format!(
                            "device {} needs {} which is not a selector",
                            d.id.0, a.0
                        ))
                    }
                }
            }
        }
        for d in &self.devices {
            for dep in &d.depends_on {
                if self.device(dep).is_none() {
                    return bad(format!("device {} depends on unknown {}", d.id.0, dep.0));
                }
            }
        }
        let mut operate = BTreeSet::new();
        for c in &self.channels {
            if let ChannelKind::Amplifier {
                device,
                function,
                fault_input,
                ..
            } = &c.kind
            {
                match self.device(device).map(|d| d.kind) {
                    Some(DeviceKind::Amplifier | DeviceKind::Tuner) => {}
                    _ => {
                        return bad(format!(
                            "channel {}: {} is not an amplifier or tuner device",
                            c.id.0, device.0
                        ))
                    }
                }
                if *function == AmpFunction::Operate && !operate.insert(device) {
                    return bad(format!("device {} has two operate channels", device.0));
                }
                if let Some(f) = fault_input {
                    if !matches!(
                        self.channel(f).map(|x| &x.kind),
                        Some(ChannelKind::Input { .. })
                    ) {
                        return bad(format!(
                            "channel {}: fault input {} is not an input channel",
                            c.id.0, f.0
                        ));
                    }
                }
            }
        }
        self.power_on_order()?;
        let mut names = BTreeSet::new();
        for p in &self.profiles {
            if !names.insert(&p.name) {
                return bad(format!("profile {} is defined twice", p.name));
            }
            if p.timeout_ms > MAX_MS {
                return bad(format!(
                    "profile {}: timeout_ms is at most {MAX_MS} ms",
                    p.name
                ));
            }
            for s in &p.steps {
                match s {
                    ProfileStep::Power { device } if self.device(device).is_none() => {
                        return bad(format!("profile {} powers unknown {}", p.name, device.0))
                    }
                    ProfileStep::Select { channel, port } => {
                        match self.channel(channel).map(|c| &c.kind) {
                            Some(ChannelKind::Selector { ways, .. })
                                if (1..=*ways).contains(port) => {}
                            _ => {
                                return bad(format!(
                                    "profile {}: bad selection {} port {port}",
                                    p.name, channel.0
                                ))
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    // [@ANCHOR: radioctl_station_def_power_on_order]
    /// Every device in an order where each follows the devices it depends on (ties by name);
    /// an error on a cycle. Power-off order is the reverse.
    pub fn power_on_order(&self) -> Result<Vec<DeviceId>, StationError> {
        let mut deps: BTreeMap<&DeviceId, BTreeSet<&DeviceId>> = BTreeMap::new();
        for d in &self.devices {
            deps.insert(&d.id, d.depends_on.iter().collect());
        }
        let mut order = Vec::new();
        while !deps.is_empty() {
            let ready: Vec<&DeviceId> = deps
                .iter()
                .filter(|(_, v)| v.is_empty())
                .map(|(k, _)| *k)
                .collect();
            let Some(next) = ready.first().copied() else {
                return Err(StationError::new(
                    StationErrorKind::Config,
                    "the device dependencies form a cycle",
                ));
            };
            deps.remove(next);
            for v in deps.values_mut() {
                v.remove(next);
            }
            order.push(next.clone());
        }
        Ok(order)
    }

    // [@ANCHOR: radioctl_station_def_dependents]
    /// Every device that depends on `id`, directly or not, in power-off order (the most
    /// dependent first).
    pub fn dependents(&self, id: &DeviceId) -> Vec<DeviceId> {
        let order = self.power_on_order().unwrap_or_default();
        let mut set = BTreeSet::new();
        set.insert(id.clone());
        for d in &order {
            if self
                .device(d)
                .is_some_and(|x| x.depends_on.iter().any(|p| set.contains(p)))
            {
                set.insert(d.clone());
            }
        }
        order
            .into_iter()
            .rev()
            .filter(|d| d != id && set.contains(d))
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SAMPLE: &str = r#"
[[channels]]
id = "radio_pwr"
type = "power"
driver = "bank"
line = 0
safe = "off"
[[channels]]
id = "amp_pwr"
type = "power"
driver = "bank"
line = 1
safe = "off"
min_off_ms = 500
[[channels]]
id = "ant"
type = "selector"
ways = 3
settle_ms = 20
driver = "bank"
line = 2
[[channels]]
id = "btn"
type = "momentary"
pulse_ms = 300
driver = "bank"
line = 5
[[devices]]
id = "ic7300"
kind = "radio"
power = { source = "channel", channel = "radio_pwr" }
settle_ms = 10
ready_timeout_ms = 1000
[[devices]]
id = "amp"
kind = "amplifier"
power = { source = "channel", channel = "amp_pwr" }
depends_on = ["ic7300"]
needs_antenna = ["ant"]
off_delay_ms = 100
[[profiles]]
name = "hf_on"
steps = [
  { action = "power", device = "ic7300" },
  { action = "select", channel = "ant", port = 2 },
  { action = "power", device = "amp" },
]
"#;

    // Tests [@ANCHOR: radioctl_station_def_from_toml]
    // Tests [@ANCHOR: radioctl_station_def_channel]
    // Tests [@ANCHOR: radioctl_station_def_device]
    // Tests [@ANCHOR: radioctl_station_def_power_on_order]
    // Tests [@ANCHOR: radioctl_station_def_dependents]
    // Tests [@ANCHOR: radioctl_station_channel_lines]
    // Tests [@ANCHOR: radioctl_station_model_station_def]
    // Tests [@ANCHOR: radioctl_station_model_profile_def]
    // Tests [@ANCHOR: radioctl_station_model_profile_step]
    // Tests [@ANCHOR: radioctl_station_model_device_def]
    // Tests [@ANCHOR: radioctl_station_model_device_kind]
    // Tests [@ANCHOR: radioctl_station_model_amp_function]
    // Tests [@ANCHOR: radioctl_station_model_device_id]
    // Tests [@ANCHOR: radioctl_station_model_channel_id]
    #[test]
    fn the_sample_station_parses_and_orders() {
        let def = StationDef::from_toml(SAMPLE).unwrap();
        assert_eq!(
            def.channel(&ChannelId("ant".into())).unwrap().lines(),
            vec![2, 3, 4]
        );
        assert!(def.device(&DeviceId("amp".into())).is_some());
        let order: Vec<String> = def
            .power_on_order()
            .unwrap()
            .into_iter()
            .map(|d| d.0)
            .collect();
        assert_eq!(order, vec!["ic7300", "amp"]);
        assert_eq!(
            def.dependents(&DeviceId("ic7300".into())),
            vec![DeviceId("amp".into())]
        );
    }

    // Tests [@ANCHOR: radioctl_station_channel_validate]
    #[test]
    fn a_selector_whose_ways_run_past_the_last_line_is_refused() {
        // line + ways saturated, so lines() came back short and a write indexed past its end.
        let text = SAMPLE.replace("line = 2", "line = 4294967294");
        let err = StationDef::from_toml(&text).unwrap_err();
        assert!(err.detail.contains("past the last line"), "{}", err.detail);
    }

    // Tests [@ANCHOR: radioctl_station_def_validate]
    // Tests [@ANCHOR: radioctl_station_channel_validate]
    #[test]
    fn a_time_field_past_one_hour_is_refused() {
        let over = MAX_MS + 1;
        let cases = [
            ("min_off_ms = 500", format!("min_off_ms = {over}")),
            ("min_off_ms = 500", format!("inrush_stagger_ms = {over}")),
            ("settle_ms = 20", format!("settle_ms = {over}")),
            ("settle_ms = 10", format!("settle_ms = {over}")),
            ("ready_timeout_ms = 1000", format!("ready_timeout_ms = {over}")),
            ("off_delay_ms = 100", format!("off_delay_ms = {over}")),
            ("name = \"hf_on\"", format!("name = \"hf_on\"\ntimeout_ms = {over}")),
            (
                "line = 5\n",
                format!("line = 5\n[[channels]]\nid = \"in\"\ntype = \"input\"\ndriver = \"bank\"\nline = 6\ndebounce_ms = {over}\n"),
            ),
        ];
        for (from, to) in cases {
            let err = StationDef::from_toml(&SAMPLE.replacen(from, &to, 1)).unwrap_err();
            assert!(err.detail.contains("3600000"), "{to}: {}", err.detail);
        }
        let at = format!("settle_ms = {MAX_MS}");
        assert!(StationDef::from_toml(&SAMPLE.replacen("settle_ms = 20", &at, 1)).is_ok());
    }

    // Tests [@ANCHOR: radioctl_station_def_validate]
    // Tests [@ANCHOR: radioctl_station_channel_validate]
    // Tests [@ANCHOR: radioctl_station_model_channel_kind]
    #[test]
    fn invalid_stations_are_refused() {
        let cases = [
            (SAMPLE.replacen("safe = \"off\"\n", "", 1), "safe state"),
            (SAMPLE.replace("line = 1", "line = 0"), "two channels"),
            (
                SAMPLE.replace("depends_on = [\"ic7300\"]", "depends_on = [\"amp\"]"),
                "cycle",
            ),
            (
                SAMPLE.replace("depends_on = [\"ic7300\"]", "depends_on = [\"nope\"]"),
                "unknown",
            ),
            (
                SAMPLE.replace("needs_antenna = [\"ant\"]", "needs_antenna = [\"amp_pwr\"]"),
                "selector",
            ),
            (SAMPLE.replace("port = 2", "port = 9"), "bad selection"),
            (SAMPLE.replace("pulse_ms = 300", "pulse_ms = 0"), "pulse"),
            (
                SAMPLE.replacen("safe = \"off\"", "safe = { port = 1 }", 1),
                "on or off",
            ),
            (
                SAMPLE.replace("channel = \"amp_pwr\"", "channel = \"radio_pwr\""),
                "powers two",
            ),
            // shared_supply on the amplifier's power channel protects nothing: refused
            (
                SAMPLE.replacen(
                    "min_off_ms = 500",
                    "min_off_ms = 500\nshared_supply = true",
                    1,
                ),
                "shared_supply",
            ),
        ];
        // shared_supply on a radio's power channel is accepted, and is off by default
        let def = StationDef::from_toml(&SAMPLE.replacen(
            "safe = \"off\"",
            "safe = \"off\"\nshared_supply = true",
            1,
        ))
        .unwrap();
        assert!(matches!(
            def.channel(&ChannelId("radio_pwr".into())).unwrap().kind,
            ChannelKind::Power {
                shared_supply: true,
                ..
            }
        ));
        assert!(matches!(
            StationDef::from_toml(SAMPLE)
                .unwrap()
                .channel(&ChannelId("radio_pwr".into()))
                .unwrap()
                .kind,
            ChannelKind::Power {
                shared_supply: false,
                ..
            }
        ));
        for (text, want) in cases {
            let err = StationDef::from_toml(&text).unwrap_err();
            assert_eq!(err.kind, StationErrorKind::Config);
            assert!(err.detail.contains(want), "{want}: {}", err.detail);
        }
        assert!(StationDef::from_toml("not toml [").is_err());
    }

    // Tests [@ANCHOR: radioctl_station_meterdef_validate]
    // Tests [@ANCHOR: radioctl_station_meterdef_offset_db]
    // Tests [@ANCHOR: radioctl_station_model_power_meter_def]
    // Tests [@ANCHOR: radioctl_station_model_power_source]
    #[test]
    fn power_meters_are_validated_one_per_rig() {
        let meter = |extra: &str| {
            format!(
                "[[power_meters]]\nid = \"amp\"\nfor_rig = \"kx3\"\ndriver = \"kpa1500\"\nport = \"/dev/ttyUSB1\"\n{extra}"
            )
        };
        let def =
            StationDef::from_toml(&meter("offset_db_tenths = 305\nunit = \"w\"\n")).expect("ok");
        assert_eq!(def.power_meters[0].stale_ms, 3000);
        assert!((def.power_meters[0].offset_db() - 30.5).abs() < 1e-9);
        for bad in [
            "unit = \"dbm\"\n",
            "baud = 12\n",
            "stale_ms = 5\n",
            "offset_db_tenths = 5000\n",
        ] {
            assert!(StationDef::from_toml(&meter(bad)).is_err(), "{bad}");
        }
        assert!(StationDef::from_toml(&meter("").replace("kpa1500", "lp100a")).is_err());
        // The same rig twice, or the same name twice.
        let twice = format!(
            "{}{}",
            meter(""),
            meter("").replace("id = \"amp\"", "id = \"amp2\"")
        );
        assert!(StationDef::from_toml(&twice).is_err());
        let same_name = format!("{}{}", meter(""), meter("").replace("kx3", "ic7300"));
        assert!(StationDef::from_toml(&same_name).is_err());
    }
}
