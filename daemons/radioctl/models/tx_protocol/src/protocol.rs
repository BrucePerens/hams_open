// SPDX-License-Identifier: AGPL-3.0-or-later
//! The whole transmit protocol as a `stateright` model: radio actors, one switch owner, transmit leases, the off-only layers,
//! message delay and loss, and actor death. Manual chapter 17 explains each part; this file is the exact statement.
//!
//! # What is modelled
//!
//! Time is discrete. `Tick` advances every timer by one unit. A timer that must be obeyed promptly (the watchdog, an off that
//! is waiting for the port, a PTT-on write) disables `Tick` while it is overdue. Everything else may take any number of ticks.
//!
//! Per radio (`Rd`):
//! - **Relay side**: `relay_epoch`, the off-request counter the relay hands out. Every key request carries the value read when
//!   it was submitted (`ke`). Every off request bumps it and carries the new value.
//! - **Worker side**: the actor (`Act`), its mailbox, `lc` (the local off counter bumped by off-only layers), `re` (the highest
//!   relay epoch seen), the port lock, the armed watchdog (`wd`), and the off layer's pending job (`job`).
//! - **Physical**: `carrier`, how long it has been up (`age`), and the hot-switch time left after it dropped (`hot`).
//!
//! One switch owner (`Sw`) holds the position, the move state and one lease per radio. Messages between relay, worker and owner
//! sit in `net`, a set: they can be delivered in any order (delay and reordering) and some can be dropped (loss).
//!
//! # Invariants checked (ghost bits are sticky; I1 and I4 are state predicates)
//! - **I1** a carrier that is up although an off request was made after its key request was submitted must have that off owed.
//! - **I2** no switch move starts while a radio on the switch may be keyed or is inside its hot-switch time.
//! - **I3** no carrier starts while the switch is moving or settling.
//! - **I4** no carrier lasts longer than `w + c` ticks.
//! - **Recovery** (deadlock freedom): from every reachable state, protocol events alone (no new input, no new fault) lead to a
//!   settled state: all actors idle or dead, no carrier, no lease out, no job, nothing moving.
use stateright::{Model, Property};
use std::collections::BTreeSet;

/// Radios on the one shared switch.
pub const MAX_RADIOS: usize = 2;

// [@ANCHOR: radioctl_models_struct_protocol_cfg]
/// Bounds and switches for one run. `Cfg::design()` is the protocol as proposed; every other constructor breaks exactly one rule.
#[derive(Clone, Debug)]
pub struct Cfg {
    pub radios: usize,
    /// Watchdog limit in ticks.
    pub w: u8,
    /// One call timeout in ticks (the longest a PTT-on write may take).
    pub c: u8,
    /// Hot-switch delay in ticks.
    pub hot: u8,
    /// Settle time after a move in ticks.
    pub settle: u8,
    /// The longest a lease may stay out without being returned, in ticks.
    pub lease_max: u8,
    /// Key requests, soft unkey requests, relay-side hard off requests, local off requests, deaths, selects, drops, off failures.
    pub keys: u8,
    pub unkeys: u8,
    pub relay_kills: u8,
    pub local_kills: u8,
    pub deaths: u8,
    pub selects: u8,
    pub drops: u8,
    pub off_fails: u8,
    /// Rig-side keying (VOX, front panel) that reports to the owner before the carrier starts.
    pub ext_reported: u8,
    // ---- broken variants: each is off in the design ----
    /// The actor does not check the counters inside the critical section.
    pub no_epoch_check: bool,
    /// The owner moves the switch while a lease is out.
    pub move_with_lease_out: bool,
    /// The owner grants a lease while the switch is moving or settling.
    pub grant_while_moving: bool,
    /// The actor returns the lease before the off is confirmed.
    pub return_before_off: bool,
    /// The owner skips the hot-switch delay.
    pub no_hot_delay: bool,
    /// The owner frees an expired lease without an off confirmation.
    pub expiry_without_off: bool,
    /// The actor's snapshot is read when it dequeues the key, not when the request arrives.
    pub snap_at_dequeue: bool,
    /// The watchdog is armed after the PTT-on write instead of before it.
    pub arm_after_write: bool,
    /// An off-sender sends its off even if the actor holds the port.
    pub off_bypasses_lock: bool,
    /// A dying actor does not leave an off request behind.
    pub die_without_guard: bool,
    /// The owner never asks again for a lost confirmation (stuck states: the recovery pass catches it).
    pub no_owner_retry: bool,
    /// The owner never expires a lease (a dead radio keeps the switch frozen for good).
    pub no_lease_expiry: bool,
    /// An off confirmation is not tied to the lease it was asked for: any confirmation ends any lease (the first design).
    pub untagged_confirm: bool,
    /// A PTT-on already in the serial path may land after the actor died or gave up (the residual window).
    pub inflight_after_death: bool,
    /// Rig-side keying that nobody reports (the residual window).
    pub ext_unreported: u8,
}

impl Cfg {
    /// The proposed protocol on one radio with the full fault budget: a key, a soft unkey, a relay kill, a local kill, an actor
    /// death, a select of the switch and one lost message.
    pub fn design() -> Cfg {
        Cfg {
            radios: 1,
            w: 2,
            c: 1,
            hot: 1,
            settle: 1,
            lease_max: 4,
            keys: 1,
            unkeys: 1,
            relay_kills: 1,
            local_kills: 1,
            deaths: 1,
            selects: 1,
            drops: 1,
            off_fails: 0,
            ext_reported: 0,
            no_epoch_check: false,
            move_with_lease_out: false,
            grant_while_moving: false,
            return_before_off: false,
            no_hot_delay: false,
            expiry_without_off: false,
            snap_at_dequeue: false,
            arm_after_write: false,
            off_bypasses_lock: false,
            die_without_guard: false,
            no_owner_retry: false,
            no_lease_expiry: false,
            untagged_confirm: false,
            inflight_after_death: false,
            ext_unreported: 0,
        }
    }
}

impl Cfg {
    /// SO2R: two radios on one switch. Each has a key request; the only fault is one actor death, so the space stays small (the other faults are covered on one radio).
    pub fn so2r() -> Cfg {
        Cfg {
            radios: 2,
            unkeys: 0,
            relay_kills: 0,
            drops: 0,
            local_kills: 0,
            ..Cfg::design()
        }
    }

    /// One radio for the recovery pass, which keeps the whole graph in memory: the faults that strand state (a death, a lost
    /// message, a local kill), without the soft unkey that safety already covers.
    pub fn recovery() -> Cfg {
        Cfg {
            unkeys: 0,
            ..Cfg::design()
        }
    }

    /// SO2R for the recovery pass: two radios and a select, with no fault budget except a slow actor.
    pub fn so2r_recovery() -> Cfg {
        Cfg {
            deaths: 0,
            ..Cfg::so2r()
        }
    }
}

// [@ANCHOR: radioctl_models_struct_protocol_act]
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum Act {
    Idle,
    LeaseWait,
    Ready,
    Writing,
    Keyed,
    Unkeying,
    Dead,
}

// [@ANCHOR: radioctl_models_struct_protocol_mailbox_item]
/// What sits in an actor's mailbox. FIFO.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum Q {
    Key { ke: u8, snap: u8 },
    Unkey,
    OffDone,
}

// [@ANCHOR: radioctl_models_struct_protocol_message]
/// A message in flight.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum Msg {
    /// Relay to worker: a key request, with the relay epoch read at submit.
    Key {
        r: u8,
        ke: u8,
    },
    /// Relay to worker: an off request. `soft` goes through the actor; otherwise the off layer sends it. `tag` is the lease nonce
    /// when the owner sent it (0 otherwise).
    Off {
        r: u8,
        e: u8,
        soft: bool,
        tag: u8,
    },
    Req {
        r: u8,
        n: u8,
    },
    Grant {
        r: u8,
        n: u8,
    },
    Deny {
        r: u8,
        n: u8,
    },
    /// Actor to owner. `used` means a PTT-on may have been sent and the off is confirmed.
    Return {
        r: u8,
        n: u8,
        used: bool,
    },
    /// Off layer to owner: the off that the owner asked for (tag `n`) is on the wire.
    Confirmed {
        r: u8,
        n: u8,
    },
}

// [@ANCHOR: radioctl_models_struct_protocol_radio]
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Rd {
    pub relay_epoch: u8,
    pub act: Act,
    pub ke: u8,
    pub snap: u8,
    /// Ghost: the snapshot the request really had on arrival (used by the I1 judgement even when a variant reads a later one).
    pub gsnap: u8,
    pub nonce: u8,
    pub mbox: Vec<Q>,
    pub lc: u8,
    pub re: u8,
    pub lock_actor: bool,
    pub wd: Option<u8>,
    pub job: bool,
    pub confirm: u8,
    pub wr: u8,
    pub landed: bool,
    pub stray_write: bool,
    pub carrier: bool,
    pub ext: bool,
    pub age: u8,
    pub hot: u8,
    pub on_ke: u8,
    pub on_lc: u8,
    pub keys_left: u8,
    pub unkeys_left: u8,
    /// Ticks a failed PTT-off write still occupies (the call timed out); the off is sent again when it reaches 0.
    pub ofl: u8,
}

// [@ANCHOR: radioctl_models_struct_protocol_lease_state]
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Ls {
    Free,
    Granted { age: u8, n: u8 },
    Expired { n: u8 },
    Cooling(u8),
}

// [@ANCHOR: radioctl_models_struct_protocol_move]
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Mv {
    Idle,
    Moving,
    Settling(u8),
}

// [@ANCHOR: radioctl_models_struct_protocol_switch]
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Sw {
    pub pos: u8,
    pub mv: Mv,
    pub ls: Vec<Ls>,
    /// Rig-side keying reported to the owner (maybe keyed).
    pub maybe: Vec<bool>,
}

// [@ANCHOR: radioctl_models_struct_protocol_state]
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct St {
    pub rd: Vec<Rd>,
    pub sw: Sw,
    pub net: BTreeSet<Msg>,
    pub selects_left: u8,
    pub relay_kills_left: u8,
    pub local_kills_left: u8,
    pub deaths_left: u8,
    pub drops_left: u8,
    pub fails_left: u8,
    pub ext_left: u8,
    pub ext_unrep_left: u8,
    /// Sticky ghost bits: 1 = I2 violated, 2 = I3 violated.
    pub viol: u8,
}

// [@ANCHOR: radioctl_models_struct_protocol_event]
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Ev {
    // inputs and faults (never taken by the recovery check)
    UserKey(u8),
    UserUnkey(u8),
    RelayKill(u8),
    LocalKill(u8),
    Die(u8),
    Drop(Msg),
    Select,
    ExtKey(u8, bool),
    OffFail(u8),
    // protocol events
    DeliverKey(Msg),
    DeliverOff(Msg),
    Dequeue(u8),
    Consume(u8),
    GrantIn(Msg),
    DenyIn(Msg),
    LeaseTimeout(u8),
    UnkeyAbort(u8),
    EnterCs(u8),
    OnLand(u8),
    WriteDone(u8),
    WriteFail(u8),
    KeyedUnkey(u8),
    KeyedOffDone(u8),
    ActorOff(u8),
    WdFire(u8),
    OffSend(u8),
    OwnerReq(Msg),
    OwnerReturn(Msg),
    OwnerConfirmed(Msg),
    LeaseExpire(u8),
    OwnerRetry(u8),
    Release(u8),
    MoveDone,
    SettleEnd,
    ExtEnd(u8),
    Tick,
}

impl Ev {
    /// Inputs and faults: the recovery check never takes these.
    pub fn is_environment(&self) -> bool {
        matches!(
            self,
            Ev::UserKey(_)
                | Ev::UserUnkey(_)
                | Ev::RelayKill(_)
                | Ev::LocalKill(_)
                | Ev::Die(_)
                | Ev::Drop(_)
                | Ev::Select
                | Ev::ExtKey(..)
                | Ev::OffFail(_)
        )
    }
}

// [@ANCHOR: radioctl_models_struct_protocol_model]
pub struct Proto {
    pub cfg: Cfg,
}

impl Proto {
    pub fn new(cfg: Cfg) -> Proto {
        Proto { cfg }
    }

    fn hot_left(&self) -> u8 {
        self.cfg.hot
    }
}

fn off_in_net(net: &BTreeSet<Msg>, r: u8) -> bool {
    net.iter()
        .any(|m| matches!(m, Msg::Off { r: x, .. } if *x == r))
}

// [@ANCHOR: radioctl_models_i1_ok]
/// I1 for radio `r`: a carrier that an off request made after its key request must end has that off owed.
fn i1_ok(s: &St, r: usize) -> bool {
    let d = &s.rd[r];
    if !d.carrier || d.ext {
        return true;
    }
    let stale = d.relay_epoch > d.on_ke || d.lc > d.on_lc;
    if !stale {
        return true;
    }
    d.job || off_in_net(&s.net, r as u8) || d.mbox.contains(&Q::Unkey) || d.act == Act::Unkeying
}

impl Model for Proto {
    type State = St;
    type Action = Ev;

    // [@ANCHOR: radioctl_models_init_states]
    fn init_states(&self) -> Vec<St> {
        let c = &self.cfg;
        let rd = (0..c.radios)
            .map(|_| Rd {
                relay_epoch: 0,
                act: Act::Idle,
                ke: 0,
                snap: 0,
                gsnap: 0,
                nonce: 0,
                mbox: vec![],
                lc: 0,
                re: 0,
                lock_actor: false,
                wd: None,
                job: false,
                confirm: 0,
                wr: 0,
                landed: false,
                stray_write: false,
                carrier: false,
                ext: false,
                age: 0,
                hot: 0,
                on_ke: 0,
                on_lc: 0,
                keys_left: c.keys,
                unkeys_left: c.unkeys,
                ofl: 0,
            })
            .collect();
        vec![St {
            rd,
            sw: Sw {
                pos: 0,
                mv: Mv::Idle,
                ls: vec![Ls::Free; c.radios],
                maybe: vec![false; c.radios],
            },
            net: BTreeSet::new(),
            selects_left: c.selects,
            relay_kills_left: c.relay_kills,
            local_kills_left: c.local_kills,
            deaths_left: c.deaths,
            drops_left: c.drops,
            fails_left: c.off_fails,
            ext_left: c.ext_reported,
            ext_unrep_left: c.ext_unreported,
            viol: 0,
        }]
    }

    // [@ANCHOR: radioctl_models_actions]
    fn actions(&self, s: &St, out: &mut Vec<Ev>) {
        let c = &self.cfg;
        for (i, d) in s.rd.iter().enumerate() {
            let r = i as u8;
            // ---- inputs and faults
            if d.keys_left > 0 {
                out.push(Ev::UserKey(r));
            }
            if d.unkeys_left > 0 {
                out.push(Ev::UserUnkey(r));
            }
            if s.relay_kills_left > 0 {
                out.push(Ev::RelayKill(r));
            }
            if s.local_kills_left > 0 {
                out.push(Ev::LocalKill(r));
            }
            if s.deaths_left > 0 && d.act != Act::Dead {
                out.push(Ev::Die(r));
            }
            if s.fails_left > 0 && d.ofl == 0 && (d.job || d.act == Act::Unkeying) {
                out.push(Ev::OffFail(r));
            }
            if s.ext_left > 0 && !d.carrier && d.hot == 0 && !s.sw.maybe[i] && s.sw.mv == Mv::Idle {
                out.push(Ev::ExtKey(r, true));
            }
            if s.ext_unrep_left > 0 && !d.carrier {
                out.push(Ev::ExtKey(r, false));
            }
            if d.ext && d.carrier {
                out.push(Ev::ExtEnd(r));
            }
            if d.ext && !d.carrier && d.hot == 0 && s.sw.maybe[i] {
                out.push(Ev::ExtEnd(r));
            }
            // ---- delivery to the worker
            // (net messages are handled below)
            // ---- actor
            let alive = d.act != Act::Dead;
            match d.act {
                Act::Idle => {
                    if let Some(q) = d.mbox.first() {
                        match q {
                            Q::Key { .. } => out.push(Ev::Dequeue(r)),
                            _ => out.push(Ev::Consume(r)),
                        }
                    }
                }
                Act::LeaseWait => {
                    out.push(Ev::LeaseTimeout(r));
                    if d.mbox.first() == Some(&Q::Unkey) {
                        out.push(Ev::UnkeyAbort(r));
                    } else if matches!(d.mbox.first(), Some(Q::Key { .. }) | Some(Q::OffDone)) {
                        out.push(Ev::Consume(r));
                    }
                }
                Act::Ready => {
                    out.push(Ev::EnterCs(r));
                    out.push(Ev::LeaseTimeout(r));
                    if d.mbox.first() == Some(&Q::Unkey) {
                        out.push(Ev::UnkeyAbort(r));
                    } else if matches!(d.mbox.first(), Some(Q::Key { .. }) | Some(Q::OffDone)) {
                        out.push(Ev::Consume(r));
                    }
                }
                Act::Writing => {
                    if !d.landed {
                        out.push(Ev::OnLand(r));
                    } else {
                        out.push(Ev::WriteDone(r));
                    }
                    out.push(Ev::WriteFail(r));
                }
                Act::Keyed => match d.mbox.first() {
                    Some(Q::Unkey) => out.push(Ev::KeyedUnkey(r)),
                    // A notice that an off-only layer sent the off: the actor reads the PTT before it believes it (a notice can be old).
                    Some(Q::OffDone) => out.push(if d.carrier {
                        Ev::Consume(r)
                    } else {
                        Ev::KeyedOffDone(r)
                    }),
                    Some(Q::Key { .. }) => out.push(Ev::Consume(r)),
                    None => {}
                },
                Act::Unkeying => {
                    if d.ofl == 0 {
                        out.push(Ev::ActorOff(r));
                    }
                    if matches!(
                        d.mbox.first(),
                        Some(Q::OffDone) | Some(Q::Key { .. }) | Some(Q::Unkey)
                    ) {
                        out.push(Ev::Consume(r));
                    }
                }
                Act::Dead => {}
            }
            let _ = alive;
            if d.stray_write && !d.carrier {
                out.push(Ev::OnLand(r));
            }
            // ---- off layer
            if let Some(a) = d.wd {
                if a >= c.w && !d.job {
                    out.push(Ev::WdFire(r));
                }
            }
            if d.job && (!d.lock_actor || c.off_bypasses_lock) && d.ofl == 0 {
                out.push(Ev::OffSend(r));
            }
            // ---- owner
            match s.sw.ls[i] {
                Ls::Granted { age, .. } if age >= c.lease_max && !c.no_lease_expiry => {
                    out.push(Ev::LeaseExpire(r))
                }
                Ls::Cooling(0) => out.push(Ev::Release(r)),
                // The owner asks again while the confirmation has not come (its request or the reply was lost or slow).
                Ls::Expired { .. }
                    if !c.no_owner_retry
                        && !s.net.iter().any(|m| {
                            matches!(m, Msg::Off { r: x, tag, .. } if *x == r && *tag != 0)
                                || matches!(m, Msg::Confirmed { r: x, .. } if *x == r)
                        }) =>
                {
                    out.push(Ev::OwnerRetry(r))
                }
                _ => {}
            }
        }
        for m in s.net.iter() {
            match m {
                Msg::Key { .. } => out.push(Ev::DeliverKey(*m)),
                Msg::Off { .. } => out.push(Ev::DeliverOff(*m)),
                Msg::Req { .. } => out.push(Ev::OwnerReq(*m)),
                Msg::Return { .. } => out.push(Ev::OwnerReturn(*m)),
                Msg::Confirmed { .. } => out.push(Ev::OwnerConfirmed(*m)),
                Msg::Grant { .. } => out.push(Ev::GrantIn(*m)),
                Msg::Deny { .. } => out.push(Ev::DenyIn(*m)),
            }
            if s.drops_left > 0 && !matches!(m, Msg::Off { .. }) {
                out.push(Ev::Drop(*m));
            }
        }
        // ---- switch
        if s.selects_left > 0
            && s.sw.mv == Mv::Idle
            && (c.move_with_lease_out || s.sw.ls.iter().all(|l| *l == Ls::Free))
            && s.sw.maybe.iter().all(|m| !m)
        {
            out.push(Ev::Select);
        }
        match s.sw.mv {
            Mv::Moving => out.push(Ev::MoveDone),
            Mv::Settling(0) => out.push(Ev::SettleEnd),
            _ => {}
        }
        // ---- time
        if self.tick_allowed(s) {
            out.push(Ev::Tick);
        }
    }

    // [@ANCHOR: radioctl_models_next_state]
    fn next_state(&self, last: &St, ev: Ev) -> Option<St> {
        let c = &self.cfg;
        let mut s = last.clone();
        match ev {
            Ev::UserKey(r) => {
                let d = &mut s.rd[r as usize];
                d.keys_left -= 1;
                let ke = d.relay_epoch;
                s.net.insert(Msg::Key { r, ke });
            }
            Ev::UserUnkey(r) => {
                let d = &mut s.rd[r as usize];
                d.unkeys_left -= 1;
                d.relay_epoch += 1;
                let e = d.relay_epoch;
                s.net.insert(Msg::Off {
                    r,
                    e,
                    soft: true,
                    tag: 0,
                });
            }
            Ev::RelayKill(r) => {
                s.relay_kills_left -= 1;
                let d = &mut s.rd[r as usize];
                d.relay_epoch += 1;
                let e = d.relay_epoch;
                s.net.insert(Msg::Off {
                    r,
                    e,
                    soft: false,
                    tag: 0,
                });
            }
            Ev::LocalKill(r) => {
                s.local_kills_left -= 1;
                let d = &mut s.rd[r as usize];
                d.lc += 1;
                d.job = true;
            }
            Ev::Die(r) => {
                s.deaths_left -= 1;
                let d = &mut s.rd[r as usize];
                if d.act == Act::Writing && !d.landed && c.inflight_after_death {
                    d.stray_write = true;
                }
                d.act = Act::Dead;
                d.mbox.clear();
                d.lock_actor = false;
                if !c.die_without_guard {
                    d.lc += 1;
                    d.job = true;
                }
            }
            Ev::Drop(m) => {
                s.drops_left -= 1;
                s.net.remove(&m);
            }
            Ev::OffFail(r) => {
                // The PTT-off write fails: the carrier stays up, the call takes its full timeout, then the off is sent again. The
                // off is still owed (the job, or the actor in Unkeying), so no lease comes back meanwhile.
                s.fails_left -= 1;
                s.rd[r as usize].ofl = c.c;
            }
            Ev::Select => {
                s.selects_left -= 1;
                if s.rd.iter().any(|d| d.carrier || d.hot > 0) {
                    s.viol |= 1;
                }
                s.sw.mv = Mv::Moving;
            }
            Ev::ExtKey(r, reported) => {
                let i = r as usize;
                if reported {
                    s.ext_left -= 1;
                    s.sw.maybe[i] = true;
                } else {
                    s.ext_unrep_left -= 1;
                }
                if s.sw.mv != Mv::Idle {
                    s.viol |= 2;
                }
                let d = &mut s.rd[i];
                d.carrier = true;
                d.ext = true;
                d.age = 0;
            }
            Ev::ExtEnd(r) => {
                let i = r as usize;
                let hot = self.hot_left();
                let d = &mut s.rd[i];
                if d.carrier {
                    d.carrier = false;
                    d.hot = hot;
                    if !s.sw.maybe[i] {
                        d.ext = false;
                    }
                } else {
                    d.ext = false;
                    s.sw.maybe[i] = false;
                }
            }
            Ev::DeliverKey(m) => {
                s.net.remove(&m);
                if let Msg::Key { r, ke } = m {
                    let d = &mut s.rd[r as usize];
                    if d.act != Act::Dead {
                        let snap = d.lc;
                        d.mbox.push(Q::Key { ke, snap });
                    }
                }
            }
            Ev::DeliverOff(m) => {
                s.net.remove(&m);
                if let Msg::Off { r, e, soft, tag } = m {
                    let d = &mut s.rd[r as usize];
                    d.re = d.re.max(e);
                    if tag != 0 {
                        d.confirm = tag;
                    }
                    if soft && d.act != Act::Dead {
                        d.mbox.push(Q::Unkey);
                    } else {
                        d.job = true;
                    }
                }
            }
            Ev::Dequeue(r) => {
                let d = &mut s.rd[r as usize];
                if let Some(Q::Key { ke, snap }) = d.mbox.first().copied() {
                    d.mbox.remove(0);
                    d.ke = ke;
                    d.gsnap = snap;
                    d.snap = if c.snap_at_dequeue { d.lc } else { snap };
                    d.nonce += 1;
                    d.act = Act::LeaseWait;
                    let n = d.nonce;
                    s.net.insert(Msg::Req { r, n });
                }
            }
            Ev::Consume(r) => {
                let hot = self.hot_left();
                let d = &mut s.rd[r as usize];
                let q = d.mbox.remove(0);
                // An unkey that finds the actor idle still sends the (idempotent) PTT-off.
                if q == Q::Unkey && d.act == Act::Idle && d.carrier {
                    d.carrier = false;
                    d.age = 0;
                    d.hot = hot;
                    d.wd = None;
                }
            }
            Ev::GrantIn(m) => {
                s.net.remove(&m);
                if let Msg::Grant { r, n } = m {
                    let d = &mut s.rd[r as usize];
                    if d.act == Act::LeaseWait && d.nonce == n {
                        d.act = Act::Ready;
                    }
                }
            }
            Ev::DenyIn(m) => {
                s.net.remove(&m);
                if let Msg::Deny { r, n } = m {
                    let d = &mut s.rd[r as usize];
                    if d.act == Act::LeaseWait && d.nonce == n {
                        d.act = Act::Idle;
                    }
                }
            }
            Ev::LeaseTimeout(r) => {
                let d = &mut s.rd[r as usize];
                d.act = Act::Idle;
                let n = d.nonce;
                s.net.insert(Msg::Return { r, n, used: false });
            }
            Ev::UnkeyAbort(r) => {
                let d = &mut s.rd[r as usize];
                d.mbox.remove(0);
                d.act = Act::Idle;
                let n = d.nonce;
                s.net.insert(Msg::Return { r, n, used: false });
            }
            Ev::EnterCs(r) => {
                let d = &mut s.rd[r as usize];
                let ok = c.no_epoch_check || (d.lc == d.snap && d.ke >= d.re);
                if ok {
                    d.lock_actor = true;
                    if !c.arm_after_write {
                        d.wd = Some(0);
                    }
                    d.act = Act::Writing;
                    d.wr = 0;
                    d.landed = false;
                } else {
                    d.act = Act::Idle;
                    let n = d.nonce;
                    s.net.insert(Msg::Return { r, n, used: false });
                }
            }
            Ev::OnLand(r) => {
                let moving = s.sw.mv != Mv::Idle;
                let d = &mut s.rd[r as usize];
                d.landed = true;
                d.stray_write = false;
                d.carrier = true;
                d.ext = false;
                d.age = 0;
                d.on_ke = d.ke;
                d.on_lc = d.gsnap;
                if moving {
                    s.viol |= 2;
                }
            }
            Ev::WriteDone(r) => {
                let d = &mut s.rd[r as usize];
                d.lock_actor = false;
                d.act = Act::Keyed;
                if c.arm_after_write {
                    d.wd = Some(0);
                }
            }
            Ev::WriteFail(r) => {
                let d = &mut s.rd[r as usize];
                if !d.landed && c.inflight_after_death {
                    d.stray_write = true;
                }
                d.lock_actor = false;
                d.act = Act::Unkeying;
                if c.arm_after_write && d.carrier {
                    d.wd = Some(0);
                }
            }
            Ev::KeyedUnkey(r) => {
                let d = &mut s.rd[r as usize];
                d.mbox.remove(0);
                d.act = Act::Unkeying;
                if c.return_before_off {
                    let n = d.nonce;
                    s.net.insert(Msg::Return { r, n, used: true });
                }
            }
            Ev::KeyedOffDone(r) => {
                let d = &mut s.rd[r as usize];
                d.mbox.remove(0);
                d.act = Act::Idle;
                let n = d.nonce;
                s.net.insert(Msg::Return { r, n, used: true });
            }
            Ev::ActorOff(r) => {
                let hot = self.hot_left();
                let d = &mut s.rd[r as usize];
                if d.carrier {
                    d.carrier = false;
                    d.age = 0;
                    d.hot = hot;
                }
                d.wd = None;
                d.act = Act::Idle;
                let n = d.nonce;
                if !c.return_before_off {
                    s.net.insert(Msg::Return { r, n, used: true });
                }
            }
            Ev::WdFire(r) => {
                let d = &mut s.rd[r as usize];
                d.lc += 1;
                d.job = true;
            }
            Ev::OffSend(r) => {
                let hot = self.hot_left();
                let d = &mut s.rd[r as usize];
                d.job = false;
                if d.carrier {
                    d.carrier = false;
                    d.age = 0;
                    d.hot = hot;
                }
                d.wd = None;
                let tag = std::mem::take(&mut d.confirm);
                if d.act != Act::Dead {
                    d.mbox.push(Q::OffDone);
                }
                if tag != 0 || c.untagged_confirm {
                    s.net.insert(Msg::Confirmed { r, n: tag });
                }
            }
            Ev::OwnerReq(m) => {
                s.net.remove(&m);
                if let Msg::Req { r, n } = m {
                    let i = r as usize;
                    let can = (s.sw.mv == Mv::Idle || c.grant_while_moving)
                        && matches!(s.sw.ls[i], Ls::Free | Ls::Cooling(_));
                    if can {
                        s.sw.ls[i] = Ls::Granted { age: 0, n };
                        s.net.insert(Msg::Grant { r, n });
                    } else {
                        s.net.insert(Msg::Deny { r, n });
                    }
                }
            }
            Ev::OwnerReturn(m) => {
                s.net.remove(&m);
                if let Msg::Return { r, n, used } = m {
                    let i = r as usize;
                    if let Ls::Granted { n: gn, .. } = s.sw.ls[i] {
                        if gn == n {
                            s.sw.ls[i] = if used && !c.no_hot_delay {
                                Ls::Cooling(c.hot)
                            } else {
                                Ls::Free
                            };
                        }
                    }
                }
            }
            Ev::OwnerConfirmed(m) => {
                s.net.remove(&m);
                if let Msg::Confirmed { r, n } = m {
                    let i = r as usize;
                    let takes = s.sw.ls[i] == (Ls::Expired { n })
                        || (c.untagged_confirm
                            && matches!(s.sw.ls[i], Ls::Granted { .. } | Ls::Expired { .. }));
                    if takes {
                        s.sw.ls[i] = if c.no_hot_delay {
                            Ls::Free
                        } else {
                            Ls::Cooling(c.hot)
                        };
                    }
                }
            }
            Ev::LeaseExpire(r) => {
                let i = r as usize;
                if let Ls::Granted { n, .. } = s.sw.ls[i] {
                    if c.expiry_without_off {
                        s.sw.ls[i] = Ls::Free;
                    } else {
                        s.sw.ls[i] = Ls::Expired { n };
                        let d = &mut s.rd[i];
                        d.relay_epoch += 1;
                        let e = d.relay_epoch;
                        s.net.insert(Msg::Off {
                            r,
                            e,
                            soft: false,
                            tag: n,
                        });
                    }
                }
            }
            Ev::OwnerRetry(r) => {
                let i = r as usize;
                if let Ls::Expired { n } = s.sw.ls[i] {
                    let e = s.rd[i].relay_epoch;
                    s.net.insert(Msg::Off {
                        r,
                        e,
                        soft: false,
                        tag: n,
                    });
                }
            }
            Ev::Release(r) => {
                s.sw.ls[r as usize] = Ls::Free;
            }
            Ev::MoveDone => {
                s.sw.pos ^= 1;
                s.sw.mv = Mv::Settling(c.settle);
            }
            Ev::SettleEnd => {
                s.sw.mv = Mv::Idle;
            }
            Ev::Tick => {
                let (w, cc, lm) = (c.w, c.c, c.lease_max);
                for d in s.rd.iter_mut() {
                    if d.carrier && !d.ext {
                        d.age = (d.age + 1).min(w + cc * (1 + c.off_fails) + 1);
                    }
                    d.ofl = d.ofl.saturating_sub(1);
                    if !d.carrier {
                        d.hot = d.hot.saturating_sub(1);
                    }
                    if let Some(a) = d.wd {
                        d.wd = Some((a + 1).min(w));
                    }
                    if d.act == Act::Writing {
                        d.wr = (d.wr + 1).min(cc);
                    }
                }
                for l in s.sw.ls.iter_mut() {
                    *l = match *l {
                        Ls::Granted { age, n } => Ls::Granted {
                            age: (age + 1).min(lm),
                            n,
                        },
                        Ls::Cooling(t) => Ls::Cooling(t.saturating_sub(1)),
                        other => other,
                    };
                }
                if let Mv::Settling(t) = s.sw.mv {
                    s.sw.mv = Mv::Settling(t.saturating_sub(1));
                }
            }
        }
        Some(s)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always(
                "I1: an off request is never outrun by a PTT-on",
                |_, s: &St| (0..s.rd.len()).all(|r| i1_ok(s, r)),
            ),
            Property::always(
                "I2: no move while a radio may be keyed or hot",
                |_, s: &St| s.viol & 1 == 0,
            ),
            Property::always(
                "I3: no PTT-on while the switch moves or settles",
                |_, s: &St| s.viol & 2 == 0,
            ),
            Property::sometimes("a PTT-on lands", |_, s: &St| s.rd.iter().any(|d| d.carrier)),
            Property::sometimes(
                "both radios of the switch are keyed at once",
                |_, s: &St| s.rd.iter().all(|d| d.carrier),
            ),
            Property::sometimes("the switch completes a move", |_, s: &St| s.sw.pos == 1),
            Property::sometimes("an expired lease is out", |_, s: &St| {
                s.sw.ls.iter().any(|l| matches!(l, Ls::Expired { .. }))
            }),
            Property::always(
                "I4: the carrier never outlives w + c (plus c per failed off write)",
                |m: &Proto, s: &St| {
                    let bound = m.cfg.w + m.cfg.c * (1 + m.cfg.off_fails);
                    s.rd.iter().all(|d| d.ext || d.age <= bound)
                },
            ),
        ]
    }
}

impl Proto {
    // [@ANCHOR: radioctl_models_tick_allowed]
    /// Time may pass unless something that must be prompt is overdue.
    fn tick_allowed(&self, s: &St) -> bool {
        let c = &self.cfg;
        for d in &s.rd {
            if d.act == Act::Writing && d.wr >= c.c {
                return false;
            }
            if let Some(a) = d.wd {
                if a >= c.w && !d.job {
                    return false;
                }
            }
            if d.job && (!d.lock_actor || c.off_bypasses_lock) && d.ofl == 0 {
                return false;
            }
        }
        true
    }

    /// Settled: nothing in flight, nothing held, nothing moving.
    pub fn settled(&self, s: &St) -> bool {
        s.rd.iter().all(|d| {
            matches!(d.act, Act::Idle | Act::Dead)
                && !d.carrier
                && d.hot == 0
                && d.wd.is_none()
                && !d.job
                && d.ofl == 0
                && d.mbox.is_empty()
                && !d.ext
        }) && s.sw.ls.iter().all(|l| *l == Ls::Free)
            && s.sw.mv == Mv::Idle
            && s.net.is_empty()
    }
}

// [@ANCHOR: radioctl_models_struct_recovery]
/// Result of the recovery pass.
pub struct Recovery {
    pub states: usize,
    pub stuck: usize,
    pub example: Option<St>,
}

/// Deadlock freedom: explores every reachable state and checks that each can reach a settled state by protocol events alone.
// [@ANCHOR: radioctl_models_recovery]
pub fn recovery(model: &Proto) -> Recovery {
    let (n, edges, settled, _) = explore(model, None);
    let mut edges = edges;
    // Reverse reachability from the settled states over protocol edges.
    edges.sort_unstable();
    edges.dedup();
    let mut start = vec![0u32; n + 1];
    for (to, _) in &edges {
        start[*to as usize + 1] += 1;
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut good = settled;
    let mut stack: Vec<u32> = (0..n as u32).filter(|i| good[*i as usize]).collect();
    while let Some(x) = stack.pop() {
        for &(_, p) in &edges[start[x as usize] as usize..start[x as usize + 1] as usize] {
            if !good[p as usize] {
                good[p as usize] = true;
                stack.push(p);
            }
        }
    }
    let stuck = good.iter().filter(|g| !**g).count();
    // A second pass finds the first stuck state (only when there is one), so the first pass holds no states.
    let example = good
        .iter()
        .position(|g| !*g)
        .and_then(|i| explore(model, Some(i as u32)).3);
    Recovery {
        states: n,
        stuck,
        example,
    }
}

// [@ANCHOR: radioctl_models_struct_explored]
/// The state count, the protocol edges as (to, from), which states are settled, and the wanted state.
type Explored = (usize, Vec<(u32, u32)>, Vec<bool>, Option<St>);

// [@ANCHOR: radioctl_models_explore]
/// Breadth-first walk of every reachable state. Returns the state count, the protocol edges as (to, from), which states are
/// settled, and the state numbered `want`. Memory is the cost here (the so2r graph is ten million states, each with heap parts, and
/// a copy of each in a Vec plus a Vec<Vec<u32>> of predecessors took 6 GB and swapped on a loaded box: a test that looked hung):
/// the table holds a 128-bit fingerprint per state, not the state, and the queue only the frontier.
fn explore(model: &Proto, want: Option<u32>) -> Explored {
    use std::collections::{HashMap, VecDeque};
    use std::hash::{Hash, Hasher};
    fn fp(s: &St) -> u128 {
        let mut a = std::collections::hash_map::DefaultHasher::new();
        let mut b = std::collections::hash_map::DefaultHasher::new();
        0xA5u8.hash(&mut b);
        s.hash(&mut a);
        s.hash(&mut b);
        ((a.finish() as u128) << 64) | b.finish() as u128
    }
    let mut ids: HashMap<u128, u32> = HashMap::new();
    let mut queue: VecDeque<(u32, St)> = VecDeque::new();
    let mut edges: Vec<(u32, u32)> = vec![];
    let mut settled: Vec<bool> = vec![];
    let mut found = None;
    let mut add = |s: St, ids: &mut HashMap<u128, u32>, queue: &mut VecDeque<(u32, St)>| -> u32 {
        let next = ids.len() as u32;
        match ids.entry(fp(&s)) {
            std::collections::hash_map::Entry::Occupied(e) => *e.get(),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(next);
                settled.push(model.settled(&s));
                if want == Some(next) {
                    found = Some(s.clone());
                }
                queue.push_back((next, s));
                next
            }
        }
    };
    for s in model.init_states() {
        add(s, &mut ids, &mut queue);
    }
    let mut evs = vec![];
    while let Some((i, s)) = queue.pop_front() {
        evs.clear();
        model.actions(&s, &mut evs);
        for ev in evs.iter() {
            let Some(n) = model.next_state(&s, *ev) else {
                continue;
            };
            let id = add(n, &mut ids, &mut queue);
            if !ev.is_environment() {
                edges.push((id, i));
            }
        }
    }
    (ids.len(), edges, settled, found)
}
