// SPDX-License-Identifier: AGPL-3.0-or-later
//! Exports the keying model's counterexamples as event lists (`traces/keying.json`) for the relay's conformance replay (hams_com
//! `daemons/hams_local_relay/src/keying_model_replay_tests.rs`, which keeps a copy of the file). The test fails when the committed
//! file differs from what the model produces now; `TX_PROTOCOL_WRITE_TRACES=1` rewrites it.
use stateright::{Checker, HasDiscoveries, Model};
use tx_protocol_models::keying::{Cfg, Keying, K1, K2, L1, R1, S1};

struct Trace {
    name: &'static str,
    finding: &'static str,
    property: &'static str,
    fixed_by: &'static str,
    /// Whether the relay replay can drive it: the steps are calls the harness can make, in this order.
    replay: &'static str,
    cfg: Cfg,
}

const TOKENS: &str = "hams_com night_shift_todo/high/relay-key-tokens-by-construction-903cd9c8.md";

fn traces() -> Vec<Trace> {
    let sdr = || {
        let mut c = Cfg::current().sdr_only();
        c.revokes = 0;
        c.hold_releases = 0;
        c
    };
    vec![
        Trace {
            name: "k1_confirm_records_another_sources_key_on",
            finding: "8a",
            property: K1,
            fixed_by: TOKENS,
            replay: "yes",
            cfg: Cfg::current().cat_only(),
        },
        Trace {
            name: "k2_table_locked_behind_a_hung_rig_call",
            finding: "8b",
            property: K2,
            fixed_by: TOKENS,
            replay: "yes",
            cfg: Cfg::current().cat_only(),
        },
        Trace {
            name: "s1_a_stale_unkey_cuts_a_newer_transmission",
            finding: "9",
            property: S1,
            fixed_by: TOKENS,
            replay: "yes",
            cfg: Cfg {
                serial_start: true,
                unclaim_by_claim: true,
                ..Cfg::current().sdr_only()
            },
        },
        Trace {
            name: "s1_a_refused_same_owner_start_unkeys_the_winner",
            finding: "10a",
            property: S1,
            fixed_by: "hams_com #14239 (start mutex)",
            replay: "no: the interleaving is inside start_claiming; #14239 has its own test",
            cfg: sdr(),
        },
        Trace {
            name: "s1_unclaim_by_owner_with_the_guards_swapped",
            finding: "10b",
            property: S1,
            fixed_by: TOKENS,
            replay: "no: the order is PumpJob's field order; the key-token to-do tests it with the fields swapped",
            cfg: Cfg {
                serial_start: true,
                done_before_unclaim: true,
                ..sdr()
            },
        },
        Trace {
            name: "l1_a_failed_off_frees_the_antenna_lease",
            finding: "12",
            property: L1,
            fixed_by: "hams_com night_shift_todo/high/relay-switch-owner-and-transmit-leases-for-external-antenna-switches-dde4a116.md",
            replay: "yes",
            cfg: Cfg::current().lease_only(),
        },
        Trace {
            name: "r1_a_move_written_after_a_stop",
            finding: "18",
            property: R1,
            fixed_by: "hams_com night_shift_todo/medium/rotator-stop-epoch-checked-at-the-write-f4ef2cbb.md",
            replay: "yes",
            cfg: Cfg::current().rotator_only(),
        },
    ]
}

/// The counterexample for `property`, cut at the first state that violates it.
fn events(cfg: Cfg, property: &'static str) -> Vec<String> {
    let c = Keying::new(cfg.clone())
        .checker()
        .threads(1)
        .finish_when(HasDiscoveries::AnyFailures)
        .spawn_bfs()
        .join();
    let path = c
        .discovery(property)
        .unwrap_or_else(|| panic!("no counterexample for {property}"));
    let model = Keying::new(cfg);
    let condition = model
        .properties()
        .into_iter()
        .find(|p| p.name == property)
        .unwrap()
        .condition;
    let mut s = model.init_states().remove(0);
    let mut out = vec![];
    for a in path.into_actions() {
        s = model.next_state(&s, a).unwrap();
        out.push(format!("{a:?}"));
        if !condition(&model, &s) {
            break;
        }
    }
    out
}

fn json() -> String {
    let mut o = String::from(
        "{\n  \"source\": \"hams_open daemons/radioctl/models/tx_protocol/tests/traces.rs (Cfg::current(): main as of 2026-12-08)\",\n  \"traces\": [\n",
    );
    let all = traces();
    for (i, t) in all.iter().enumerate() {
        let ev: Vec<String> = events(t.cfg.clone(), t.property)
            .into_iter()
            .map(|e| format!("\"{e}\""))
            .collect();
        o.push_str(&format!(
            "    {{\n      \"name\": \"{}\",\n      \"finding\": \"{}\",\n      \"property\": \"{}\",\n      \"fixed_by\": \"{}\",\n      \"replay\": \"{}\",\n      \"events\": [{}]\n    }}{}\n",
            t.name,
            t.finding,
            &t.property[..2],
            t.fixed_by,
            t.replay,
            ev.join(", "),
            if i + 1 < all.len() { "," } else { "" }
        ));
    }
    o.push_str("  ]\n}\n");
    o
}

#[test]
fn the_committed_traces_are_the_models_counterexamples() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/traces/keying.json");
    let now = json();
    if std::env::var_os("TX_PROTOCOL_WRITE_TRACES").is_some() {
        std::fs::write(path, &now).unwrap();
    }
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    assert_eq!(
        committed, now,
        "traces/keying.json is stale: rerun with TX_PROTOCOL_WRITE_TRACES=1 and copy it to the relay's replay fixture"
    );
}
