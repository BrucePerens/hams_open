// SPDX-License-Identifier: AGPL-3.0-or-later
//! The sans-IO protocol engine interface.
//!
//! An engine is a pure state machine: it turns an [`Op`] into the bytes to send and a statement
//! of what reply to expect, and turns received bytes into [`Inbound`] events. It never touches a
//! socket, a serial port, a runtime or a clock; the caller passes the time in as a [`Duration`]
//! since an arbitrary epoch of its own. That makes every engine replayable from a transcript
//! and fuzzable without a runtime.

use std::time::Duration;

use crate::description::RigDescription;
use crate::error::RigError;
use crate::keyer::ControlLine;
use crate::op::{Field, Observation, Op};
use crate::scope::{FilterScopeFrame, ScopeFrame};

/// A partial frame older than this when more bytes arrive is discarded as stale.
pub const PARTIAL_FRAME_TIMEOUT: Duration = Duration::from_millis(500);

// [@ANCHOR: radioctl_core_engine_reply_kind]
/// What the actor should wait for after sending a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyKind {
    /// Nothing comes back; the command is complete once written.
    None,
    /// An acknowledgement or a refusal.
    Ack,
    /// An observation of the given field.
    Observation(Field),
}

// [@ANCHOR: radioctl_core_engine_request]
/// The bytes for one command and the reply to expect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Bytes to write to the transport.
    pub bytes: Vec<u8>,
    /// The reply to wait for.
    pub reply: ReplyKind,
}

// [@ANCHOR: radioctl_core_engine_line_step]
/// One step of a control-line sequence: set a line, then hold for `hold` before the next step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineStep {
    /// The line to set.
    pub line: ControlLine,
    /// True to assert it (RTS, DTR) or put the transmit line in break.
    pub asserted: bool,
    /// How long to wait after setting it.
    pub hold: Duration,
}

// [@ANCHOR: radioctl_core_engine_stage]
/// One stage of a timed byte sequence: write `bytes`, then wait `wait` before the next stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stage {
    /// Bytes to write to the transport (no reply is expected).
    pub bytes: Vec<u8>,
    /// How long to wait after writing them.
    pub wait: Duration,
}

// [@ANCHOR: radioctl_core_engine_inbound]
/// Something decoded from received bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inbound {
    /// A value, whether asked for or sent unsolicited.
    Observation(Observation),
    /// A complete scope sweep. It is not a cache field: the actor publishes it on the scope
    /// frame stream (`seq` is assigned there).
    ScopeFrame(ScopeFrame),
    /// A complete filter-scope sweep. Like [`Inbound::ScopeFrame`] it is not a cache field: the
    /// actor publishes it on the filter-scope stream (`seq` is assigned there).
    FilterScopeFrame(FilterScopeFrame),
    /// The rig accepted the last command.
    Ack,
    /// The rig refused the last command.
    Nak,
    /// Bytes that formed no known frame.
    Unrecognised(Vec<u8>),
}

/// A protocol engine for one rig. See the module note for the sans-IO contract.
pub trait ProtocolEngine: Send + 'static {
    /// The description the engine was built from.
    fn description(&self) -> &RigDescription;

    /// Encodes a command, or says why the rig cannot do it.
    fn encode(&mut self, op: &Op) -> Result<Request, RigError>;

    /// Consumes received bytes; `now` is the caller's monotonic time.
    fn feed(&mut self, bytes: &[u8], now: Duration) -> Vec<Inbound>;

    /// A command that is sent as a sequence of control-line changes and no bytes (a receiver
    /// tuned by clocking a DDS through RTS, DTR and break). `Ok(Some(steps))` means the actor
    /// drives the steps on the transport's control lines, in order, and the command is complete
    /// with the last one; `encode` is not called. `Ok(None)`, the default, means the command is
    /// an ordinary byte request. Never transmit-capable: the actor refuses a transmitting op
    /// here, and the gate and the unkey are not the engine's business.
    fn encode_lines(&mut self, op: &Op) -> Result<Option<Vec<LineStep>>, RigError> {
        let _ = op;
        Ok(None)
    }

    /// A command that is sent as several writes with timed waits between them (a key-on that must
    /// switch the antenna relay, wait, switch the amplifier, wait, then key). `Ok(Some(stages))`
    /// means the actor writes each stage's bytes in order and waits as the stage says; `encode`
    /// is not called, and no reply is read. For a transmitting op the actor has already checked the
    /// transmit gate; an unkey runs every stage even if one fails. `Ok(None)`, the default, means
    /// an ordinary single request.
    fn encode_stages(&mut self, op: &Op) -> Result<Option<Vec<Stage>>, RigError> {
        let _ = op;
        Ok(None)
    }

    /// The link to the rig came back after a loss. Whatever session state the engine had
    /// established on the old link (Kenwood and Elecraft `AI2;` auto-information, Flex
    /// subscriptions) is gone from the rig; the engine drops any half-received frame and
    /// unanswered request, and returns the requests that set the session up again, in order,
    /// or none if it had set nothing up. The actor writes them once, after the fail-closed
    /// unkey and before the link-restored event; the default sets up nothing.
    fn link_restored(&mut self) -> Vec<Request> {
        Vec::new()
    }

    /// The requests that make a freshly opened rig ready to talk (Icom PCR power-on `H101` and
    /// `G300`, which Hamlib also sends when it opens the rig), in order, or none if the rig needs
    /// nothing. The actor writes them once when it starts with the link up, before it serves a
    /// command; a link that comes up later gets [`ProtocolEngine::link_restored`] instead, which
    /// an engine with an open step answers with the same requests. Never keys the transmitter.
    fn open_requests(&mut self) -> Vec<Request> {
        Vec::new()
    }

    /// The line speed the transport runs at, told to the engine once before the first command. A
    /// CI-V engine needs it to size the wake preamble of a CAT power-on; every other engine ignores
    /// it. The default does nothing.
    fn set_line_baud(&mut self, baud: u32) {
        let _ = baud;
    }
}

impl ProtocolEngine for Box<dyn ProtocolEngine> {
    // [@ANCHOR: radioctl_core_engine_box_description]
    /// The boxed engine's description, so one `spawn` serves every protocol family.
    fn description(&self) -> &RigDescription {
        self.as_ref().description()
    }

    // [@ANCHOR: radioctl_core_engine_box_encode]
    /// Encodes through the boxed engine.
    fn encode(&mut self, op: &Op) -> Result<Request, RigError> {
        self.as_mut().encode(op)
    }

    // [@ANCHOR: radioctl_core_engine_box_feed]
    /// Feeds the boxed engine.
    fn feed(&mut self, bytes: &[u8], now: Duration) -> Vec<Inbound> {
        self.as_mut().feed(bytes, now)
    }

    // [@ANCHOR: radioctl_core_engine_box_encode_lines]
    /// Forwards the control-line hook to the boxed engine.
    fn encode_lines(&mut self, op: &Op) -> Result<Option<Vec<LineStep>>, RigError> {
        self.as_mut().encode_lines(op)
    }

    // [@ANCHOR: radioctl_core_engine_box_encode_stages]
    /// Forwards the timed-sequence hook to the boxed engine.
    fn encode_stages(&mut self, op: &Op) -> Result<Option<Vec<Stage>>, RigError> {
        self.as_mut().encode_stages(op)
    }

    // [@ANCHOR: radioctl_core_engine_box_link_restored]
    /// Forwards the link-restored hook to the boxed engine.
    fn link_restored(&mut self) -> Vec<Request> {
        self.as_mut().link_restored()
    }

    // [@ANCHOR: radioctl_core_engine_box_open_requests]
    /// Forwards the open hook to the boxed engine.
    fn open_requests(&mut self) -> Vec<Request> {
        self.as_mut().open_requests()
    }

    // [@ANCHOR: radioctl_core_engine_box_set_line_baud]
    /// Forwards the line-speed hook to the boxed engine.
    fn set_line_baud(&mut self, baud: u32) {
        self.as_mut().set_line_baud(baud);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Hz;

    struct Echo(RigDescription);

    impl ProtocolEngine for Echo {
        fn description(&self) -> &RigDescription {
            &self.0
        }
        fn encode(&mut self, _op: &Op) -> Result<Request, RigError> {
            Ok(Request {
                bytes: b"x".to_vec(),
                reply: ReplyKind::None,
            })
        }
        fn feed(&mut self, bytes: &[u8], _now: Duration) -> Vec<Inbound> {
            vec![Inbound::Unrecognised(bytes.to_vec())]
        }
    }

    // Tests [@ANCHOR: radioctl_core_engine_box_description]
    // Tests [@ANCHOR: radioctl_core_engine_box_encode]
    // Tests [@ANCHOR: radioctl_core_engine_box_feed]
    // Tests [@ANCHOR: radioctl_core_engine_box_encode_lines]
    // Tests [@ANCHOR: radioctl_core_engine_box_link_restored]
    // Tests [@ANCHOR: radioctl_core_engine_box_open_requests]
    // Tests [@ANCHOR: radioctl_core_engine_box_set_line_baud]
    // Tests [@ANCHOR: radioctl_core_engine_inbound]
    #[test]
    fn a_boxed_engine_is_an_engine() {
        let mut boxed: Box<dyn ProtocolEngine> = Box::new(Echo(RigDescription::ic7300()));
        assert_eq!(ProtocolEngine::description(&boxed).id, "icom-ic-7300");
        let request = ProtocolEngine::encode(
            &mut boxed,
            &Op::SetFrequency(crate::units::Vfo::A, Hz(7_000_000)),
        )
        .expect("encode");
        assert_eq!(request.bytes, b"x");
        assert_eq!(
            ProtocolEngine::feed(&mut boxed, b"yz", Duration::ZERO),
            vec![Inbound::Unrecognised(b"yz".to_vec())]
        );
        assert_eq!(
            ProtocolEngine::encode_lines(
                &mut boxed,
                &Op::SetFrequency(crate::units::Vfo::A, Hz(7_000_000))
            )
            .expect("encode_lines"),
            None,
            "an ordinary engine has no control-line commands"
        );
        assert!(
            ProtocolEngine::link_restored(&mut boxed).is_empty(),
            "an engine with no session state sets nothing up"
        );
        assert!(
            ProtocolEngine::open_requests(&mut boxed).is_empty(),
            "an engine with no open step sends nothing when the rig opens"
        );
        ProtocolEngine::set_line_baud(&mut boxed, 9600);
    }
}
