// SPDX-License-Identifier: AGPL-3.0-or-later
//! Exports the whole-protocol model's I1 counterexamples (the variants that break the rule the transmit actor keeps) as event
//! lists, `traces/tx_actor.json`, for radioctl-core's replay test (`crates/radioctl-core/tests/integration/tx_actor_replay.rs`).
//! The replay drives the real actor with the inputs of each trace; since the real actor keeps the rule, the same interleaving must
//! end with the radio unkeyed. The test fails when the committed file differs from what the model produces now;
//! `TX_PROTOCOL_WRITE_TRACES=1` rewrites it.
use stateright::{Checker, HasDiscoveries, Model};
use tx_protocol_models::protocol::{Cfg, Proto};

const I1: &str = "I1: an off request is never outrun by a PTT-on";

fn variants() -> Vec<(&'static str, Cfg)> {
    vec![
        (
            "no_epoch_check",
            Cfg {
                no_epoch_check: true,
                ..Cfg::design()
            },
        ),
        (
            "snap_at_dequeue",
            Cfg {
                snap_at_dequeue: true,
                ..Cfg::design()
            },
        ),
        (
            "off_bypasses_lock",
            Cfg {
                off_bypasses_lock: true,
                ..Cfg::design()
            },
        ),
    ]
}

/// The counterexample's actions, cut at the first state that violates I1.
fn events(cfg: Cfg) -> Vec<String> {
    let c = Proto::new(cfg.clone())
        .checker()
        .threads(1)
        .finish_when(HasDiscoveries::AnyFailures)
        .spawn_bfs()
        .join();
    let path = c.discovery(I1).expect("a counterexample for I1");
    path.into_actions()
        .iter()
        .map(|a| format!("{a:?}"))
        .collect()
}

fn json() -> String {
    let mut o = String::from(
        "{\n  \"source\": \"hams_open daemons/radioctl/models/tx_protocol/tests/actor_traces.rs (I1 counterexamples of the broken variants)\",\n  \"traces\": [\n",
    );
    let all = variants();
    for (i, (name, cfg)) in all.iter().enumerate() {
        let ev: Vec<String> = events(cfg.clone())
            .into_iter()
            .map(|e| format!("\"{e}\""))
            .collect();
        o.push_str(&format!(
            "    {{\n      \"name\": \"{name}\",\n      \"property\": \"I1\",\n      \"events\": [{}]\n    }}{}\n",
            ev.join(", "),
            if i + 1 < all.len() { "," } else { "" }
        ));
    }
    o.push_str("  ]\n}\n");
    o
}

#[test]
fn the_committed_actor_traces_are_the_models_counterexamples() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/traces/tx_actor.json");
    let now = json();
    if std::env::var_os("TX_PROTOCOL_WRITE_TRACES").is_some() {
        std::fs::write(path, &now).unwrap();
    }
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    assert_eq!(
        committed, now,
        "traces/tx_actor.json is stale: rerun with TX_PROTOCOL_WRITE_TRACES=1"
    );
}
