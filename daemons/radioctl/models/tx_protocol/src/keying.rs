// SPDX-License-Identifier: AGPL-3.0-or-later
//! The relay's keying layer as it is coded today, and with key tokens handed over by construction, as a `stateright` model.
//! Manual chapter 17, section 6.7 explains it; this header is the exact statement.
//!
//! `protocol.rs` models the proposed protocol (radio actors, switch owner, leases). It never modelled the parts of today's relay
//! that sit beside it: the transmit-hold table (`TxHolds`), the SDR transmit path (grants, a shared sink, the exclusive claim a
//! start makes), a PTT-off that fails while an antenna lease is out, and the rotator's Stop. This model has those parts, each
//! reduced to the steps that decide who owns a carrier. Every rule the review of 2026-12-08 found broken is a switch in `Cfg`:
//! `Cfg::current()` is the code on main (every switch off), `Cfg::fixed()` is the token design (every switch on). The tests show
//! each finding as a counterexample against `current()` and that `fixed()` holds.
//!
//! # What is modelled (one radio; parts are independent and switched on by their budgets)
//!
//! - **CAT rig and `TxHolds`.** The rig has a generation `gen` that every key-on and every successful unkey bumps, and a carrier
//!   with the id of the source whose key-on raised it. Source A is a tracked hold: claim, key-on (which returns a token: the
//!   generation it keyed at), confirm, release "unless re-keyed" against the generation the hold recorded. Source B is another
//!   keying source on the same rig (a source with no hold, or a hold in another slot) that keys and unkeys once. Today `confirm`
//!   takes the table lock and then reads the rig's generation (`Release::generation()`; for a device-worker rig a socket call of
//!   up to 10 s), so the read is a step of its own, a key-on by B can land before it, and a hung worker keeps the lock.
//! - **Antenna lease and a failed PTT-off.** A keying takes the antenna lease and raises a carrier. Its release writes PTT-off;
//!   the write may fail (budget `off_fails`), leaving the carrier up, after which the off is retried (`emergency_unkey`, the
//!   watchdog). Today `close_gates` gives the lease back whatever the write returned. The switch may move whenever no lease is out.
//! - **SDR transmit path.** Two starts by the same owner on a radio in shared receive (`start_claiming`). A start reads whether
//!   the radio was shared, claims it exclusively (allowed for the same owner), checks the running map, then begins a grant (the
//!   sink keys; refused unless the radio is exclusive) and inserts its running entry; a refused start that made the radio exclusive gives it back. A transmission ends
//!   by a stop, a revoke (watchdog, lock-out) or an error: `handle.unkey()`, then the pump job's guards drop: `Unclaim`
//!   (`release_exclusive` by owner, which ends whatever grant is active) and `Done` (the running entry), in field order. A
//!   hold release (`Release::Sdr`) may be in flight across the end of one transmission and the start of the next.
//! - **Rotator.** A goto reads the stop counter at entry, reads the rotator (a step of its own), then writes the move. A Stop
//!   bumps the counter and goes out at once.
//!
//! # Properties (ghost bits are sticky)
//! - **K1** a hold's release never unkeys a carrier that another source keyed after the hold's own key-on and still wants.
//! - **K2** the `TxHolds` table is never locked behind a rig call that does not return.
//! - **L1** the antenna switch never moves while a carrier may be up (I2 of chapter 17, with failed offs).
//! - **S1** an SDR transmission's carrier is ended only by its own end, its own release or a safety revoke.
//! - **S2** an SDR sink is keyed only under a valid grant (nothing is left keyed by a token that ignores a stale call).
//! - **S3** a valid SDR grant only exists while the radio is held exclusively.
//! - **R1** no rotator move is written after a Stop that was requested after the goto began.
use stateright::{Model, Property};

// [@ANCHOR: radioctl_models_struct_keying_cfg]
/// Budgets and switches. A budget of 0 leaves that part out.
#[derive(Clone, Debug)]
pub struct Cfg {
    // ---- budgets
    /// Run the CAT rig with hold A and source B.
    pub cat: bool,
    /// Worker hangs during a rig call.
    pub hangs: u8,
    /// Run the antenna-lease part.
    pub lease: bool,
    /// Failed PTT-off writes.
    pub off_fails: u8,
    /// Switch moves.
    pub selects: u8,
    /// SDR starts (0, 1 or 2; all by one owner).
    pub sdr_starts: u8,
    /// Safety revokes of a live SDR grant (watchdog, lock-out).
    pub revokes: u8,
    /// Hold releases (`Release::Sdr`) that run late.
    pub hold_releases: u8,
    /// Rotator gotos and Stops.
    pub gotos: u8,
    pub stops: u8,
    // ---- the token design: each switch fixes one finding; all off = main
    /// `TxHolds::confirm` takes the key-on's token instead of reading the rig (finding 8).
    pub confirm_token: bool,
    /// `SdrKeyHandle::unkey` acts only when it flips its own grant from valid to invalid (finding 9).
    pub grant_scoped_unkey: bool,
    /// `Unclaim` gives back only the claim its own start holds; a start that runs on another start's claim takes it over
    /// (finding 10).
    pub unclaim_by_claim: bool,
    /// A failed PTT-off keeps the antenna lease until an off succeeds (finding 12).
    pub keep_lease_on_failed_off: bool,
    /// The rotator checks the stop counter under its I/O lock right before the move write (finding 18).
    pub stop_checked_at_write: bool,
    /// `start_claiming` is serialised (hams_com #14239).
    pub serial_start: bool,
    /// `PumpJob` drops `Done` before `Unclaim` (the field order swapped).
    pub done_before_unclaim: bool,
}

impl Cfg {
    fn none() -> Cfg {
        Cfg {
            cat: false,
            hangs: 0,
            lease: false,
            off_fails: 0,
            selects: 0,
            sdr_starts: 0,
            revokes: 0,
            hold_releases: 0,
            gotos: 0,
            stops: 0,
            confirm_token: false,
            grant_scoped_unkey: false,
            unclaim_by_claim: false,
            keep_lease_on_failed_off: false,
            stop_checked_at_write: false,
            serial_start: false,
            done_before_unclaim: false,
        }
    }

    /// Every part with its fault budget, as coded on main.
    pub fn current() -> Cfg {
        Cfg {
            cat: true,
            hangs: 1,
            lease: true,
            off_fails: 2,
            selects: 1,
            sdr_starts: 2,
            revokes: 1,
            hold_releases: 1,
            gotos: 1,
            stops: 1,
            ..Cfg::none()
        }
    }

    /// The token design: every fix on, and the start mutex of #14239.
    pub fn fixed() -> Cfg {
        Cfg {
            confirm_token: true,
            grant_scoped_unkey: true,
            unclaim_by_claim: true,
            keep_lease_on_failed_off: true,
            stop_checked_at_write: true,
            serial_start: true,
            ..Cfg::current()
        }
    }

    /// Only the CAT rig and the hold table.
    pub fn cat_only(self) -> Cfg {
        Cfg {
            lease: false,
            sdr_starts: 0,
            gotos: 0,
            ..self
        }
    }

    /// Only the antenna lease with failed offs.
    pub fn lease_only(self) -> Cfg {
        Cfg {
            cat: false,
            sdr_starts: 0,
            gotos: 0,
            ..self
        }
    }

    /// Only the SDR path.
    pub fn sdr_only(self) -> Cfg {
        Cfg {
            cat: false,
            lease: false,
            gotos: 0,
            ..self
        }
    }

    /// Only the rotator.
    pub fn rotator_only(self) -> Cfg {
        Cfg {
            cat: false,
            lease: false,
            sdr_starts: 0,
            ..self
        }
    }
}

// [@ANCHOR: radioctl_models_struct_keying_hold_a]
/// Hold A on the CAT rig.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum A {
    Idle,
    Claimed,
    /// Keyed; `tok` is the generation the key-on returned.
    Keyed {
        tok: u8,
    },
    /// Today's confirm: the table lock is held while the rig's generation is read.
    Reading,
    Confirmed {
        kg: u8,
    },
    Done,
}

// [@ANCHOR: radioctl_models_struct_keying_source_b]
/// Source B on the CAT rig.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum B {
    Idle,
    Keyed,
    Done,
}

// [@ANCHOR: radioctl_models_struct_keying_lease]
/// The keying that holds the antenna lease.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum L {
    Idle,
    Keyed,
    /// Its PTT-off failed; an off is owed.
    Retry,
    Done,
}

// [@ANCHOR: radioctl_models_struct_keying_sdr_start]
/// One SDR start.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum T {
    Idle,
    /// Claimed exclusively; `ws` = the radio was in shared receive when this start looked (it owns the give-back).
    Claimed {
        ws: bool,
    },
    Pumping {
        ws: bool,
    },
    /// `handle.unkey()` and the hold's end have run; the guards are still to drop (`unclaim` done or not, `done` done or not).
    Ending {
        ws: bool,
        unclaimed: bool,
        done: bool,
    },
    Finished,
}

// [@ANCHOR: radioctl_models_struct_keying_mode]
/// The SDR radio's ownership mode. `Excl(c)`: held exclusively by the one owner; `c` is the start whose claim it is (0: none
/// recorded).
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Mode {
    Shared,
    Excl(u8),
}

// [@ANCHOR: radioctl_models_struct_keying_goto]
/// The rotator's goto.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum G {
    Idle,
    Reading { snap: u8 },
    Done,
}

// [@ANCHOR: radioctl_models_struct_keying_state]
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct St {
    // CAT
    pub gen: u8,
    /// 0 none, 1 A, 2 B.
    pub carrier: u8,
    pub a: A,
    pub b: B,
    pub hung: bool,
    pub hangs_left: u8,
    // lease
    pub l: L,
    pub lcar: bool,
    pub lease_out: bool,
    pub fails_left: u8,
    pub selects_left: u8,
    // SDR (index 0 is start 1, index 1 is start 2)
    pub t: [T; 2],
    pub mode: Mode,
    pub valid: [bool; 2],
    /// The grant the arbiter has active: 0 none, else start number.
    pub active: u8,
    /// The grant whose key-on raised the sink: 0 none.
    pub sink: u8,
    /// The running map: 0 none, else start number.
    pub running: u8,
    /// A start holds the #14239 mutex.
    pub start_lock: bool,
    /// Ghost: the grant was ended by a safety revoke (its later cut is legitimate).
    pub revoked: [bool; 2],
    /// A `Release::Sdr` captured for start i+1 and not yet run.
    pub rel_inflight: [bool; 2],
    pub revokes_left: u8,
    pub rels_left: u8,
    // rotator
    pub stop_gen: u8,
    pub g: G,
    pub moving: bool,
    pub stops_left: u8,
    /// Sticky ghost bits: 1 K1, 2 L1, 4 S1, 8 R1.
    pub viol: u8,
}

// [@ANCHOR: radioctl_models_struct_keying_event]
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Ev {
    // CAT
    AClaim,
    AKeyOn,
    AConfirm,
    ARead,
    ARelease,
    BKeyOn,
    BUnkey,
    Hang,
    // lease
    LKey,
    LOffOk,
    LOffFail,
    LRetry,
    Select,
    // SDR (start number 1 or 2)
    Begin(u8),
    Run(u8),
    End(u8),
    Revoke(u8),
    HoldRelease(u8),
    HoldReleaseRun(u8),
    Unclaim(u8),
    DoneDrop(u8),
    // rotator
    Goto,
    GotoWrite,
    Stop,
}

// [@ANCHOR: radioctl_models_struct_keying_model]
pub struct Keying {
    pub cfg: Cfg,
}

impl Keying {
    pub fn new(cfg: Cfg) -> Keying {
        Keying { cfg }
    }

    // [@ANCHOR: radioctl_models_keying_sink_unkey]
    /// The sink is unkeyed on behalf of start `by` (0: the arbiter for a safety revoke). A live grant of another start that
    /// loses its carrier this way is cut (S1).
    fn sink_unkey(s: &mut St, by: u8) {
        let u = s.sink;
        if u != 0
            && u != by
            && by != 0
            && !s.revoked[(u - 1) as usize]
            && matches!(s.t[(u - 1) as usize], T::Pumping { .. })
        {
            s.viol |= 4;
        }
        s.sink = 0;
    }

    // [@ANCHOR: radioctl_models_keying_handle_unkey]
    /// `SdrKeyHandle::unkey` of start `t`.
    fn handle_unkey(&self, s: &mut St, t: u8) {
        let i = (t - 1) as usize;
        let was = s.valid[i];
        s.valid[i] = false;
        if s.active == t {
            s.active = 0;
        }
        if was || !self.cfg.grant_scoped_unkey {
            Keying::sink_unkey(s, t);
        }
    }

    // [@ANCHOR: radioctl_models_keying_end_active]
    /// The arbiter's `end_active`, on behalf of start `by`.
    fn end_active(s: &mut St, by: u8) {
        let u = s.active;
        if u != 0 {
            s.valid[(u - 1) as usize] = false;
            s.active = 0;
            if s.sink == u {
                Keying::sink_unkey(s, by);
            }
        }
    }

    // [@ANCHOR: radioctl_models_keying_give_back]
    /// A start gives back the exclusive claim (`release_exclusive` today; by claim with the fix).
    fn give_back(&self, s: &mut St, t: u8) {
        if self.cfg.unclaim_by_claim {
            if s.mode == Mode::Excl(t) {
                if s.active == t {
                    Keying::end_active(s, t);
                }
                s.mode = Mode::Shared;
            }
        } else if matches!(s.mode, Mode::Excl(_)) {
            Keying::end_active(s, t);
            s.mode = Mode::Shared;
        }
    }
}

impl Model for Keying {
    type State = St;
    type Action = Ev;

    // [@ANCHOR: radioctl_models_keying_init_states]
    fn init_states(&self) -> Vec<St> {
        let c = &self.cfg;
        let n = c.sdr_starts.min(2);
        let t = [0, 1].map(|i| if i < n { T::Idle } else { T::Finished });
        vec![St {
            gen: 0,
            carrier: 0,
            a: if c.cat { A::Idle } else { A::Done },
            b: if c.cat { B::Idle } else { B::Done },
            hung: false,
            hangs_left: c.hangs,
            l: if c.lease { L::Idle } else { L::Done },
            lcar: false,
            lease_out: false,
            fails_left: c.off_fails,
            selects_left: if c.lease { c.selects } else { 0 },
            t,
            mode: Mode::Shared,
            valid: [false; 2],
            active: 0,
            sink: 0,
            running: 0,
            start_lock: false,
            revoked: [false; 2],
            rel_inflight: [false; 2],
            revokes_left: c.revokes,
            rels_left: c.hold_releases,
            stop_gen: 0,
            g: if c.gotos > 0 { G::Idle } else { G::Done },
            moving: false,
            stops_left: if c.gotos > 0 { c.stops } else { 0 },
            viol: 0,
        }]
    }

    // [@ANCHOR: radioctl_models_keying_actions]
    fn actions(&self, s: &St, out: &mut Vec<Ev>) {
        let c = &self.cfg;
        // CAT
        match s.a {
            A::Idle => out.push(Ev::AClaim),
            A::Claimed => out.push(Ev::AKeyOn),
            A::Keyed { .. } => out.push(Ev::AConfirm),
            A::Reading if !s.hung => out.push(Ev::ARead),
            A::Confirmed { .. } => out.push(Ev::ARelease),
            _ => {}
        }
        match s.b {
            B::Idle => out.push(Ev::BKeyOn),
            B::Keyed => out.push(Ev::BUnkey),
            B::Done => {}
        }
        if s.hangs_left > 0 && s.a == A::Reading && !s.hung {
            out.push(Ev::Hang);
        }
        // lease
        match s.l {
            L::Idle => out.push(Ev::LKey),
            L::Keyed => {
                out.push(Ev::LOffOk);
                if s.fails_left > 0 {
                    out.push(Ev::LOffFail);
                }
            }
            L::Retry => out.push(Ev::LRetry),
            L::Done => {}
        }
        if s.selects_left > 0 && !s.lease_out {
            out.push(Ev::Select);
        }
        // SDR
        for i in 0..2 {
            let t = i as u8 + 1;
            match s.t[i] {
                T::Idle if !(c.serial_start && s.start_lock) => out.push(Ev::Begin(t)),
                T::Claimed { .. } => out.push(Ev::Run(t)),
                T::Pumping { .. } => {
                    out.push(Ev::End(t));
                    if s.revokes_left > 0 && s.valid[i] {
                        out.push(Ev::Revoke(t));
                    }
                    if s.rels_left > 0 && !s.rel_inflight[i] {
                        out.push(Ev::HoldRelease(t));
                    }
                }
                T::Ending {
                    ws,
                    unclaimed,
                    done,
                } => {
                    // Field order: `_unclaim` before `_done` on main.
                    let unclaim_next = !unclaimed && (!c.done_before_unclaim || done);
                    let done_next = !done && (c.done_before_unclaim || unclaimed);
                    if unclaim_next {
                        let _ = ws;
                        out.push(Ev::Unclaim(t));
                    }
                    if done_next {
                        out.push(Ev::DoneDrop(t));
                    }
                }
                _ => {}
            }
            if s.rel_inflight[i] {
                out.push(Ev::HoldReleaseRun(t));
            }
        }
        // rotator
        match s.g {
            G::Idle => out.push(Ev::Goto),
            G::Reading { .. } => out.push(Ev::GotoWrite),
            G::Done => {}
        }
        if s.stops_left > 0 {
            out.push(Ev::Stop);
        }
    }

    // [@ANCHOR: radioctl_models_keying_next_state]
    fn next_state(&self, last: &St, ev: Ev) -> Option<St> {
        let c = &self.cfg;
        let mut s = last.clone();
        match ev {
            Ev::AClaim => s.a = A::Claimed,
            Ev::AKeyOn => {
                s.gen += 1;
                s.carrier = 1;
                s.a = A::Keyed { tok: s.gen };
            }
            Ev::AConfirm => {
                if let A::Keyed { tok } = s.a {
                    s.a = if c.confirm_token {
                        A::Confirmed { kg: tok }
                    } else {
                        A::Reading
                    };
                }
            }
            Ev::ARead => s.a = A::Confirmed { kg: s.gen },
            Ev::ARelease => {
                if let A::Confirmed { kg } = s.a {
                    if s.gen == kg {
                        if s.carrier == 2 && s.b == B::Keyed {
                            s.viol |= 1;
                        }
                        s.carrier = 0;
                        s.gen += 1;
                    }
                }
                s.a = A::Done;
            }
            Ev::BKeyOn => {
                s.gen += 1;
                s.carrier = 2;
                s.b = B::Keyed;
            }
            Ev::BUnkey => {
                // B's own release "unless re-keyed" against its own key-on is modelled as a plain unkey of its carrier.
                if s.carrier == 2 {
                    s.carrier = 0;
                    s.gen += 1;
                }
                s.b = B::Done;
            }
            Ev::Hang => {
                s.hangs_left -= 1;
                s.hung = true;
            }
            Ev::LKey => {
                s.lease_out = true;
                s.lcar = true;
                s.l = L::Keyed;
            }
            Ev::LOffOk | Ev::LRetry => {
                s.lcar = false;
                s.lease_out = false;
                s.l = L::Done;
            }
            Ev::LOffFail => {
                s.fails_left -= 1;
                if !c.keep_lease_on_failed_off {
                    s.lease_out = false;
                }
                s.l = L::Retry;
            }
            Ev::Select => {
                s.selects_left -= 1;
                if s.lcar {
                    s.viol |= 2;
                }
            }
            Ev::Begin(t) => {
                let i = (t - 1) as usize;
                let ws = s.mode == Mode::Shared;
                // `claim_exclusive` for the same owner succeeds from shared receive and from its own exclusive hold.
                if ws {
                    s.mode = Mode::Excl(if c.unclaim_by_claim { t } else { 0 });
                }
                s.t[i] = T::Claimed { ws };
                s.start_lock = true;
            }
            Ev::Run(t) => {
                let i = (t - 1) as usize;
                let T::Claimed { ws } = s.t[i] else {
                    return None;
                };
                s.start_lock = false;
                if s.running != 0 || s.mode == Mode::Shared {
                    // Refused (AlreadyTransmitting, or NotExclusive from the grant); a start that made the radio exclusive gives
                    // it back.
                    if ws {
                        self.give_back(&mut s, t);
                    }
                    s.t[i] = T::Finished;
                } else {
                    s.valid[i] = true;
                    s.active = t;
                    s.sink = t;
                    s.running = t;
                    let mut owns = ws;
                    if c.unclaim_by_claim {
                        if let Mode::Excl(o) = s.mode {
                            if o != t && o != 0 {
                                // Runs on another start's claim: takes it over (the other start no longer gives it back).
                                s.mode = Mode::Excl(t);
                                owns = true;
                            }
                        }
                    }
                    s.t[i] = T::Pumping { ws: owns };
                }
            }
            Ev::End(t) => {
                let i = (t - 1) as usize;
                let T::Pumping { ws } = s.t[i] else {
                    return None;
                };
                // `tx.end()`: the keyed transmitter's drop unkeys, then ends the hold. Marked ended first: its own unkey is not a cut.
                s.t[i] = T::Ending {
                    ws,
                    unclaimed: !ws,
                    done: false,
                };
                self.handle_unkey(&mut s, t);
            }
            Ev::Revoke(t) => {
                let i = (t - 1) as usize;
                s.revokes_left -= 1;
                s.revoked[i] = true;
                // The arbiter's end_active for a safety reason (watchdog, lock-out): the grant is revoked and the sink unkeyed.
                s.valid[i] = false;
                if s.active == t {
                    s.active = 0;
                }
                if s.sink == t {
                    Keying::sink_unkey(&mut s, 0);
                }
            }
            Ev::HoldRelease(t) => {
                s.rels_left -= 1;
                s.rel_inflight[(t - 1) as usize] = true;
            }
            Ev::HoldReleaseRun(t) => {
                let i = (t - 1) as usize;
                s.rel_inflight[i] = false;
                self.handle_unkey(&mut s, t);
            }
            Ev::Unclaim(t) => {
                let i = (t - 1) as usize;
                if let T::Ending { ws, done, .. } = s.t[i] {
                    if ws {
                        self.give_back(&mut s, t);
                    }
                    s.t[i] = if done {
                        T::Finished
                    } else {
                        T::Ending {
                            ws,
                            unclaimed: true,
                            done,
                        }
                    };
                }
            }
            Ev::DoneDrop(t) => {
                let i = (t - 1) as usize;
                if s.running == t {
                    s.running = 0;
                }
                if let T::Ending { ws, unclaimed, .. } = s.t[i] {
                    s.t[i] = if unclaimed {
                        T::Finished
                    } else {
                        T::Ending {
                            ws,
                            unclaimed,
                            done: true,
                        }
                    };
                }
            }
            Ev::Goto => s.g = G::Reading { snap: s.stop_gen },
            Ev::GotoWrite => {
                if let G::Reading { snap } = s.g {
                    let stale = s.stop_gen != snap;
                    if !(stale && c.stop_checked_at_write) {
                        if stale {
                            s.viol |= 8;
                        }
                        s.moving = true;
                    }
                }
                s.g = G::Done;
            }
            Ev::Stop => {
                s.stops_left -= 1;
                s.stop_gen += 1;
                s.moving = false;
            }
        }
        Some(s)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always(K1, |_, s: &St| s.viol & 1 == 0),
            Property::always(K2, |_, s: &St| !(s.a == A::Reading && s.hung)),
            Property::always(L1, |_, s: &St| s.viol & 2 == 0),
            Property::always(S1, |_, s: &St| s.viol & 4 == 0),
            Property::always(S2, |_, s: &St| {
                s.sink == 0 || s.valid[(s.sink - 1) as usize]
            }),
            Property::always(S3, |_, s: &St| {
                !(s.valid[0] || s.valid[1]) || matches!(s.mode, Mode::Excl(_))
            }),
            Property::always(R1, |_, s: &St| s.viol & 8 == 0),
            Property::sometimes("B keys over A's hold", |_, s: &St| {
                s.carrier == 2 && matches!(s.a, A::Confirmed { .. })
            }),
            Property::sometimes("the switch moves", |_, s: &St| {
                s.l != L::Idle && s.selects_left == 0
            }),
            Property::sometimes("an SDR transmission is keyed", |_, s: &St| s.sink != 0),
            Property::sometimes(
                "the second SDR start keys after the first one ended",
                |_, s: &St| s.sink == 2 && matches!(s.t[0], T::Ending { .. } | T::Finished),
            ),
            Property::sometimes("the rotator moves", |_, s: &St| s.moving),
        ]
    }
}

pub const K1: &str = "K1: a hold's release never cuts a carrier another source keyed after it";
pub const K2: &str = "K2: the TxHolds table is never locked behind a hung rig call";
pub const L1: &str = "L1: the antenna switch never moves while a carrier may be up";
pub const S1: &str =
    "S1: an SDR carrier is ended only by its own end, its own release or a safety revoke";
pub const S2: &str = "S2: an SDR sink is keyed only under a valid grant";
pub const S3: &str = "S3: a valid SDR grant exists only while the radio is held exclusively";
pub const R1: &str = "R1: no rotator move is written after a Stop requested since the goto began";
