// SPDX-License-Identifier: AGPL-3.0-or-later
//! The command vocabulary shared by the actor and the protocol engines, and the values a rig
//! reports back.

use crate::capability::Capability;
use crate::scope::{ScopeAction, ScopeAxis, ScopeSetting};
use crate::units::{Function, Hz, Level, Meter, Mode, Receiver, RepeaterShift, ToneMode, Vfo};

// [@ANCHOR: radioctl_core_op_op]
/// A command to a rig.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// Read a VFO's frequency.
    GetFrequency(Vfo),
    /// Set a VFO's frequency.
    SetFrequency(Vfo, Hz),
    /// Read the mode.
    GetMode,
    /// Set the mode.
    SetMode(Mode),
    /// Read the transmit state.
    GetPtt,
    /// Key (`true`) or unkey (`false`) the transmitter.
    SetPtt(bool),
    /// Read the S-meter (raw units).
    GetSignal,
    /// Read the power meter (raw units).
    GetPower,
    /// Read whether the squelch is open (a signal is being received: Hamlib's DCD).
    GetSquelch,
    /// Send Morse text.
    SendCw(String),
    /// Stop Morse in progress: clear the rig's CW text buffer and end the element being sent.
    /// It is a stop path, so it jumps the queue like an unkey and needs no transmit gate. It
    /// does not unkey a rig held keyed by PTT; polling reconciles the transmit state after it.
    StopCw,
    /// Turn the rig's unsolicited reporting on or off.
    SetTransceive(bool),
    /// Read split operation.
    GetSplit,
    /// Read which VFO the rig transmits on.
    GetTxVfo,
    /// Enter (`true`) or leave (`false`) split operation.
    SetSplit(bool),
    /// Read whether RIT is on.
    GetRit,
    /// Turn RIT on or off.
    SetRit(bool),
    /// Read whether XIT is on.
    GetXit,
    /// Turn XIT on or off.
    SetXit(bool),
    /// Read the RIT/XIT offset in hertz.
    GetRitOffset,
    /// Set the RIT/XIT offset in hertz (the rig limits the range).
    SetRitOffset(i16),
    /// Read the receive filter bandwidth.
    GetFilterWidth,
    /// Set the receive filter bandwidth.
    SetFilterWidth(Hz),
    /// Read a level.
    GetLevel(Level),
    /// Set a level, in the rig's units.
    SetLevel(Level, u16),
    /// Read the memory channel the rig is on.
    GetMemoryChannel,
    /// Recall a memory channel (the rig tunes to what the channel holds).
    SetMemoryChannel(u16),
    /// Read whether a function (noise blanker, noise reduction) is on.
    GetFunction(Function),
    /// Turn a function on or off.
    SetFunction(Function, bool),
    /// Read the SWR meter (tenths of a unit).
    GetSwr,
    /// Read a transmitter or supply meter in the rig's raw scale (see [`Meter`]). Read-only:
    /// it works with the transmit gate closed and means most while the rig is keyed by other
    /// means.
    GetMeter(Meter),
    /// Read the rig's model identifier.
    GetModelId,
    /// Read the rig's main firmware revision.
    GetFirmware,
    /// Read whether the rig has its power amplifier module (Elecraft `OM`: the K3's KPA3, the KX2's and
    /// KX3's KXPA100). A power-range question, not a transmit one: read-only.
    GetPowerAmplifier,
    /// Switch the rig's waveform output (the scope sweeps it sends on its own) on or off.
    SetScopeOutput(bool),
    /// Read whether waveform output is on.
    GetScopeOutput,
    /// Set how a receiver's scope axis is anchored (receiver 0 is Main, 1 is Sub).
    SetScopeAxis(u8, ScopeAxis),
    /// Read a receiver's scope axis mode.
    GetScopeAxis(u8),
    /// Set a receiver's scope span (the full width in hertz; the rig offers fixed choices).
    SetScopeSpan(u8, Hz),
    /// Read a receiver's scope span.
    GetScopeSpan(u8),
    /// Set the fixed-mode edges: range number, edge number (1 based), lower and upper edge.
    SetScopeEdges(u8, u8, Hz, Hz),
    /// Set a receiver's reference level, in hundredths of a dB.
    SetScopeReference(u8, i16),
    /// Read a receiver's reference level.
    GetScopeReference(u8),
    /// Set a receiver's scope setting to the rig's own choice code (see [`ScopeSetting`]).
    SetScopeSetting(u8, ScopeSetting, u8),
    /// Read a receiver's scope setting.
    GetScopeSetting(u8, ScopeSetting),
    /// Run a one-shot scope command on a receiver (see [`ScopeAction`]).
    ScopeAction(u8, ScopeAction),
    /// Make a receiver (band) the one later commands act on (Icom `07 D0`/`D1`).
    SelectReceiver(Receiver),
    /// Read which receiver (band) later commands act on.
    GetReceiver,
    /// Read the frequency of a receiver (band) of a dual-receiver rig (TS-990S `FA`/`FB`).
    GetReceiverFrequency(Receiver),
    /// Read the S-meter of a receiver (band) of a dual-receiver rig (TS-990S `SM0`/`SM1`).
    GetReceiverSignal(Receiver),
    /// Choose the band the transmitter follows (Yaesu `FT` on the dual-band FTDX models). Setting
    /// it does not key the rig.
    SetTxReceiver(Receiver),
    /// Read the band the transmitter follows.
    GetTxReceiver,
    /// Turn dual watch (both receivers listening) on or off (Icom `07 C0`/`C1`).
    SetDualWatch(bool),
    /// Read whether dual watch is on.
    GetDualWatch,
    /// Read the repeater shift direction.
    GetRepeaterShift,
    /// Set the repeater shift direction (simplex, minus or plus).
    SetRepeaterShift(RepeaterShift),
    /// Read the repeater offset (the size of the shift) in hertz.
    GetRepeaterOffset,
    /// Set the repeater offset in hertz.
    SetRepeaterOffset(Hz),
    /// Read the tone mode (off, tone encode, tone squelch or DCS).
    GetToneMode,
    /// Set the tone mode.
    SetToneMode(ToneMode),
    /// Read the CTCSS tone frequency in tenths of a hertz (`885` is 88.5 Hz).
    GetCtcssTone,
    /// Set the CTCSS tone frequency in tenths of a hertz; the rig accepts only its own list.
    SetCtcssTone(u16),
    /// Read the DCS code (the three octal digits written as a decimal number: `023` is 23).
    GetDcsCode,
    /// Set the DCS code; the rig accepts only its own list.
    SetDcsCode(u16),
    /// Turn the radio on (`true`) or off (`false`) over CAT. Off needs no transmit gate (it ends any
    /// transmission); on wakes a radio that may not answer anything yet. Needs `power-control`.
    SetPowerState(bool),
    /// Read whether the radio is on (Kenwood and Yaesu `PS;`). CI-V has no read of it.
    GetPowerState,
}

// [@ANCHOR: radioctl_core_op_field]
/// A kind of value the actor caches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Field {
    /// A VFO's frequency.
    Frequency(Vfo),
    /// The mode.
    Mode,
    /// The transmit state.
    Ptt,
    /// The S-meter.
    Signal,
    /// The power meter.
    Power,
    /// The squelch state.
    Squelch,
    /// Split operation.
    Split,
    /// The VFO the rig receives on, when it can say (Kenwood `IF`/`FR`); otherwise VFO A.
    RxVfo,
    /// The VFO the rig transmits on.
    TxVfo,
    /// The frequency the rig transmits on, derived by the actor from the other fields; no
    /// engine reports it and no command reads it.
    ActiveTxFrequency,
    /// RIT on or off.
    Rit,
    /// XIT on or off.
    Xit,
    /// The RIT/XIT offset.
    RitOffset,
    /// The receive filter bandwidth.
    FilterWidth,
    /// The memory channel.
    MemoryChannel,
    /// A function on or off.
    Function(Function),
    /// A numeric level.
    Level(Level),
    /// The SWR meter.
    Swr,
    /// A raw meter.
    Meter(Meter),
    /// The model identifier.
    ModelId,
    /// The firmware revision.
    Firmware,
    /// Whether the power amplifier module is installed.
    PowerAmplifier,
    /// Waveform output on or off.
    ScopeOutput,
    /// A receiver's scope axis mode.
    ScopeAxis(u8),
    /// A receiver's scope span.
    ScopeSpan(u8),
    /// A receiver's scope reference level.
    ScopeReference(u8),
    /// A receiver's scope setting.
    ScopeSetting(u8, ScopeSetting),
    /// The receiver (band) commands act on.
    Receiver,
    /// A receiver's frequency.
    ReceiverFrequency(Receiver),
    /// A receiver's S-meter.
    ReceiverSignal(Receiver),
    /// The band the transmitter follows.
    TxReceiver,
    /// Dual watch on or off.
    DualWatch,
    /// The repeater shift direction.
    RepeaterShift,
    /// The repeater offset.
    RepeaterOffset,
    /// The tone mode.
    ToneMode,
    /// The CTCSS tone frequency.
    CtcssTone,
    /// The DCS code.
    DcsCode,
    /// Whether the radio is on.
    PowerState,
    /// A safety condition the actor reports on its own (see [`Alarm`]).
    Alarm,
}

// [@ANCHOR: radioctl_core_op_alarm]
/// A safety condition the actor reports on its own. It is not a value read from the rig and it
/// is never deduplicated: every occurrence is an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Alarm {
    /// The transmitter was keyed for longer than the rig's maximum transmit duration; the actor
    /// unkeyed it.
    TransmitTimeout,
    /// The caller's heartbeat lapsed while the rig was transmitting; the actor unkeyed it.
    HeartbeatLapsed,
    /// An unkey failed after every attempt: the rig may still be transmitting.
    UnkeyFailed,
    /// The transport to the rig failed. A rig that was keyed cannot be unkeyed by command until
    /// the link is back; every command is refused with `LinkDown` meanwhile.
    LinkDown,
    /// The transport came back after [`Alarm::LinkDown`]; the actor has run its unkey pass
    /// (see `unkey_failures` / [`Alarm::UnkeyFailed`] for one that did not succeed).
    LinkRestored,
}

// [@ANCHOR: radioctl_core_op_observation]
/// A value reported by a rig, solicited or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
    /// A VFO's frequency.
    Frequency(Vfo, Hz),
    /// The mode.
    Mode(Mode),
    /// The transmit state.
    Ptt(bool),
    /// The S-meter, raw units.
    Signal(u16),
    /// The power meter, raw units.
    Power(u16),
    /// The squelch is open (`true`) or closed.
    Squelch(bool),
    /// Split operation on or off.
    Split(bool),
    /// The VFO the rig receives on.
    RxVfo(Vfo),
    /// The VFO the rig transmits on.
    TxVfo(Vfo),
    /// The frequency the rig transmits on (derived; see [`crate::txstate`]).
    ActiveTxFrequency(Hz),
    /// RIT on or off.
    Rit(bool),
    /// XIT on or off.
    Xit(bool),
    /// The RIT/XIT offset in hertz.
    RitOffset(i16),
    /// The receive filter bandwidth.
    FilterWidth(Hz),
    /// The memory channel number.
    MemoryChannel(u16),
    /// A function on or off.
    Function(Function, bool),
    /// A numeric level in the rig's units.
    Level(Level, u16),
    /// The SWR in tenths of a unit (10 is 1.0:1).
    Swr(u16),
    /// A meter deflection in the rig's raw scale (Icom: 0 to 255), uncalibrated.
    Meter(Meter, u16),
    /// The model identifier the rig reports.
    ModelId(u16),
    /// The firmware revision, major and minor (`02.37` is `(2, 37)`).
    Firmware(u8, u8),
    /// Whether the rig's power amplifier module is installed and detected.
    PowerAmplifier(bool),
    /// Waveform output on or off.
    ScopeOutput(bool),
    /// A receiver's scope axis mode.
    ScopeAxis(u8, ScopeAxis),
    /// A receiver's scope span (full width).
    ScopeSpan(u8, Hz),
    /// A receiver's scope reference level in hundredths of a dB.
    ScopeReference(u8, i16),
    /// A receiver's scope setting, as the rig's choice code.
    ScopeSetting(u8, ScopeSetting, u8),
    /// The receiver (band) commands act on.
    Receiver(Receiver),
    /// A receiver's frequency.
    ReceiverFrequency(Receiver, Hz),
    /// A receiver's S-meter reading, in the rig's own units.
    ReceiverSignal(Receiver, u16),
    /// The band the transmitter follows.
    TxReceiver(Receiver),
    /// Dual watch on or off.
    DualWatch(bool),
    /// The repeater shift direction.
    RepeaterShift(RepeaterShift),
    /// The repeater offset in hertz.
    RepeaterOffset(Hz),
    /// The tone mode.
    ToneMode(ToneMode),
    /// The CTCSS tone frequency in tenths of a hertz.
    CtcssTone(u16),
    /// The DCS code, as the decimal number of its three octal digits.
    DcsCode(u16),
    /// Whether the radio is on (`true`) or off or still starting (`false`).
    PowerState(bool),
    /// A safety condition reported by the actor, never by the rig.
    Alarm(Alarm),
}

impl Observation {
    // [@ANCHOR: radioctl_core_observation_field]
    /// The cache field this observation updates.
    pub fn field(&self) -> Field {
        match self {
            Observation::Frequency(vfo, _) => Field::Frequency(*vfo),
            Observation::Mode(_) => Field::Mode,
            Observation::Ptt(_) => Field::Ptt,
            Observation::Signal(_) => Field::Signal,
            Observation::Power(_) => Field::Power,
            Observation::Squelch(_) => Field::Squelch,
            Observation::Split(_) => Field::Split,
            Observation::RxVfo(_) => Field::RxVfo,
            Observation::TxVfo(_) => Field::TxVfo,
            Observation::ActiveTxFrequency(_) => Field::ActiveTxFrequency,
            Observation::Rit(_) => Field::Rit,
            Observation::Xit(_) => Field::Xit,
            Observation::RitOffset(_) => Field::RitOffset,
            Observation::FilterWidth(_) => Field::FilterWidth,
            Observation::MemoryChannel(_) => Field::MemoryChannel,
            Observation::Function(function, _) => Field::Function(*function),
            Observation::Level(level, _) => Field::Level(*level),
            Observation::Swr(_) => Field::Swr,
            Observation::Meter(meter, _) => Field::Meter(*meter),
            Observation::ModelId(_) => Field::ModelId,
            Observation::Firmware(..) => Field::Firmware,
            Observation::PowerAmplifier(_) => Field::PowerAmplifier,
            Observation::ScopeOutput(_) => Field::ScopeOutput,
            Observation::ScopeAxis(rx, _) => Field::ScopeAxis(*rx),
            Observation::ScopeSpan(rx, _) => Field::ScopeSpan(*rx),
            Observation::ScopeReference(rx, _) => Field::ScopeReference(*rx),
            Observation::ScopeSetting(rx, setting, _) => Field::ScopeSetting(*rx, *setting),
            Observation::Receiver(_) => Field::Receiver,
            Observation::ReceiverFrequency(rx, _) => Field::ReceiverFrequency(*rx),
            Observation::ReceiverSignal(rx, _) => Field::ReceiverSignal(*rx),
            Observation::TxReceiver(_) => Field::TxReceiver,
            Observation::DualWatch(_) => Field::DualWatch,
            Observation::RepeaterShift(_) => Field::RepeaterShift,
            Observation::RepeaterOffset(_) => Field::RepeaterOffset,
            Observation::ToneMode(_) => Field::ToneMode,
            Observation::CtcssTone(_) => Field::CtcssTone,
            Observation::DcsCode(_) => Field::DcsCode,
            Observation::PowerState(_) => Field::PowerState,
            Observation::Alarm(_) => Field::Alarm,
        }
    }
}

impl Op {
    // [@ANCHOR: radioctl_core_op_capability]
    /// The capability a rig needs for this command.
    pub fn required_capability(&self) -> Capability {
        match self {
            Op::GetFrequency(Vfo::A) => Capability::ReadFrequency,
            Op::GetFrequency(Vfo::B) => Capability::SecondVfo,
            Op::SetFrequency(Vfo::A, _) => Capability::SetFrequency,
            Op::SetFrequency(Vfo::B, _) => Capability::SecondVfo,
            Op::GetMode => Capability::ReadMode,
            Op::SetMode(_) => Capability::SetMode,
            Op::GetPtt => Capability::ReadPtt,
            Op::SetPtt(_) => Capability::SetPtt,
            Op::GetSignal | Op::GetSquelch => Capability::ReadSignal,
            Op::GetPower => Capability::ReadPower,
            Op::SendCw(_) | Op::StopCw => Capability::SendCw,
            Op::SetTransceive(_) => Capability::Transceive,
            Op::GetSplit | Op::SetSplit(_) | Op::GetTxVfo => Capability::Split,
            Op::GetRit
            | Op::SetRit(_)
            | Op::GetXit
            | Op::SetXit(_)
            | Op::GetRitOffset
            | Op::SetRitOffset(_) => Capability::RitXit,
            Op::GetFilterWidth | Op::SetFilterWidth(_) => Capability::Filter,
            Op::GetLevel(_) | Op::SetLevel(..) => Capability::Levels,
            Op::GetMemoryChannel | Op::SetMemoryChannel(_) => Capability::MemoryChannels,
            Op::GetFunction(_) | Op::SetFunction(..) => Capability::Functions,
            Op::GetSwr => Capability::ReadSwr,
            Op::GetMeter(_) => Capability::ReadMeters,
            Op::GetModelId | Op::GetFirmware | Op::GetPowerAmplifier => Capability::Identify,
            Op::SetScopeOutput(_)
            | Op::GetScopeOutput
            | Op::SetScopeAxis(..)
            | Op::GetScopeAxis(_)
            | Op::SetScopeSpan(..)
            | Op::GetScopeSpan(_)
            | Op::SetScopeEdges(..)
            | Op::SetScopeReference(..)
            | Op::GetScopeReference(_)
            | Op::SetScopeSetting(..)
            | Op::GetScopeSetting(..)
            | Op::ScopeAction(..) => Capability::Scope,
            Op::SelectReceiver(_)
            | Op::GetReceiver
            | Op::GetReceiverFrequency(_)
            | Op::GetReceiverSignal(_)
            | Op::SetTxReceiver(_)
            | Op::GetTxReceiver
            | Op::SetDualWatch(_)
            | Op::GetDualWatch => Capability::Receivers,
            Op::GetRepeaterShift
            | Op::SetRepeaterShift(_)
            | Op::GetRepeaterOffset
            | Op::SetRepeaterOffset(_)
            | Op::GetToneMode
            | Op::SetToneMode(_)
            | Op::GetCtcssTone
            | Op::SetCtcssTone(_)
            | Op::GetDcsCode
            | Op::SetDcsCode(_) => Capability::Repeater,
            Op::SetPowerState(_) | Op::GetPowerState => Capability::PowerControl,
        }
    }

    // [@ANCHOR: radioctl_core_op_transmits]
    /// True when the command can put RF on the air. Unkeying never transmits.
    pub fn transmits(&self) -> bool {
        match self {
            Op::SetPtt(on) => *on,
            Op::SendCw(_) => true,
            _ => false,
        }
    }

    // [@ANCHOR: radioctl_core_op_is_emergency]
    /// True for the commands that jump the queue: unkeying the transmitter and stopping Morse.
    /// Both preempt a command waiting for a reply, skip inter-command spacing and need no gate.
    pub fn is_emergency(&self) -> bool {
        matches!(self, Op::SetPtt(false) | Op::StopCw)
    }

    // [@ANCHOR: radioctl_core_op_is_unkey]
    /// True for the one command whose failure means the rig may still be on the air: the unkey.
    /// Only it is coalesced when the emergency queue is full and only its failure is
    /// [`crate::op::Alarm::UnkeyFailed`]; a stop-Morse that fails is reported to its caller alone.
    pub fn is_unkey(&self) -> bool {
        matches!(self, Op::SetPtt(false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: radioctl_core_observation_field]
    // Tests [@ANCHOR: radioctl_core_units_receiver]
    // Tests [@ANCHOR: radioctl_core_units_function]
    // Tests [@ANCHOR: radioctl_core_units_repeater_shift]
    // Tests [@ANCHOR: radioctl_core_units_tone_mode]
    // Tests [@ANCHOR: radioctl_core_scope_scope_action]
    // Tests [@ANCHOR: radioctl_core_scope_scope_setting]
    // Tests [@ANCHOR: radioctl_core_op_observation]
    // Tests [@ANCHOR: radioctl_core_op_alarm]
    // Tests [@ANCHOR: radioctl_core_op_field]
    // Tests [@ANCHOR: radioctl_core_op_op]
    #[test]
    fn observation_maps_to_its_field() {
        assert_eq!(
            Observation::Frequency(Vfo::B, Hz(1)).field(),
            Field::Frequency(Vfo::B)
        );
        assert_eq!(Observation::Ptt(true).field(), Field::Ptt);
        assert_eq!(Observation::Mode(Mode::Usb).field(), Field::Mode);
        assert_eq!(Observation::Signal(1).field(), Field::Signal);
        assert_eq!(Observation::Power(1).field(), Field::Power);
        assert_eq!(Observation::Squelch(true).field(), Field::Squelch);
        assert_eq!(Observation::Split(true).field(), Field::Split);
        assert_eq!(Observation::RxVfo(Vfo::B).field(), Field::RxVfo);
        assert_eq!(Observation::TxVfo(Vfo::B).field(), Field::TxVfo);
        assert_eq!(
            Observation::ActiveTxFrequency(Hz(1)).field(),
            Field::ActiveTxFrequency
        );
        assert_eq!(Observation::Rit(true).field(), Field::Rit);
        assert_eq!(Observation::Xit(true).field(), Field::Xit);
        assert_eq!(Observation::RitOffset(-5).field(), Field::RitOffset);
        assert_eq!(
            Observation::FilterWidth(Hz(500)).field(),
            Field::FilterWidth
        );
        assert_eq!(
            Observation::Level(Level::AfGain, 9).field(),
            Field::Level(Level::AfGain)
        );
        assert_eq!(Observation::Swr(15).field(), Field::Swr);
        assert_eq!(
            Observation::Meter(Meter::Alc, 120).field(),
            Field::Meter(Meter::Alc)
        );
        assert_eq!(Observation::ModelId(17).field(), Field::ModelId);
        assert_eq!(Observation::Firmware(2, 37).field(), Field::Firmware);
        assert_eq!(
            Observation::PowerAmplifier(true).field(),
            Field::PowerAmplifier
        );
        assert_eq!(Observation::ScopeOutput(true).field(), Field::ScopeOutput);
        assert_eq!(
            Observation::ScopeAxis(1, ScopeAxis::Fixed).field(),
            Field::ScopeAxis(1)
        );
        assert_eq!(
            Observation::ScopeSpan(0, Hz(50_000)).field(),
            Field::ScopeSpan(0)
        );
        assert_eq!(
            Observation::ScopeSetting(1, ScopeSetting::MaxHold, 1).field(),
            Field::ScopeSetting(1, ScopeSetting::MaxHold)
        );
        assert_eq!(
            Op::GetScopeSetting(0, ScopeSetting::Pause).required_capability(),
            Capability::Scope
        );
        assert_eq!(
            Op::ScopeAction(0, ScopeAction::ClearWaterfall).required_capability(),
            Capability::Scope
        );
        assert_eq!(
            Observation::ScopeReference(0, -200).field(),
            Field::ScopeReference(0)
        );
        assert_eq!(Observation::Alarm(Alarm::UnkeyFailed).field(), Field::Alarm);
        assert_eq!(
            Observation::Receiver(Receiver::Sub).field(),
            Field::Receiver
        );
        assert_eq!(
            Observation::TxReceiver(Receiver::Main).field(),
            Field::TxReceiver
        );
        assert_eq!(Observation::DualWatch(true).field(), Field::DualWatch);
        assert_eq!(
            Observation::RepeaterShift(RepeaterShift::Plus).field(),
            Field::RepeaterShift
        );
        assert_eq!(
            Observation::RepeaterOffset(Hz(600_000)).field(),
            Field::RepeaterOffset
        );
        assert_eq!(
            Observation::ToneMode(ToneMode::Tsql).field(),
            Field::ToneMode
        );
        assert_eq!(Observation::CtcssTone(885).field(), Field::CtcssTone);
        assert_eq!(Observation::DcsCode(23).field(), Field::DcsCode);
    }

    // Tests [@ANCHOR: radioctl_core_op_capability]
    #[test]
    fn ops_name_their_capability() {
        assert_eq!(
            Op::GetFrequency(Vfo::A).required_capability(),
            Capability::ReadFrequency
        );
        assert_eq!(
            Op::SetFrequency(Vfo::B, Hz(1)).required_capability(),
            Capability::SecondVfo
        );
        assert_eq!(Op::SetPtt(false).required_capability(), Capability::SetPtt);
        assert_eq!(
            Op::SetMemoryChannel(3).required_capability(),
            Capability::MemoryChannels
        );
        assert_eq!(Observation::MemoryChannel(3).field(), Field::MemoryChannel);
        assert_eq!(
            Op::SetFunction(Function::NoiseBlanker, true).required_capability(),
            Capability::Functions
        );
        assert_eq!(
            Observation::Function(Function::NoiseReduction, true).field(),
            Field::Function(Function::NoiseReduction)
        );
        assert_eq!(Op::GetSquelch.required_capability(), Capability::ReadSignal);
        assert_eq!(Op::SetSplit(true).required_capability(), Capability::Split);
        assert_eq!(Op::GetTxVfo.required_capability(), Capability::Split);
        for op in [
            Op::SelectReceiver(Receiver::Sub),
            Op::GetReceiver,
            Op::SetTxReceiver(Receiver::Main),
            Op::GetTxReceiver,
            Op::SetDualWatch(true),
            Op::GetDualWatch,
        ] {
            assert_eq!(op.required_capability(), Capability::Receivers, "{op:?}");
            assert!(!op.transmits(), "{op:?} never keys the rig");
        }
        for op in [
            Op::GetRepeaterShift,
            Op::SetRepeaterShift(RepeaterShift::Minus),
            Op::GetRepeaterOffset,
            Op::SetRepeaterOffset(Hz(600_000)),
            Op::GetToneMode,
            Op::SetToneMode(ToneMode::Tone),
            Op::GetCtcssTone,
            Op::SetCtcssTone(885),
            Op::GetDcsCode,
            Op::SetDcsCode(23),
        ] {
            assert_eq!(op.required_capability(), Capability::Repeater, "{op:?}");
            assert!(!op.transmits(), "{op:?} never keys the rig");
            assert!(!op.is_emergency(), "{op:?} waits its turn");
        }
        assert_eq!(
            Op::SetScopeSpan(0, Hz(50_000)).required_capability(),
            Capability::Scope
        );
        assert_eq!(
            Op::SetScopeEdges(1, 1, Hz(1), Hz(2)).required_capability(),
            Capability::Scope
        );
        assert_eq!(Op::GetRitOffset.required_capability(), Capability::RitXit);
        assert_eq!(
            Op::SetFilterWidth(Hz(500)).required_capability(),
            Capability::Filter
        );
        assert_eq!(
            Op::GetLevel(Level::MicGain).required_capability(),
            Capability::Levels
        );
        assert_eq!(Op::GetSwr.required_capability(), Capability::ReadSwr);
        assert_eq!(
            Op::GetMeter(Meter::Swr).required_capability(),
            Capability::ReadMeters
        );
        assert!(!Op::GetMeter(Meter::Alc).transmits());
        assert_eq!(Op::GetFirmware.required_capability(), Capability::Identify);
        assert_eq!(
            Op::GetPowerAmplifier.required_capability(),
            Capability::Identify
        );
        assert!(!Op::GetPowerAmplifier.transmits());
        assert_eq!(
            Op::SendCw("x".into()).required_capability(),
            Capability::SendCw
        );
        assert_eq!(Op::StopCw.required_capability(), Capability::SendCw);
    }

    // Tests [@ANCHOR: radioctl_core_op_transmits]
    #[test]
    fn keying_and_cw_transmit_but_unkeying_does_not() {
        assert!(Op::SetPtt(true).transmits());
        assert!(Op::SendCw("cq".into()).transmits());
        assert!(!Op::SetPtt(false).transmits());
        assert!(!Op::StopCw.transmits());
        assert!(!Op::SetFrequency(Vfo::A, Hz(7_000_000)).transmits());
    }

    // Tests [@ANCHOR: radioctl_core_op_is_emergency]
    #[test]
    fn unkeying_and_stopping_morse_are_emergencies() {
        assert!(Op::SetPtt(false).is_emergency());
        assert!(Op::StopCw.is_emergency());
        assert!(!Op::SetPtt(true).is_emergency());
        assert!(!Op::SendCw("cq".into()).is_emergency());
        assert!(!Op::GetMode.is_emergency());
    }

    // Tests [@ANCHOR: radioctl_core_op_is_unkey]
    #[test]
    fn only_unkeying_is_the_unkey() {
        assert!(Op::SetPtt(false).is_unkey());
        assert!(!Op::StopCw.is_unkey());
        assert!(!Op::SetPtt(true).is_unkey());
    }
}
