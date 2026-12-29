// SPDX-License-Identifier: AGPL-3.0-or-later
//! Exports the whole-protocol model's switch-owner paths as event lists, `traces/switch_owner.json`, for the relay's replay test
//! (hams_com `daemons/hams_local_relay/src/switch_owner_replay_tests.rs`, which keeps a copy of the file): a dead radio's lease
//! expiring, two radios on one switch with a select against a keyed one, and a lost confirmation that the owner asks for again.
//! Two kinds of path: the counterexample of a broken variant (the real owner must refuse what the variant allowed) and the
//! shortest run of the design that goes through a named situation (the real owner must end where the model does). The test fails
//! when the committed file differs from what the model produces now; `TX_PROTOCOL_WRITE_TRACES=1` rewrites it.
use stateright::{Checker, HasDiscoveries, Model};
use std::collections::{HashSet, VecDeque};
use tx_protocol_models::protocol::{Act, Cfg, Ev, Ls, Msg, Proto, St};

const I2: &str = "I2: no move while a radio may be keyed or hot";

fn counterexample(cfg: Cfg) -> Vec<Ev> {
    let c = Proto::new(cfg)
        .checker()
        .threads(1)
        .finish_when(HasDiscoveries::AnyFailures)
        .spawn_bfs()
        .join();
    c.discovery(I2)
        .expect("a counterexample for I2")
        .into_actions()
}

/// The shortest run of `cfg` that reaches a state whose history `mark` has set every bit of `all` and that satisfies `goal`.
fn witness(
    cfg: Cfg,
    all: u8,
    mark: impl Fn(&St, &Ev, u8) -> u8,
    goal: impl Fn(&St) -> bool,
) -> Vec<Ev> {
    let m = Proto::new(cfg);
    // (state, marks, index of the parent in `seen_from`)
    let mut from: Vec<(usize, Option<Ev>)> = vec![(0, None)];
    let mut queue: VecDeque<(St, u8, usize)> =
        m.init_states().into_iter().map(|s| (s, 0, 0)).collect();
    let mut seen: HashSet<(St, u8)> = queue.iter().map(|(s, f, _)| (s.clone(), *f)).collect();
    let mut actions = vec![];
    while let Some((s, marks, at)) = queue.pop_front() {
        actions.clear();
        m.actions(&s, &mut actions);
        for ev in &actions {
            let Some(next) = m.next_state(&s, *ev) else {
                continue;
            };
            let marks = mark(&s, ev, marks);
            if !seen.insert((next.clone(), marks)) {
                continue;
            }
            from.push((at, Some(*ev)));
            if marks == all && goal(&next) {
                let mut path = vec![];
                let mut i = from.len() - 1;
                while let (parent, Some(e)) = from[i] {
                    path.push(e);
                    i = parent;
                }
                path.reverse();
                return path;
            }
            queue.push_back((next, marks, from.len() - 1));
        }
    }
    panic!("the model never reaches the wanted situation");
}

/// A radio dies while keyed: its lease expires, the owner asks for the off, the confirmation frees it and the switch moves.
fn dead_radio() -> Vec<Ev> {
    witness(
        Cfg::design(),
        0b111,
        |s, ev, marks| {
            marks
                | match ev {
                    Ev::Die(r)
                        if s.rd[*r as usize].carrier && s.rd[*r as usize].act == Act::Keyed =>
                    {
                        1
                    }
                    Ev::LeaseExpire(_) if marks & 1 != 0 => 2,
                    Ev::OwnerConfirmed(_) if marks & 2 != 0 => 4,
                    _ => 0,
                }
        },
        |s| s.sw.ls[0] == Ls::Free && s.sw.pos == 1,
    )
}

/// The confirmation of an expired lease's off is lost: the owner asks again and the second one frees the switch.
fn lost_confirmation() -> Vec<Ev> {
    witness(
        Cfg::design(),
        0b111,
        |_, ev, marks| {
            marks
                | match ev {
                    Ev::Drop(Msg::Confirmed { .. }) => 1,
                    Ev::OwnerRetry(_) if marks & 1 != 0 => 2,
                    Ev::OwnerConfirmed(_) if marks & 2 != 0 => 4,
                    _ => 0,
                }
        },
        |s| s.sw.ls[0] == Ls::Free && s.sw.pos == 1,
    )
}

fn traces() -> Vec<(&'static str, Vec<Ev>)> {
    vec![
        ("dead_radio_lease_expires", dead_radio()),
        ("lost_confirmation_then_retry", lost_confirmation()),
        (
            "so2r_select_against_a_keyed_radio",
            counterexample(Cfg {
                move_with_lease_out: true,
                ..Cfg::so2r()
            }),
        ),
        (
            "select_inside_the_hot_switch_delay",
            counterexample(Cfg {
                no_hot_delay: true,
                ..Cfg::design()
            }),
        ),
        (
            "expiry_without_a_confirmed_off",
            counterexample(Cfg {
                expiry_without_off: true,
                ..Cfg::design()
            }),
        ),
    ]
}

fn json() -> String {
    let mut o = String::from(
        "{\n  \"source\": \"hams_open daemons/radioctl/models/tx_protocol/tests/switch_traces.rs\",\n",
    );
    let c = Cfg::design();
    o.push_str(&format!(
        "  \"hot\": {},\n  \"lease_max\": {},\n  \"traces\": [\n",
        c.hot, c.lease_max
    ));
    let all = traces();
    for (i, (name, events)) in all.iter().enumerate() {
        let ev: Vec<String> = events.iter().map(|e| format!("\"{e:?}\"")).collect();
        o.push_str(&format!(
            "    {{\n      \"name\": \"{name}\",\n      \"events\": [{}]\n    }}{}\n",
            ev.join(", "),
            if i + 1 < all.len() { "," } else { "" }
        ));
    }
    o.push_str("  ]\n}\n");
    o
}

#[test]
fn the_committed_switch_owner_traces_are_what_the_model_produces() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/traces/switch_owner.json");
    let now = json();
    if std::env::var_os("TX_PROTOCOL_WRITE_TRACES").is_some() {
        std::fs::write(path, &now).unwrap();
    }
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    assert_eq!(
        committed, now,
        "traces/switch_owner.json is stale: rerun with TX_PROTOCOL_WRITE_TRACES=1"
    );
}
