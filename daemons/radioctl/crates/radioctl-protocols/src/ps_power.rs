// SPDX-License-Identifier: AGPL-3.0-or-later
//! The `PS` (power switch) command of the Kenwood and Yaesu ASCII engines: `PS0;` off, `PS1;` on,
//! `PS;` read. Shared by `kenwood.rs`, `kenwood_ts890.rs` and `yaesu.rs`.
//!
//! Facts from the radios' own command references (read in the manual store, not copied): a radio
//! that is off, or asleep, is woken by a dummy byte (`;`) sent first, then `PS1;` after a wait. The
//! TS-590S/SG book says wait more than 200 ms and send `PS1;` within 2 seconds of the dummy; the
//! TS-890S book says wait about 100 ms; the TS-480 book sends a string of `;` first; the
//! FT-991A, FT-891, FTDX10 and FTDX101 books say the dummy goes first and `PS1;` follows after 1 and
//! before 2 seconds; the FTDX5000 book says send `PS1;` twice, a second apart. A radio started this
//! way answers `PS1;` (the TS-890S first `PS3;`, activating) when it is up. Nothing here is
//! verified on a radio. A radio that is only in standby with the CPU asleep may need the wake; a
//! radio whose USB port is powered off with the radio (or whose RS-232C port cannot do it: FTDX10,
//! FTDX101) cannot be woken at all.

use std::time::Duration;

use radioctl_core::engine::{ReplyKind, Request, Stage};
use radioctl_core::op::{Field, Observation};

/// How long a radio is given to start after `PS1;` before anything else is sent to it. No book
/// gives a figure; this is the time it needs to answer again, with margin, and a command sent into
/// a radio that is still starting is only lost.
pub const POWER_ON_WAIT: Duration = Duration::from_secs(5);

// [@ANCHOR: radioctl_ps_power_set]
/// `PS0;` or `PS1;` as an ordinary request with no reply to wait for (a Kenwood or Yaesu set does
/// not answer). Power-off uses this; power-on uses [`on_stages`], which sends the wake first.
pub fn set(on: bool) -> Request {
    Request {
        bytes: if on {
            b"PS1;".to_vec()
        } else {
            b"PS0;".to_vec()
        },
        reply: ReplyKind::None,
    }
}

// [@ANCHOR: radioctl_ps_power_read]
/// `PS;`, answered `PS<n>;`.
pub fn read() -> Request {
    Request {
        bytes: b"PS;".to_vec(),
        reply: ReplyKind::Observation(Field::PowerState),
    }
}

// [@ANCHOR: radioctl_ps_power_decode]
/// The observation in a `PS<n>;` answer (`text` is the answer without its `;`): `1` is on; `0`,
/// `2` (switching off) and `3` (switching on, still starting) are not yet on; anything else is
/// not a `PS` answer.
pub fn decode(text: &str) -> Option<Observation> {
    match text.strip_prefix("PS")? {
        "1" => Some(Observation::PowerState(true)),
        "0" | "2" | "3" | "4" | "5" | "6" | "9" => Some(Observation::PowerState(false)),
        _ => None,
    }
}

// [@ANCHOR: radioctl_ps_power_on_stages]
/// The power-on sequence: the dummy `;`, `dummy_wait`, then `PS1;` sent `ps_count` times
/// `ps_gap` apart, and the boot wait after the last. The caller picks the waits from its family's
/// books (see the module note).
pub fn on_stages(dummy_wait: Duration, ps_count: u8, ps_gap: Duration) -> Vec<Stage> {
    let mut stages = vec![Stage {
        bytes: b";".to_vec(),
        wait: dummy_wait,
    }];
    for sent in 1..=ps_count.max(1) {
        stages.push(Stage {
            bytes: b"PS1;".to_vec(),
            wait: if sent == ps_count.max(1) {
                POWER_ON_WAIT
            } else {
                ps_gap
            },
        });
    }
    stages
}
