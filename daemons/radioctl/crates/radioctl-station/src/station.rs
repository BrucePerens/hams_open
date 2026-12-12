// SPDX-License-Identifier: AGPL-3.0-or-later
//! The station: the dependency graph, profiles and interlocks over a [`Switchboard`].
//!
//! Every command that switches anything passes the same guard first, and the guard classifies
//! the command by what it does to the RF path ([`Action`]). The rule, decided by Bruce on
//! 2026-10-31 (emergency operations are never blocked; memory note
//! `security-must-not-block-emergency-ops`):
//!
//! - **Power-off** of any device (the amplifier or the rig, including the standby step that an
//!   amplifier power-off begins with) passes in EVERY keyed state: known keyed, unknown and
//!   unkeyed. It can only stop a transmission. It needs no confirmation and no password.
//! - **Power-on of a radio** passes in EVERY keyed state too: an off radio cannot be keyed, and a
//!   radio whose link dropped must be power-cyclable. No confirmation, no password. The one
//!   exception is opt-in: a power channel marked `shared_supply = true` in the station
//!   definition (it also feeds an amplifier, antenna switch or other RF-path device) makes that
//!   radio's power-on an RF-path change. Off by default.
//! - **Everything that could hot-switch an RF path** (antenna selection, amplifier power-on and
//!   operate, band switching, any other output) is refused while any rig is known keyed
//!   (`Refused`) or its keyed state is unknown (`KeyedUnknown`).
//! - [`Station::all_off`], the emergency all-off, is never blocked and does not look at the keyed
//!   state at all.
//!
//! Nothing here opens the transmit gate: the gate is `radioctl-core`'s, closed by default, and no
//! keyed state and no power command of the station opens it.

use crate::channel::{Assurance, BoxFuture, StationEvent, Switchboard};
use crate::error::{StationError, StationErrorKind};
use crate::model::{
    AmpFunction, ChannelDef, ChannelId, ChannelKind, DeviceDef, DeviceId, DeviceKind, PowerSource,
    ProfileStep, StationDef, Value,
};
use radioctl_core::capability::Capability;
use radioctl_core::op::{Field, Observation};
use radioctl_core::rig::{Freshness, RigHandle};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{sleep, timeout, Instant};

// [@ANCHOR: radioctl_station_station_key_state]
/// Whether a transmitter is keyed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    /// Known not to be transmitting.
    Unkeyed,
    /// Transmitting, or its PTT reads on.
    Keyed,
    /// Could not be determined.
    Unknown,
}

/// A source of keyed state for the interlock: a rig handle, or a hardware PTT input.
pub trait KeyedSource: Send + Sync {
    /// A name for messages.
    fn name(&self) -> String;
    /// The current keyed state.
    fn key_state(&self) -> BoxFuture<'_, KeyState>;
}

impl KeyedSource for RigHandle {
    // [@ANCHOR: radioctl_station_rig_name]
    /// The rig id.
    fn name(&self) -> String {
        self.id().to_string()
    }

    // [@ANCHOR: radioctl_station_rig_key_state]
    /// Keyed state from the rig handle: unknown when the link is down; the rig's own PTT read
    /// (always asked of the rig, never an older answer) when it has `read-ptt`; otherwise the
    /// cached PTT observation, and unknown when there is none. A read that fails (timeout, I/O
    /// error, a reply that is not a PTT answer) is unknown, never unkeyed. A rig whose PTT reply
    /// is one unframed byte ([`RigHandle::ptt_unframed`]) is believed unkeyed only when two
    /// consecutive reads both say so; a read that says keyed wins. Nothing here opens the
    /// transmit gate or transmits.
    fn key_state(&self) -> BoxFuture<'_, KeyState> {
        Box::pin(async move {
            if !self.link_up() {
                return KeyState::Unknown;
            }
            if self.capabilities().has(Capability::ReadPtt) {
                let reads = if self.ptt_unframed() { 2 } else { 1 };
                for _ in 0..reads {
                    match self.ptt(Freshness::Fresh).await {
                        Ok(c) if c.value => return KeyState::Keyed,
                        Ok(_) => {}
                        Err(_) => return KeyState::Unknown,
                    }
                }
                return KeyState::Unkeyed;
            }
            match self.cached(Field::Ptt).map(|c| c.value) {
                Some(Observation::Ptt(true)) => KeyState::Keyed,
                Some(Observation::Ptt(false)) => KeyState::Unkeyed,
                _ => KeyState::Unknown,
            }
        })
    }
}

/// Answers whether a device is up and answering after power-on.
pub trait Readiness: Send + Sync {
    /// Whether `device` answers now.
    fn is_ready(&self, device: &DeviceId) -> BoxFuture<'_, bool>;
}

// [@ANCHOR: radioctl_station_station_cat_power]
/// Turning a radio on and off over CAT (its rig's `power-control`), for a radio that has no power
/// channel. The station calls it only from [`Station::power_on_cat`] and
/// [`Station::power_off_cat`], after the interlock for the action's class has passed.
pub trait CatPower: Send + Sync {
    /// Whether `device` has a rig that can be switched over CAT.
    fn can_set_power(&self, device: &DeviceId) -> bool;
    /// Switches the radio on or off over CAT. On returns once the wake sequence and the boot wait
    /// are done; the radio may still need a moment before it answers.
    fn set_power(&self, device: &DeviceId, on: bool) -> BoxFuture<'_, Result<(), StationError>>;
    /// Whether the radio answers a read now (the power read where it has one, else a frequency
    /// read); a radio that is off is silent, which is `false`, not an error.
    fn answers(&self, device: &DeviceId) -> BoxFuture<'_, bool>;
}

// [@ANCHOR: radioctl_station_station_all_off_report]
/// The result of an all-off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllOffReport {
    /// Power channels driven off, in the order done.
    pub off: Vec<ChannelId>,
    /// Power channels that could not be driven off, with the reason.
    pub failed: Vec<(ChannelId, String)>,
}

// [@ANCHOR: radioctl_station_station_action]
/// What a command does to the RF path, which decides how the keyed state treats it (Bruce,
/// 2026-10-31).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Powers a device off (an amplifier's standby included): it can only stop a transmission,
    /// so it passes every keyed state, known keyed and unknown alike.
    PowerOff,
    /// Powers on a radio whose power channel is not a shared supply: an off radio cannot be
    /// keyed, so it passes every keyed state.
    PowerOnRadio,
    /// Anything that could hot-switch an RF path (antenna, amplifier power-on, band, outputs):
    /// refused while a rig is known keyed or its keyed state is unknown.
    RfPath,
}

// [@ANCHOR: radioctl_station_station_station]
/// A station: the definition, its switchboard and its interlock sources.
pub struct Station {
    def: StationDef,
    board: Arc<Switchboard>,
    keyed: Vec<Arc<dyn KeyedSource>>,
    ready: Option<Arc<dyn Readiness>>,
}

const ALL_OFF_STEP_TIMEOUT: Duration = Duration::from_secs(3);
const READY_POLL: Duration = Duration::from_millis(100);

fn refused(m: String) -> StationError {
    StationError::new(StationErrorKind::Refused, m)
}

impl Station {
    // [@ANCHOR: radioctl_station_station_new]
    /// Builds a station over a switchboard that has every channel of `def`. Nothing is switched.
    pub fn new(
        def: StationDef,
        board: Arc<Switchboard>,
        keyed: Vec<Arc<dyn KeyedSource>>,
        ready: Option<Arc<dyn Readiness>>,
    ) -> Result<Station, StationError> {
        def.validate()?;
        for c in &def.channels {
            board.def(&c.id)?;
        }
        for d in &def.devices {
            if let (DeviceKind::Amplifier, PowerSource::Channel { channel }) = (d.kind, &d.power) {
                if board.assurance(channel)? == Assurance::Mediated && !d.external_deadman {
                    return Err(StationError::new(
                        StationErrorKind::Config,
                        format!(
                            "amplifier {} is powered through a channel that goes through another \
                             system; declare external_deadman = true to say it \
                             also has a hardware dead-man or plug-level auto-off",
                            d.id.0
                        ),
                    ));
                }
            }
        }
        Ok(Station {
            def,
            board,
            keyed,
            ready,
        })
    }

    // [@ANCHOR: radioctl_station_station_power_assurance]
    /// The assurance level of the channel that powers a device (`None`: always on, or a
    /// momentary power button, or an unknown device).
    pub fn power_assurance(&self, device: &DeviceId) -> Option<Assurance> {
        match &self.def.device(device)?.power {
            PowerSource::Channel { channel } => self.board.assurance(channel).ok(),
            _ => None,
        }
    }

    // [@ANCHOR: radioctl_station_station_board]
    /// The switchboard, for status and events. Switching goes through the station.
    pub fn board(&self) -> &Arc<Switchboard> {
        &self.board
    }

    // [@ANCHOR: radioctl_station_station_def]
    /// The definition.
    pub fn def(&self) -> &StationDef {
        &self.def
    }

    // [@ANCHOR: radioctl_station_station_guard]
    /// The interlock for an RF-path command: errors unless every keyed source reports unkeyed.
    /// A refusal is an event.
    pub async fn guard(&self, what: &str) -> Result<(), StationError> {
        self.guard_action(Action::RfPath, what).await
    }

    // [@ANCHOR: radioctl_station_station_guard_action]
    /// The interlock with the action's class (Bruce, 2026-10-31): an [`Action::PowerOff`] and an
    /// [`Action::PowerOnRadio`] pass whatever the keyed state (one can only stop a transmission,
    /// the other powers a radio that cannot be keyed while off); an [`Action::RfPath`] command is
    /// refused while a source is keyed or its keyed state is unknown. A refusal is an event.
    /// Nothing here touches the transmit gate.
    pub async fn guard_action(&self, action: Action, what: &str) -> Result<(), StationError> {
        if action != Action::RfPath {
            return Ok(());
        }
        for s in &self.keyed {
            let (kind, why) = match s.key_state().await {
                KeyState::Unkeyed => continue,
                KeyState::Keyed => (StationErrorKind::Refused, format!("{} is keyed", s.name())),
                KeyState::Unknown => (
                    StationErrorKind::KeyedUnknown,
                    format!("cannot tell whether {} is keyed", s.name()),
                ),
            };
            self.board.emit(StationEvent::Refused {
                what: what.to_string(),
                why: why.clone(),
            });
            return Err(StationError::new(kind, format!("{what}: {why}")));
        }
        Ok(())
    }

    // [@ANCHOR: radioctl_station_station_power_on_action]
    /// The class of powering device `id` on, for callers that must know before they start (a
    /// reboot is refused up front rather than after cutting power).
    pub fn power_on_action(&self, id: &DeviceId) -> Result<Action, StationError> {
        Ok(self.classify_on(self.device(id)?))
    }

    // [@ANCHOR: radioctl_station_station_classify_on]
    /// The class of powering `d` on: a radio is [`Action::PowerOnRadio`] unless its power channel
    /// is marked `shared_supply` (then, like any other device, [`Action::RfPath`]).
    fn classify_on(&self, d: &DeviceDef) -> Action {
        if d.kind != DeviceKind::Radio {
            return Action::RfPath;
        }
        let shared = matches!(
            self.power_kind(d),
            ChannelKind::Power {
                shared_supply: true,
                ..
            }
        );
        if shared {
            Action::RfPath
        } else {
            Action::PowerOnRadio
        }
    }

    // [@ANCHOR: radioctl_station_station_classify_channel]
    /// The class of setting a channel by hand: off on a power channel is [`Action::PowerOff`]; on
    /// for the power channel of a radio follows [`Station::classify_on`]; the rest is RF path.
    fn classify_channel(&self, id: &ChannelId, value: Value) -> Action {
        // Switching off a power channel, or an amplifier to standby, can only reduce RF.
        let is_power = self.def.channel(id).is_some_and(|c| {
            matches!(
                c.kind,
                ChannelKind::Power { .. }
                    | ChannelKind::Amplifier {
                        function: AmpFunction::Operate,
                        ..
                    }
            )
        });
        match value {
            Value::Off if is_power => Action::PowerOff,
            Value::On => self
                .def
                .devices
                .iter()
                .find(|d| matches!(&d.power, PowerSource::Channel { channel } if channel == id))
                .map_or(Action::RfPath, |d| self.classify_on(d)),
            _ => Action::RfPath,
        }
    }

    // [@ANCHOR: radioctl_station_station_classify_pulse]
    /// The class of pulsing a momentary line: a device's off line is [`Action::PowerOff`], its on
    /// line follows [`Station::classify_on`], any other line is RF path.
    fn classify_pulse(&self, id: &ChannelId) -> Action {
        for d in &self.def.devices {
            if let PowerSource::Momentary { on, off } = &d.power {
                if off.as_ref() == Some(id) {
                    return Action::PowerOff;
                }
                if on == id {
                    return self.classify_on(d);
                }
            }
        }
        Action::RfPath
    }

    fn device(&self, id: &DeviceId) -> Result<&DeviceDef, StationError> {
        self.def.device(id).ok_or_else(|| {
            StationError::new(StationErrorKind::Unknown, format!("no device {}", id.0))
        })
    }

    // [@ANCHOR: radioctl_station_station_device_power]
    /// The known power state of a device: always-on is `On`; a channel's confirmed value, or, on a
    /// `Recorded` board (no read-back, allowed for every channel), the driver's record of
    /// acknowledged writes; `None` when unknown (a momentary-powered device has no power sensor
    /// here). `power_assurance` says which kind of knowledge it is.
    pub fn device_power(&self, id: &DeviceId) -> Result<Option<Value>, StationError> {
        Ok(match &self.device(id)?.power {
            PowerSource::AlwaysOn => Some(Value::On),
            PowerSource::Channel { channel } => self.board.known(channel)?,
            PowerSource::Momentary { .. } => None,
        })
    }

    // [@ANCHOR: radioctl_station_station_set_channel]
    /// Sets a power, output or selector channel by hand, behind the interlock. A power channel
    /// that powers an amplifier-like device still gets the same refusals as `power_on`.
    pub async fn set_channel(&self, id: &ChannelId, value: Value) -> Result<(), StationError> {
        let action = self.classify_channel(id, value);
        let what = format!("set {}", id.0);
        let _switching = if action == Action::RfPath {
            Some(radioctl_core::tx_switch::switching().await)
        } else {
            None
        };
        self.guard_action(action, &what).await?;
        if value == Value::On {
            if let Some(d) = self
                .def
                .devices
                .iter()
                .find(|d| matches!(&d.power, PowerSource::Channel { channel } if channel == id))
            {
                self.check_power_on(d)?;
            }
        }
        if value == Value::On {
            if let Some(c) = self.def.channel(id) {
                self.check_operate(c)?;
            }
        }
        if action == Action::RfPath {
            let check =
                || -> BoxFuture<'_, Result<(), StationError>> { Box::pin(self.guard(&what)) };
            return self
                .board
                .set_checked(id, value, Some(&check))
                .await
                .map(|_| ());
        }
        self.board.set(id, value).await.map(|_| ())
    }

    // [@ANCHOR: radioctl_station_station_check_operate]
    /// The refusals for putting an amplifier in operate: its device must be known powered on,
    /// and its fault input, when it has one, must be confirmed clear (a tripped or unknown fault
    /// line refuses: fail closed). Other channels pass.
    fn check_operate(&self, c: &ChannelDef) -> Result<(), StationError> {
        let ChannelKind::Amplifier {
            device,
            function: AmpFunction::Operate,
            fault_input,
            ..
        } = &c.kind
        else {
            return Ok(());
        };
        self.check_amp_powered(device)?;
        if let Some(fault) = fault_input {
            match self.board.status(fault)?.confirmed {
                Some(Value::Off) => {}
                Some(_) => {
                    return Err(refused(format!(
                        "{} will not go to operate: fault line {} is tripped",
                        device.0, fault.0
                    )))
                }
                None => {
                    return Err(refused(format!(
                        "{} will not go to operate: fault line {} is unknown",
                        device.0, fault.0
                    )))
                }
            }
        }
        Ok(())
    }

    // [@ANCHOR: radioctl_station_station_check_amp_powered]
    /// Refuses unless the amplifier or tuner is known powered on (confirmed, or recorded on a
    /// board that cannot be read back).
    fn check_amp_powered(&self, device: &DeviceId) -> Result<(), StationError> {
        if self.device_power(device)? != Some(Value::On) {
            return Err(refused(format!(
                "{} is not known to be powered on",
                device.0
            )));
        }
        Ok(())
    }

    // [@ANCHOR: radioctl_station_station_standby]
    /// Puts a device's amplifier channel in standby before its power goes, best effort: a failure
    /// is already an event on the switchboard and does not stop the power-off, because removing
    /// power is the safe direction.
    async fn standby(&self, device: &DeviceId) {
        let operate = self.def.channels.iter().find(|c| {
            matches!(&c.kind, ChannelKind::Amplifier { device: d, function: AmpFunction::Operate, .. } if d == device)
        });
        if let Some(c) = operate {
            if self.board.status(&c.id).map(|s| s.confirmed) != Ok(Some(Value::Off)) {
                let _ = self.board.set(&c.id, Value::Off).await;
            }
        }
    }

    // [@ANCHOR: radioctl_station_station_select]
    /// Selects a way on a selector, behind the interlock. Holds the process-wide switch lock
    /// ([`radioctl_core::tx_switch::switching`]) for the whole switch, so a command that keys
    /// through radioctl waits for it and it waits for one in progress, and re-reads the keyed
    /// state of every rig before each relay write. Keying that bypasses radioctl (a hardware PTT
    /// line, a front-panel key) cannot be held off; it is caught at the next check, and that
    /// case needs a PTT inhibit in hardware.
    pub async fn select(&self, id: &ChannelId, port: u32) -> Result<(), StationError> {
        let what = format!("select {} {port}", id.0);
        let _switching = radioctl_core::tx_switch::switching().await;
        self.guard(&what).await?;
        let check = || -> BoxFuture<'_, Result<(), StationError>> { Box::pin(self.guard(&what)) };
        self.board
            .set_checked(id, Value::Port(port), Some(&check))
            .await
            .map(|_| ())
    }

    // [@ANCHOR: radioctl_station_station_pulse]
    /// Pulses a momentary channel, behind the interlock (and, for an RF-path line, the switch lock
    /// [`radioctl_core::tx_switch::switching`]).
    pub async fn pulse(&self, id: &ChannelId) -> Result<(), StationError> {
        let action = self.classify_pulse(id);
        // An RF-path pulse (an amplifier's tune button) is a relay write like a switch: it
        // excludes keying through radioctl for as long as it takes.
        let _switching = if action == Action::RfPath {
            Some(radioctl_core::tx_switch::switching().await)
        } else {
            None
        };
        self.guard_action(action, &format!("pulse {}", id.0))
            .await?;
        if let Some(ChannelKind::Amplifier {
            device,
            function: AmpFunction::Tune,
            ..
        }) = self.def.channel(id).map(|c| &c.kind)
        {
            self.check_amp_powered(device)?;
        }
        if let Some(d) = self
            .def
            .devices
            .iter()
            .find(|d| matches!(&d.power, PowerSource::Momentary { on, .. } if on == id))
        {
            self.check_power_on(d)?;
        }
        self.board.pulse(id).await
    }

    // [@ANCHOR: radioctl_station_station_check_power_on]
    /// The dependency refusals: dependencies known on, required antennas selected.
    fn check_power_on(&self, d: &DeviceDef) -> Result<(), StationError> {
        for dep in &d.depends_on {
            if self.device_power(dep)? != Some(Value::On) {
                return Err(refused(format!("{} needs {} on first", d.id.0, dep.0)));
            }
        }
        for a in &d.needs_antenna {
            if !matches!(self.board.known(a)?, Some(Value::Port(_))) {
                return Err(refused(format!(
                    "{} needs an antenna selected on {}",
                    d.id.0, a.0
                )));
            }
        }
        Ok(())
    }

    // [@ANCHOR: radioctl_station_station_power_on]
    /// Powers a device on, behind the interlock for its class (a radio passes every keyed state
    /// unless its power channel is a `shared_supply`; any other device is refused while anything
    /// is keyed or unknown), and refused while a device it depends on is not confirmed on, or
    /// while a required antenna selector has no confirmed way. Then the settle
    /// wait, and, when the device has a ready timeout and a [`Readiness`] source, waits for it to
    /// answer.
    pub async fn power_on(&self, id: &DeviceId) -> Result<(), StationError> {
        self.power_on_inner(id, None).await
    }

    // [@ANCHOR: radioctl_station_station_power_on_cat]
    /// [`Station::power_on`] for a radio with no power channel, switched over CAT by `cat`: the
    /// same class (a radio is [`Action::PowerOnRadio`]), the same interlock call and the same
    /// dependency checks, then the CAT command instead of a channel write. A device that has a
    /// power channel or button is powered through it as usual.
    pub async fn power_on_cat(
        &self,
        id: &DeviceId,
        cat: &dyn CatPower,
    ) -> Result<(), StationError> {
        self.power_on_inner(id, Some(cat)).await
    }

    // [@ANCHOR: radioctl_station_station_power_on_inner]
    /// The one power-on: `cat` is only used by a radio whose power source is `AlwaysOn`.
    async fn power_on_inner(
        &self,
        id: &DeviceId,
        cat: Option<&dyn CatPower>,
    ) -> Result<(), StationError> {
        let d = self.device(id)?.clone();
        let action = self.classify_on(&d);
        // Powering on an RF-path device (an amplifier) is a relay write like a switch: it excludes
        // keying through radioctl from the keyed-state check to the write, not the settle wait.
        let switching = if action == Action::RfPath {
            Some(radioctl_core::tx_switch::switching().await)
        } else {
            None
        };
        self.guard_action(action, &format!("power on {}", id.0))
            .await?;
        self.check_power_on(&d)?;
        match &d.power {
            PowerSource::AlwaysOn => {
                match cat.filter(|c| d.kind == DeviceKind::Radio && c.can_set_power(id)) {
                    Some(cat) => cat.set_power(id, true).await?,
                    None => return Ok(()),
                }
            }
            PowerSource::Channel { channel } => {
                self.board.set(channel, Value::On).await?;
            }
            PowerSource::Momentary { on, .. } => self.board.pulse(on).await?,
        }
        drop(switching);
        if let ChannelKind::Power {
            inrush_stagger_ms, ..
        } = self.power_kind(&d)
        {
            sleep(Duration::from_millis(inrush_stagger_ms)).await;
        }
        sleep(Duration::from_millis(d.settle_ms)).await;
        self.wait_ready(&d).await
    }

    // [@ANCHOR: radioctl_station_station_power_kind]
    /// The channel kind that powers a device (an output kind for none).
    fn power_kind(&self, d: &DeviceDef) -> ChannelKind {
        match &d.power {
            PowerSource::Channel { channel } => self.def.channel(channel).map(|c| c.kind.clone()),
            _ => None,
        }
        .unwrap_or(ChannelKind::Output)
    }

    // [@ANCHOR: radioctl_station_station_wait_ready]
    /// Waits for a device to answer, up to its ready timeout.
    async fn wait_ready(&self, d: &DeviceDef) -> Result<(), StationError> {
        let Some(ready) = self.ready.as_ref().filter(|_| d.ready_timeout_ms > 0) else {
            return Ok(());
        };
        let deadline = Instant::now() + Duration::from_millis(d.ready_timeout_ms);
        while !ready.is_ready(&d.id).await {
            if Instant::now() >= deadline {
                return Err(StationError::new(
                    StationErrorKind::Timeout,
                    format!("{} did not answer within {} ms", d.id.0, d.ready_timeout_ms),
                ));
            }
            sleep(READY_POLL).await;
        }
        Ok(())
    }

    // [@ANCHOR: radioctl_station_station_power_off]
    /// Orderly power-off: never refused for the keyed state (known keyed, unknown or unkeyed:
    /// cutting power can only stop a transmission, Bruce 2026-10-31), no confirmation, no
    /// password. Devices that depend on this one go first, the most dependent first, each after
    /// its own off delay. Returns the devices powered off, in order.
    pub async fn power_off(&self, id: &DeviceId) -> Result<Vec<DeviceId>, StationError> {
        self.power_off_inner(id, None).await
    }

    // [@ANCHOR: radioctl_station_station_power_off_cat]
    /// [`Station::power_off`] for a radio with no power channel, switched off over CAT by `cat`:
    /// the same never-refused interlock call ([`Action::PowerOff`]) and the same dependents-first
    /// order, then the CAT command instead of a channel write.
    pub async fn power_off_cat(
        &self,
        id: &DeviceId,
        cat: &dyn CatPower,
    ) -> Result<Vec<DeviceId>, StationError> {
        self.power_off_inner(id, Some(cat)).await
    }

    // [@ANCHOR: radioctl_station_station_power_off_inner]
    /// The one power-off: `cat` is only used by a radio whose power source is `AlwaysOn`.
    async fn power_off_inner(
        &self,
        id: &DeviceId,
        cat: Option<&dyn CatPower>,
    ) -> Result<Vec<DeviceId>, StationError> {
        let target = self.device(id)?.clone();
        self.guard_action(Action::PowerOff, &format!("power off {}", id.0))
            .await?;
        let mut order = self.def.dependents(id);
        order.push(id.clone());
        let mut done = Vec::new();
        for dev in order {
            let d = self.device(&dev)?.clone();
            if matches!(self.device_power(&dev)?, Some(Value::Off)) {
                continue;
            }
            self.guard_action(Action::PowerOff, &format!("power off {}", dev.0))
                .await?;
            self.standby(&dev).await;
            sleep(Duration::from_millis(d.off_delay_ms)).await;
            match &d.power {
                PowerSource::AlwaysOn => {
                    let over_cat =
                        cat.filter(|c| d.kind == DeviceKind::Radio && c.can_set_power(&dev));
                    match over_cat {
                        Some(cat) => {
                            cat.set_power(&dev, false).await?;
                            done.push(dev);
                        }
                        None if d.id == target.id => {
                            return Err(refused(format!("{} has no power switch", d.id.0)));
                        }
                        None => {}
                    }
                }
                PowerSource::Channel { channel } => {
                    self.board.set(channel, Value::Off).await?;
                    done.push(dev);
                }
                PowerSource::Momentary { off: Some(off), .. } => {
                    self.board.pulse(off).await?;
                    done.push(dev);
                }
                PowerSource::Momentary { off: None, .. } => {
                    return Err(refused(format!("{} has no power-off line", d.id.0)));
                }
            }
        }
        Ok(done)
    }

    // [@ANCHOR: radioctl_station_station_run_profile]
    /// Runs a profile's steps in order within its timeout, with a `Step` event at each. A device
    /// already on is skipped. The first failure stops the sequence and is returned; nothing that
    /// was switched on is switched back off automatically.
    pub async fn run_profile(&self, name: &str) -> Result<(), StationError> {
        let p = self.profile(name)?.clone();
        let run = async {
            for (i, step) in p.steps.iter().enumerate() {
                let detail = format!("{step:?}");
                self.board.emit(StationEvent::Step {
                    name: p.name.clone(),
                    index: i,
                    detail: detail.clone(),
                });
                match step {
                    ProfileStep::Power { device } => {
                        if self.device_power(device)? != Some(Value::On) {
                            self.power_on(device).await
                        } else {
                            Ok(())
                        }
                    }
                    ProfileStep::Select { channel, port } => self.select(channel, *port).await,
                }
                .inspect_err(|e| {
                    self.board.emit(StationEvent::Step {
                        name: p.name.clone(),
                        index: i,
                        detail: format!("failed: {}", e.detail),
                    });
                })?;
            }
            Ok(())
        };
        match timeout(Duration::from_millis(p.timeout_ms), run).await {
            Ok(r) => r,
            Err(_) => Err(StationError::new(
                StationErrorKind::Timeout,
                format!("profile {name} ran past {} ms", p.timeout_ms),
            )),
        }
    }

    // [@ANCHOR: radioctl_station_station_stop_profile]
    /// Powers off the devices a profile powers on, in reverse order, with the off delays and the
    /// dependents-first rule.
    pub async fn stop_profile(&self, name: &str) -> Result<(), StationError> {
        let p = self.profile(name)?.clone();
        let devices: Vec<DeviceId> = p
            .steps
            .iter()
            .filter_map(|s| {
                if let ProfileStep::Power { device } = s {
                    Some(device.clone())
                } else {
                    None
                }
            })
            .collect();
        for (i, device) in devices.iter().rev().enumerate() {
            self.board.emit(StationEvent::Step {
                name: p.name.clone(),
                index: i,
                detail: format!("power off {}", device.0),
            });
            if self.device_power(device)? == Some(Value::Off) {
                continue;
            }
            self.power_off(device).await?;
        }
        Ok(())
    }

    fn profile(&self, name: &str) -> Result<&crate::model::ProfileDef, StationError> {
        self.def
            .profiles
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(|| {
                StationError::new(StationErrorKind::Unknown, format!("no profile {name}"))
            })
    }

    // [@ANCHOR: radioctl_station_station_all_off]
    /// The emergency all-off. Never blocked: no keyed-state check, no minimum times, no delays,
    /// no confirmation, no password. Power channels go off in the safe order (devices that others
    /// depend on come after those that depend on them), then every other power channel; a failing
    /// channel does not stop the rest, and each is limited to a few seconds. Selectors are left
    /// where they are. Momentary-powered radios have no off line here and are not touched.
    pub async fn all_off(&self) -> AllOffReport {
        // Amplifiers to standby first: it is what stops RF into the antenna.
        let mut order: Vec<ChannelId> = self
            .def
            .channels
            .iter()
            .filter(|c| {
                matches!(
                    c.kind,
                    ChannelKind::Amplifier {
                        function: AmpFunction::Operate,
                        ..
                    }
                )
            })
            .map(|c| c.id.clone())
            .collect();
        for dev in self
            .def
            .power_on_order()
            .unwrap_or_default()
            .into_iter()
            .rev()
        {
            if let Some(PowerSource::Channel { channel }) =
                self.def.device(&dev).map(|d| d.power.clone())
            {
                order.push(channel);
            }
        }
        for c in &self.def.channels {
            if matches!(c.kind, ChannelKind::Power { .. }) && !order.contains(&c.id) {
                order.push(c.id.clone());
            }
        }
        let mut report = AllOffReport {
            off: Vec::new(),
            failed: Vec::new(),
        };
        for ch in order {
            match timeout(ALL_OFF_STEP_TIMEOUT, self.board.force_off(&ch)).await {
                Ok(Ok(())) => report.off.push(ch),
                Ok(Err(e)) => report.failed.push((ch, e.detail)),
                Err(_) => report.failed.push((ch, "timed out".to_string())),
            }
        }
        self.board.emit(StationEvent::AllOff {
            failed: report.failed.iter().map(|f| f.0.clone()).collect(),
        });
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::{Fault, VirtualBank};
    use std::sync::atomic::{AtomicU8, Ordering};

    struct Key(AtomicU8);
    impl KeyedSource for Key {
        fn name(&self) -> String {
            "rig".into()
        }
        fn key_state(&self) -> BoxFuture<'_, KeyState> {
            Box::pin(async move {
                match self.0.load(Ordering::SeqCst) {
                    0 => KeyState::Unkeyed,
                    1 => KeyState::Keyed,
                    _ => KeyState::Unknown,
                }
            })
        }
    }

    struct Answers(AtomicU8);
    impl Readiness for Answers {
        fn is_ready(&self, _device: &DeviceId) -> BoxFuture<'_, bool> {
            Box::pin(async move { self.0.fetch_add(1, Ordering::SeqCst) >= 3 })
        }
    }

    fn dev(s: &str) -> DeviceId {
        DeviceId(s.into())
    }
    fn ch(s: &str) -> ChannelId {
        ChannelId(s.into())
    }

    fn rig(ready: Option<Arc<dyn Readiness>>) -> (Station, VirtualBank, Arc<Key>) {
        let def = StationDef::from_toml(crate::model::tests::SAMPLE).unwrap();
        let bank = VirtualBank::new();
        let mut b = Switchboard::new();
        for c in def.channels.clone() {
            b.add_channel(c, Arc::new(bank.clone())).unwrap();
        }
        let key = Arc::new(Key(AtomicU8::new(0)));
        let st = Station::new(def, Arc::new(b), vec![key.clone()], ready).unwrap();
        (st, bank, key)
    }

    fn rig_modbus() -> (Station, crate::modbus::test_peer::Module, Arc<Key>) {
        use crate::modbus::{test_peer, ModbusBoard, ModbusRelay};
        let def = StationDef::from_toml(crate::model::tests::SAMPLE).unwrap();
        let mut board = ModbusBoard::sainsmart_16ch();
        board.reply_timeout_ms = 50;
        board.inter_frame_ms = 1;
        let (io, module) = test_peer::spawn(vec![true; 16]);
        let relay = Arc::new(ModbusRelay::new(board, io));
        let mut b = Switchboard::new();
        for c in def.channels.clone() {
            b.add_channel(c, relay.clone()).unwrap();
        }
        let key = Arc::new(Key(AtomicU8::new(0)));
        let st = Station::new(def, Arc::new(b), vec![key.clone()], None).unwrap();
        (st, module, key)
    }

    // Tests [@ANCHOR: radioctl_station_station_guard_action]
    // Tests [@ANCHOR: radioctl_station_station_all_off]
    // Tests [@ANCHOR: radioctl_station_board_recorded]
    // Tests [@ANCHOR: radioctl_station_board_assurance]
    // Tests [@ANCHOR: radioctl_station_station_power_assurance]
    // Tests [@ANCHOR: radioctl_station_board_known]
    // Tests [@ANCHOR: radioctl_station_board_record_value]
    #[tokio::test(start_paused = true)]
    async fn a_recorded_relay_board_is_allowed_for_every_channel_but_never_lets_a_blocked_action_through(
    ) {
        let _serial = crate::test_serial::hold();
        let (st, module, key) = rig_modbus();
        assert_eq!(
            st.power_assurance(&dev("ic7300")),
            Some(Assurance::Recorded)
        );
        // keyed or keyed-unknown: RF-path actions are refused and nothing reaches the board,
        // not even the safe state (no frame at all)
        for (k, kind) in [
            (1, StationErrorKind::Refused),
            (2, StationErrorKind::KeyedUnknown),
        ] {
            key.0.store(k, Ordering::SeqCst);
            assert_eq!(st.select(&ch("ant"), 1).await.unwrap_err().kind, kind);
            assert_eq!(
                st.set_channel(&ch("amp_pwr"), Value::On)
                    .await
                    .unwrap_err()
                    .kind,
                kind
            );
            assert_eq!(st.pulse(&ch("btn")).await.unwrap_err().kind, kind);
        }
        assert!(module.frames().is_empty());
        // power-off and radio power-on pass in the unknown state; the board gets the safe state
        // first, then the command
        st.set_channel(&ch("radio_pwr"), Value::On).await.unwrap();
        st.set_channel(&ch("amp_pwr"), Value::Off).await.unwrap();
        let f = module.frames();
        assert_eq!(f[0], ":FE0F00000010020000E1");
        assert_eq!(f.len(), 3);
        // the record is exposed as recorded; the confirmed state stays unknown
        let r = st.board().recorded(&ch("radio_pwr")).unwrap().unwrap();
        assert_eq!(r.value, Some(true));
        let status = st.board().status(&ch("radio_pwr")).unwrap();
        assert_eq!((status.confirmed, status.can_confirm), (None, false));
        assert_eq!(st.device_power(&dev("ic7300")).unwrap(), Some(Value::On));
        // the status carries the caveat: recorded, never confirmed, with the driver's assurance
        assert_eq!(status.recorded, Some(Value::On));
        assert_eq!(status.assurance, Assurance::Recorded);
        // Bruce's decision of 2026-11-02: a recorded board is allowed for every channel, so the
        // recorded radio power satisfies the amplifier's dependency and the amplifier powers on
        // and goes to operate, while its confirmed state stays unknown
        assert_eq!(st.board().known(&ch("radio_pwr")).unwrap(), Some(Value::On));
        key.0.store(0, Ordering::SeqCst);
        let e = st.power_on(&dev("amp")).await.unwrap_err();
        assert!(e.detail.contains("antenna"), "{e}");
        st.select(&ch("ant"), 2).await.unwrap();
        assert_eq!(st.board().known(&ch("ant")).unwrap(), Some(Value::Port(2)));
        st.power_on(&dev("amp")).await.unwrap();
        assert_eq!(st.device_power(&dev("amp")).unwrap(), Some(Value::On));
        let amp = st.board().status(&ch("amp_pwr")).unwrap();
        assert_eq!((amp.confirmed, amp.recorded), (None, Some(Value::On)));
        // a recorded value that is lost (a silent board) is unknown again and refuses
        module.set(crate::modbus::test_peer::Mode::Silent);
        let _ = st.set_channel(&ch("radio_pwr"), Value::Off).await;
        assert_eq!(st.board().known(&ch("radio_pwr")).unwrap(), None);
        module.set(crate::modbus::test_peer::Mode::Good);
        // all_off is never blocked: keyed, board silent with a backoff running, it still sends
        key.0.store(1, Ordering::SeqCst);
        module.set(crate::modbus::test_peer::Mode::Silent);
        let rep = st.all_off().await;
        assert!(!rep.failed.is_empty());
        module.set(crate::modbus::test_peer::Mode::Good);
        let n = module.frames().len();
        let rep = st.all_off().await;
        assert!(rep.failed.is_empty(), "{:?}", rep.failed);
        assert!(module.frames().len() > n);
        assert!(module.coils.lock().unwrap().iter().all(|c| !c));
    }

    // Tests [@ANCHOR: radioctl_station_station_new]
    // Tests [@ANCHOR: radioctl_station_station_board]
    // Tests [@ANCHOR: radioctl_station_station_def]
    // Tests [@ANCHOR: radioctl_station_station_device_power]
    // Tests [@ANCHOR: radioctl_station_station_power_on]
    // Tests [@ANCHOR: radioctl_station_station_check_power_on]
    // Tests [@ANCHOR: radioctl_station_station_power_kind]
    // Tests [@ANCHOR: radioctl_station_station_wait_ready]
    #[tokio::test(start_paused = true)]
    async fn an_amplifier_needs_the_radio_an_antenna_and_a_quiet_band() {
        let _serial = crate::test_serial::hold();
        let (st, bank, key) = rig(None);
        assert_eq!(st.def().devices.len(), 2);
        assert!(st.board().ids().len() >= 4);
        assert_eq!(st.device_power(&dev("amp")).unwrap(), None);
        // radio off: refused
        let e = st.power_on(&dev("amp")).await.unwrap_err();
        assert!(e.detail.contains("needs ic7300"), "{e}");
        st.power_on(&dev("ic7300")).await.unwrap();
        assert_eq!(st.device_power(&dev("ic7300")).unwrap(), Some(Value::On));
        // no antenna: refused
        let e = st.power_on(&dev("amp")).await.unwrap_err();
        assert!(e.detail.contains("antenna"), "{e}");
        st.select(&ch("ant"), 2).await.unwrap();
        // keyed: refused, nothing written
        key.0.store(1, Ordering::SeqCst);
        let n = bank.log().len();
        assert_eq!(
            st.power_on(&dev("amp")).await.unwrap_err().kind,
            StationErrorKind::Refused
        );
        key.0.store(2, Ordering::SeqCst);
        assert_eq!(
            st.power_on(&dev("amp")).await.unwrap_err().kind,
            StationErrorKind::KeyedUnknown
        );
        assert_eq!(bank.log().len(), n);
        key.0.store(0, Ordering::SeqCst);
        st.power_on(&dev("amp")).await.unwrap();
        assert!(bank.line(1));
        assert!(st.power_on(&dev("nope")).await.is_err());
    }

    // Tests [@ANCHOR: radioctl_station_station_guard]
    // Tests [@ANCHOR: radioctl_station_station_set_channel]
    // Tests [@ANCHOR: radioctl_station_station_select]
    // Tests [@ANCHOR: radioctl_station_station_pulse]
    #[tokio::test(start_paused = true)]
    async fn nothing_switches_while_keyed() {
        let _serial = crate::test_serial::hold();
        let (st, bank, key) = rig(None);
        let mut rx = st.board().subscribe();
        key.0.store(1, Ordering::SeqCst);
        assert!(st.select(&ch("ant"), 1).await.is_err());
        assert!(st.pulse(&ch("btn")).await.is_err());
        assert!(st.set_channel(&ch("amp_pwr"), Value::On).await.is_err());
        assert!(bank.log().is_empty());
        assert!(matches!(
            rx.recv().await.unwrap(),
            StationEvent::Refused { .. }
        ));
        // the radio's power switch is not an RF-path change (Bruce, 2026-10-31)
        st.set_channel(&ch("radio_pwr"), Value::On).await.unwrap();
        key.0.store(0, Ordering::SeqCst);
        // the channel route gets the dependency refusals too
        let e = st.set_channel(&ch("amp_pwr"), Value::On).await.unwrap_err();
        assert_eq!(e.kind, StationErrorKind::Refused);
        st.pulse(&ch("btn")).await.unwrap();
    }

    // Tests [@ANCHOR: radioctl_station_station_guard_action]
    // Tests [@ANCHOR: radioctl_station_station_power_on_action]
    // Tests [@ANCHOR: radioctl_station_station_classify_on]
    // Tests [@ANCHOR: radioctl_station_station_classify_channel]
    // Tests [@ANCHOR: radioctl_station_station_classify_pulse]
    #[tokio::test(start_paused = true)]
    async fn an_unknown_keyed_state_lets_power_off_and_radio_power_on_through_only() {
        let _serial = crate::test_serial::hold();
        let (st, bank, key) = rig(None);
        // bring the station up while the keyed state is known
        st.power_on(&dev("ic7300")).await.unwrap();
        st.select(&ch("ant"), 2).await.unwrap();
        st.power_on(&dev("amp")).await.unwrap();
        key.0.store(2, Ordering::SeqCst);
        // RF path: blocked while unknown
        assert_eq!(
            st.select(&ch("ant"), 1).await.unwrap_err().kind,
            StationErrorKind::KeyedUnknown
        );
        assert_eq!(
            st.set_channel(&ch("ant"), Value::Off)
                .await
                .unwrap_err()
                .kind,
            StationErrorKind::KeyedUnknown
        );
        assert_eq!(
            st.pulse(&ch("btn")).await.unwrap_err().kind,
            StationErrorKind::KeyedUnknown
        );
        // power off is always allowed, dependents first
        let off = st.power_off(&dev("ic7300")).await.unwrap();
        assert_eq!(off, vec![dev("amp"), dev("ic7300")]);
        assert!(!bank.line(0) && !bank.line(1));
        // powering the radio on is allowed; the amplifier is not
        st.power_on(&dev("ic7300")).await.unwrap();
        assert!(bank.line(0));
        st.set_channel(&ch("radio_pwr"), Value::Off).await.unwrap();
        st.set_channel(&ch("radio_pwr"), Value::On).await.unwrap();
        st.set_channel(&ch("amp_pwr"), Value::Off).await.unwrap();
        assert_eq!(
            st.power_on(&dev("amp")).await.unwrap_err().kind,
            StationErrorKind::KeyedUnknown
        );
        assert_eq!(
            st.set_channel(&ch("amp_pwr"), Value::On)
                .await
                .unwrap_err()
                .kind,
            StationErrorKind::KeyedUnknown
        );
        assert!(!bank.line(1));
        // the emergency all-off ignores all of it
        assert!(st.all_off().await.failed.is_empty());
    }

    // Tests [@ANCHOR: radioctl_station_station_guard_action]
    // Tests [@ANCHOR: radioctl_station_station_power_off]
    // Tests [@ANCHOR: radioctl_station_station_power_on]
    // Tests [@ANCHOR: radioctl_station_station_classify_channel]
    // Tests [@ANCHOR: radioctl_station_station_classify_on]
    #[tokio::test(start_paused = true)]
    async fn a_known_keyed_state_lets_power_off_and_radio_power_on_through_only() {
        let _serial = crate::test_serial::hold();
        // Bruce, 2026-10-31: power-off of any device and power-on of a radio pass while a rig
        // is KNOWN keyed; nothing else does, and nothing asks for a confirmation.
        let (st, bank, key) = rig(None);
        st.power_on(&dev("ic7300")).await.unwrap();
        st.select(&ch("ant"), 2).await.unwrap();
        st.power_on(&dev("amp")).await.unwrap();
        let mut rx = st.board().subscribe();
        key.0.store(1, Ordering::SeqCst);
        // RF path: refused while keyed, and each refusal is an event
        assert_eq!(
            st.select(&ch("ant"), 1).await.unwrap_err().kind,
            StationErrorKind::Refused
        );
        assert_eq!(
            st.pulse(&ch("btn")).await.unwrap_err().kind,
            StationErrorKind::Refused
        );
        assert_eq!(
            st.set_channel(&ch("ant"), Value::Off)
                .await
                .unwrap_err()
                .kind,
            StationErrorKind::Refused
        );
        for _ in 0..3 {
            assert!(matches!(
                rx.recv().await.unwrap(),
                StationEvent::Refused { .. }
            ));
        }
        // the orderly power-off passes: amplifier first, then the rig
        let off = st.power_off(&dev("ic7300")).await.unwrap();
        assert_eq!(off, vec![dev("amp"), dev("ic7300")]);
        assert!(!bank.line(0) && !bank.line(1));
        // the radio's power-on passes (an off radio cannot be keyed); the amplifier's does not
        st.power_on(&dev("ic7300")).await.unwrap();
        assert!(bank.line(0));
        assert_eq!(
            st.power_on(&dev("amp")).await.unwrap_err().kind,
            StationErrorKind::Refused
        );
        assert_eq!(
            st.set_channel(&ch("amp_pwr"), Value::On)
                .await
                .unwrap_err()
                .kind,
            StationErrorKind::Refused
        );
        assert!(!bank.line(1));
        // by channel too: off, on, and a power-off of a device that is already off
        st.set_channel(&ch("radio_pwr"), Value::Off).await.unwrap();
        st.set_channel(&ch("radio_pwr"), Value::On).await.unwrap();
        assert!(bank.line(0));
        assert_eq!(st.power_off(&dev("amp")).await.unwrap(), vec![]);
        // the only refusals since were the amplifier's two power-ons
        let mut refused = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let StationEvent::Refused { what, .. } = ev {
                refused.push(what);
            }
        }
        assert_eq!(refused, vec!["power on amp", "set amp_pwr"]);
        // the emergency all-off is unchanged
        assert!(st.all_off().await.failed.is_empty());
    }

    // Tests [@ANCHOR: radioctl_station_station_power_on_action]
    // Tests [@ANCHOR: radioctl_station_station_classify_on]
    // Tests [@ANCHOR: radioctl_station_station_classify_channel]
    // Tests [@ANCHOR: radioctl_station_station_classify_pulse]
    // Tests [@ANCHOR: radioctl_station_station_station]
    // Tests [@ANCHOR: radioctl_station_station_action]
    #[tokio::test(start_paused = true)]
    async fn the_shared_supply_protection_is_opt_in_and_makes_radio_power_on_an_rf_path_change() {
        let _serial = crate::test_serial::hold();
        // default: the radio's power-on is not an RF-path change
        let (st, _bank, _key) = rig(None);
        assert_eq!(
            st.power_on_action(&dev("ic7300")).unwrap(),
            Action::PowerOnRadio
        );
        assert_eq!(st.power_on_action(&dev("amp")).unwrap(), Action::RfPath);
        assert!(st.power_on_action(&dev("nope")).is_err());
        assert_eq!(st.classify_pulse(&ch("btn")), Action::RfPath);
        // opted in on the radio's power channel: refused while keyed and while unknown
        let def = StationDef::from_toml(&crate::model::tests::SAMPLE.replacen(
            "safe = \"off\"",
            "safe = \"off\"\nshared_supply = true",
            1,
        ))
        .unwrap();
        let bank = VirtualBank::new();
        let mut b = Switchboard::new();
        for c in def.channels.clone() {
            b.add_channel(c, Arc::new(bank.clone())).unwrap();
        }
        let key = Arc::new(Key(AtomicU8::new(1)));
        let st = Station::new(def, Arc::new(b), vec![key.clone()], None).unwrap();
        assert_eq!(st.power_on_action(&dev("ic7300")).unwrap(), Action::RfPath);
        assert_eq!(
            st.power_on(&dev("ic7300")).await.unwrap_err().kind,
            StationErrorKind::Refused
        );
        key.0.store(2, Ordering::SeqCst);
        assert_eq!(
            st.set_channel(&ch("radio_pwr"), Value::On)
                .await
                .unwrap_err()
                .kind,
            StationErrorKind::KeyedUnknown
        );
        assert!(!bank.line(0));
        // unkeyed: on; keyed again: off still passes
        key.0.store(0, Ordering::SeqCst);
        st.power_on(&dev("ic7300")).await.unwrap();
        key.0.store(1, Ordering::SeqCst);
        assert_eq!(
            st.power_off(&dev("ic7300")).await.unwrap(),
            vec![dev("amp"), dev("ic7300")]
        );
        assert!(!bank.line(0));
    }

    // Tests [@ANCHOR: radioctl_station_station_power_off]
    #[tokio::test(start_paused = true)]
    async fn power_off_takes_dependents_first_after_their_delay() {
        let _serial = crate::test_serial::hold();
        let (st, bank, _key) = rig(None);
        st.power_on(&dev("ic7300")).await.unwrap();
        st.select(&ch("ant"), 1).await.unwrap();
        st.power_on(&dev("amp")).await.unwrap();
        let start = Instant::now();
        let done = st.power_off(&dev("ic7300")).await.unwrap();
        assert_eq!(done, vec![dev("amp"), dev("ic7300")]);
        assert!(start.elapsed() >= Duration::from_millis(100));
        let offs: Vec<u32> = bank
            .log()
            .iter()
            .filter(|w| !w.1 && (w.0 == 0 || w.0 == 1))
            .map(|w| w.0)
            .collect();
        assert_eq!(offs, vec![1, 0]);
    }

    // Tests [@ANCHOR: radioctl_station_station_run_profile]
    // Tests [@ANCHOR: radioctl_station_station_stop_profile]
    // Tests [@ANCHOR: radioctl_station_channel_box_future]
    #[tokio::test(start_paused = true)]
    async fn a_profile_runs_in_order_waits_for_the_radio_and_stops_in_reverse() {
        let _serial = crate::test_serial::hold();
        let (st, bank, _key) = rig(Some(Arc::new(Answers(AtomicU8::new(0)))));
        let mut rx = st.board().subscribe();
        let start = Instant::now();
        st.run_profile("hf_on").await.unwrap();
        assert!(
            start.elapsed() >= Duration::from_millis(300),
            "waited for the radio to answer"
        );
        assert!(bank.line(0) && bank.line(1) && bank.line(3));
        let mut steps = 0;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, StationEvent::Step { .. }) {
                steps += 1;
            }
        }
        assert_eq!(steps, 3);
        st.run_profile("hf_on").await.unwrap(); // everything already on
        st.stop_profile("hf_on").await.unwrap();
        assert!(!bank.line(0) && !bank.line(1));
        assert!(st.run_profile("none").await.is_err());
        // a radio that never answers stops the sequence before the amplifier
        let (st, bank, _key) = rig(Some(Arc::new(Answers(AtomicU8::new(0)))));
        bank.set_fault(Fault::None);
        struct Never;
        impl Readiness for Never {
            fn is_ready(&self, _d: &DeviceId) -> BoxFuture<'_, bool> {
                Box::pin(async { false })
            }
        }
        let st2 = Station::new(
            st.def().clone(),
            st.board().clone(),
            vec![],
            Some(Arc::new(Never)),
        )
        .unwrap();
        let e = st2.run_profile("hf_on").await.unwrap_err();
        assert_eq!(e.kind, StationErrorKind::Timeout);
        assert!(!bank.line(1));
    }

    // Tests [@ANCHOR: radioctl_station_station_all_off]
    // Tests [@ANCHOR: radioctl_station_station_all_off_report]
    #[tokio::test(start_paused = true)]
    async fn all_off_is_never_blocked() {
        let _serial = crate::test_serial::hold();
        let (st, bank, key) = rig(None);
        st.power_on(&dev("ic7300")).await.unwrap();
        st.select(&ch("ant"), 2).await.unwrap();
        st.power_on(&dev("amp")).await.unwrap();
        key.0.store(1, Ordering::SeqCst);
        assert!(st.select(&ch("ant"), 1).await.is_err());
        let rep = st.all_off().await;
        assert_eq!(rep.off, vec![ch("amp_pwr"), ch("radio_pwr")]);
        assert!(rep.failed.is_empty());
        assert!(!bank.line(0) && !bank.line(1));
        assert!(bank.line(3), "the antenna selection is left alone");
        // a failing driver is reported and the rest are still tried
        bank.set_fault(Fault::FailWrites);
        let rep = st.all_off().await;
        assert_eq!(rep.failed.len(), 2);
    }
    // Tests [@ANCHOR: radioctl_station_station_pulse]
    #[tokio::test(start_paused = true)]
    async fn pulsing_a_power_button_keeps_the_power_on_preconditions() {
        let _serial = crate::test_serial::hold();
        // The amplifier is switched on by a momentary button, and needs the radio on first.
        let text = crate::model::tests::SAMPLE
            .replace(
                "power = { source = \"channel\", channel = \"amp_pwr\" }",
                "power = { source = \"momentary\", on = \"btn\" }",
            )
            .replace("min_off_ms = 500\n", "");
        let def = StationDef::from_toml(&text).unwrap();
        let bank = VirtualBank::new();
        let mut b = Switchboard::new();
        for c in def.channels.clone() {
            b.add_channel(c, Arc::new(bank.clone())).unwrap();
        }
        let st = Station::new(def, Arc::new(b), vec![], None).unwrap();
        let refused = st.pulse(&ch("btn")).await.unwrap_err();
        assert_eq!(refused.kind, StationErrorKind::Refused, "{refused:?}");
        assert!(bank.log().is_empty(), "no pulse reached the board");
        assert_eq!(
            st.power_on(&dev("amp")).await.unwrap_err().kind,
            StationErrorKind::Refused,
            "power_on refuses the same way"
        );
    }
}
