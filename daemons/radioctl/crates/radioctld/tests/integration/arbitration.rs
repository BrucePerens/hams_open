// SPDX-License-Identifier: AGPL-3.0-or-later
//! Several clients through the one rig actor, PTT ownership, and the closed transmit gate, on
//! virtual rigs through the production path. A refused transmit command must leave no trace at
//! the rig: not a byte on its transport, not a state change.
#![allow(clippy::expect_used, clippy::panic)]

use crate::common;

use std::time::Duration;

use common::{config_text, eventually, start, Client};
use radioctl_core::rig::TransmitPermit;
use radioctld::daemon::Daemon;
use tokio::time::sleep;

fn bytes(daemon: &Daemon) -> usize {
    daemon.rigs[0]
        .virtual_control
        .as_ref()
        .expect("virtual rig")
        .bytes_received()
}

fn ptt(daemon: &Daemon) -> bool {
    daemon.rigs[0]
        .virtual_control
        .as_ref()
        .expect("virtual rig")
        .state()
        .ptt
}

// Tests [@ANCHOR: radioctld_service_check_transmit]
// Tests [@ANCHOR: radioctld_service_refuse]
// Tests [@ANCHOR: radioctld_service_key]
// Tests [@ANCHOR: radioctld_service_send_morse]
// Tests [@ANCHOR: radioctld_service_unkey]
// Tests [@ANCHOR: radioctld_service_stats]
// Tests [@ANCHOR: radioctld_service_rig]
// Tests [@ANCHOR: radioctld_service_exec]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_transmit_command_never_reaches_the_rig() {
    let daemon = start(&config_text("", "kx3", "elecraft-kx3.toml", false, false)).await;
    let mut client = Client::connect(&daemon).await;
    assert_eq!(client.ask("f").await, "14060000\n");
    let before = bytes(&daemon);
    let refused = [
        "T 1",
        "T 2",
        "T 3",
        "+T 1",
        "b CQ TEST",
        "\\send_morse CQ",
        "+b CQ",
    ];
    for line in refused {
        let reply = client.ask(line).await;
        assert!(reply.ends_with("RPRT -9\n"), "{line}: {reply:?}");
    }
    sleep(Duration::from_millis(100)).await;
    assert_eq!(
        bytes(&daemon),
        before,
        "a refused command put bytes on the rig's transport"
    );
    let control = daemon.rigs[0]
        .virtual_control
        .as_ref()
        .expect("virtual rig");
    assert!(!control.state().ptt);
    assert!(control.state().cw_sent.is_empty());
    assert_eq!(
        daemon.rigs[0].service.stats().transmit_refused,
        refused.len() as u64
    );
    assert_eq!(
        daemon.rigs[0].service.ptt_owner(),
        None,
        "a refused key claims nothing"
    );
    assert!(daemon.rigs[0].service.rig().transmit_permit().is_none());
    assert_eq!(
        client.ask("T 0").await,
        "RPRT 0\n",
        "unkeying is always allowed"
    );
    assert!(bytes(&daemon) > before, "the unkey did reach the rig");
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_caps_dump_state]
// Tests [@ANCHOR: radioctld_service_caps_view]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_dump_state_of_a_closed_rig_advertises_no_transmit() {
    let closed = start(&config_text("", "kx3", "elecraft-kx3.toml", false, false)).await;
    let open = start(&config_text("", "kx3", "elecraft-kx3.toml", true, false)).await;
    let closed_state = Client::connect(&closed).await.ask("\\dump_state").await;
    let open_state = Client::connect(&open).await.ask("\\dump_state").await;
    assert!(closed_state.contains("\nptt_type=0x0\n"), "{closed_state}");
    assert!(open_state.contains("\nptt_type=0x1\n"), "{open_state}");
    assert_eq!(open_state.lines().count(), closed_state.lines().count() + 1);
    assert!(closed_state.ends_with("done\n"));
    closed.stop().await;
    open.stop().await;
}

// Tests [@ANCHOR: radioctld_service_key]
// Tests [@ANCHOR: radioctld_service_unkey]
// Tests [@ANCHOR: radioctld_service_disconnect]
// Tests [@ANCHOR: radioctld_server_rig_disconnect]
// Tests [@ANCHOR: radioctld_service_ptt_owner]
// Tests [@ANCHOR: radioctld_service_send_morse]
// Tests [@ANCHOR: radioctld_rigs_build_rig]
// Tests [@ANCHOR: radioctl_d_service_rig_service]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_transmitter_one_owner_and_a_departing_owner_unkeys() {
    let daemon = start(&config_text("", "kx3", "elecraft-kx3.toml", true, false)).await;
    let mut a = Client::connect(&daemon).await;
    let mut b = Client::connect(&daemon).await;
    assert_eq!(a.ask("T 1").await, "RPRT 0\n");
    eventually("the rig to be keyed", || ptt(&daemon)).await;
    assert_eq!(daemon.rigs[0].service.ptt_owner(), Some(1));
    let before = bytes(&daemon);
    assert_eq!(
        b.ask("T 1").await,
        "RPRT -9\n",
        "another client may not key"
    );
    assert_eq!(b.ask("b CQ").await, "RPRT -9\n", "nor send Morse");
    sleep(Duration::from_millis(60)).await;
    assert_eq!(
        bytes(&daemon),
        before,
        "the conflicting commands never reached the rig"
    );
    assert!(ptt(&daemon));
    assert_eq!(a.ask("t").await, "1\n");
    assert_eq!(b.ask("T 0").await, "RPRT 0\n", "anybody may unkey");
    eventually("the rig to be unkeyed", || !ptt(&daemon)).await;
    assert_eq!(daemon.rigs[0].service.ptt_owner(), None);
    assert_eq!(b.ask("T 1").await, "RPRT 0\n");
    eventually("the rig to be keyed by b", || ptt(&daemon)).await;
    assert_eq!(a.ask("T 1").await, "RPRT -9\n");
    drop(b);
    eventually("the rig to be unkeyed after its owner left", || {
        !ptt(&daemon)
    })
    .await;
    assert_eq!(daemon.rigs[0].service.ptt_owner(), None);
    assert_eq!(a.ask("T 1").await, "RPRT 0\n");
    assert!(daemon.rigs[0].service.stats().ptt_conflicts >= 3);
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_service_shutdown]
// Tests [@ANCHOR: radioctld_daemon_stop]
// Tests [@ANCHOR: radioctld_server_shutdown]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_the_daemon_unkeys_a_rig_a_client_was_keying() {
    let mut daemon = start(&config_text("", "kx3", "elecraft-kx3.toml", true, false)).await;
    let mut a = Client::connect(&daemon).await;
    assert_eq!(a.ask("T 1").await, "RPRT 0\n");
    eventually("the rig to be keyed", || ptt(&daemon)).await;
    let control = daemon.rigs[0].virtual_control.clone().expect("virtual rig");
    let served = daemon.rigs.remove(0);
    served.server.shutdown().await;
    served.service.shutdown().await;
    eventually("unkey on shutdown", || !control.state().ptt).await;
}

// Tests [@ANCHOR: radioctld_service_read]
// Tests [@ANCHOR: radioctld_service_set]
// Tests [@ANCHOR: radioctld_service_frequency]
// Tests [@ANCHOR: radioctl_d_service_counters]
// Tests [@ANCHOR: radioctl_d_service_service_stats]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_client_reads_what_the_first_set_from_the_cache() {
    let daemon = start(&config_text("", "kx3", "elecraft-kx3.toml", false, false)).await;
    let mut a = Client::connect(&daemon).await;
    let mut b = Client::connect(&daemon).await;
    assert_eq!(a.ask("F 7074000").await, "RPRT 0\n");
    let control = daemon.rigs[0].virtual_control.clone().expect("virtual rig");
    eventually("the rig to see the new frequency", || {
        control.state().freq_a.0 == 7_074_000
    })
    .await;
    let (bytes_before, hits_before) = (bytes(&daemon), daemon.rigs[0].service.stats().cache_hits);
    assert_eq!(b.ask("f").await, "7074000\n");
    assert_eq!(a.ask("f").await, "7074000\n");
    assert_eq!(
        bytes(&daemon),
        bytes_before,
        "cached reads cost the radio nothing"
    );
    assert_eq!(daemon.rigs[0].service.stats().cache_hits, hits_before + 2);
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_service_set_mode]
// Tests [@ANCHOR: radioctld_service_mode_and_width]
// Tests [@ANCHOR: radioctld_service_mode_fields]
// Tests [@ANCHOR: radioctld_service_require_mode]
// Tests [@ANCHOR: radioctld_service_set_split_vfo]
// Tests [@ANCHOR: radioctld_service_split_vfo]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn many_clients_hammering_one_rig_all_get_consistent_answers() {
    let daemon = start(&config_text("", "kx3", "elecraft-kx3.toml", false, false)).await;
    let addr = daemon.rigs[0].server.local_addr();
    let mut tasks = Vec::new();
    for worker in 0..8u64 {
        tasks.push(tokio::spawn(async move {
            let mut client = Client::connect_to(addr).await;
            for round in 0..25u64 {
                let hz = 7_000_000 + worker * 1000 + round;
                assert_eq!(client.ask(&format!("F {hz}")).await, "RPRT 0\n");
                let read = client.ask("f").await;
                let value: u64 = read.trim().parse().expect("a frequency");
                assert!((7_000_000..7_010_000).contains(&value), "{read:?}");
                assert_eq!(client.ask("M USB 2400").await, "RPRT 0\n");
                assert_eq!(client.ask("X USB 2400").await, "RPRT 0\n");
                assert!(client.ask("m").await.starts_with("USB\n"));
                assert_eq!(client.ask("S 0 VFOA").await, "RPRT 0\n");
                assert!(client.ask("s").await.starts_with("0\n"));
            }
        }));
    }
    for task in tasks {
        task.await.expect("client task");
    }
    assert_eq!(daemon.rigs[0].server.stats().accepted, 8);
    assert_eq!(daemon.rigs[0].service.rig().stats().commands_failed, 0);
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_command_morse_text]
// Tests [@ANCHOR: radioctld_service_send_morse]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn morse_text_cannot_smuggle_a_cat_command_through_an_open_gate() {
    let daemon = start(&config_text("", "kx3", "elecraft-kx3.toml", true, false)).await;
    let mut client = Client::connect(&daemon).await;
    for line in ["b CQ;TX", "b CQ;TX;", "\\send_morse ;TX;", "b CQ\u{7f}"] {
        let reply = client.ask(line).await;
        assert!(
            reply == "RPRT -11\n" || reply == "RPRT -1\n",
            "{line}: {reply:?}"
        );
    }
    sleep(Duration::from_millis(100)).await;
    assert!(!ptt(&daemon), "a Morse text keyed the transmitter");
    let control = daemon.rigs[0]
        .virtual_control
        .as_ref()
        .expect("virtual rig");
    assert!(control.state().cw_sent.is_empty());
    assert_eq!(client.ask("b CQ").await, "RPRT 0\n", "plain text is fine");
    eventually("the Morse to reach the rig", || {
        control.state().cw_sent == vec!["CQ".to_string()]
    })
    .await;
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_service_send_morse]
// Tests [@ANCHOR: radioctld_service_stop_morse]
// Tests [@ANCHOR: radioctld_service_disconnect]
// Tests [@ANCHOR: radioctld_service_ptt_owner]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_morse_sender_owns_the_transmitter_and_its_departure_unkeys() {
    let daemon = start(&config_text("", "kx3", "elecraft-kx3.toml", true, false)).await;
    let mut a = Client::connect(&daemon).await;
    let mut b = Client::connect(&daemon).await;
    assert_eq!(a.ask("b CQ").await, "RPRT 0\n");
    assert_eq!(
        daemon.rigs[0].service.ptt_owner(),
        Some(1),
        "Morse puts RF on the air, so the sender holds the transmitter"
    );
    assert_eq!(
        b.ask("T 1").await,
        "RPRT -9\n",
        "nobody else may key meanwhile"
    );
    assert_eq!(b.ask("b DE").await, "RPRT -9\n");
    // B may stop the Morse although A owns the transmitter and even with the gate closed: a
    // stop path has no owner check and needs no permit. A keeps the transmitter.
    let control = daemon.rigs[0].virtual_control.clone().expect("virtual rig");
    assert_eq!(control.state().cw_sent, vec!["CQ".to_string()]);
    daemon.rigs[0].service.rig().close_transmit_gate();
    assert_eq!(b.ask("\\stop_morse").await, "RPRT 0\n");
    eventually("the stop to reach the rig", || {
        control.state().cw_stops == 1
    })
    .await;
    assert!(control.state().cw_sent.is_empty());
    assert_eq!(daemon.rigs[0].service.ptt_owner(), Some(1));
    daemon.rigs[0]
        .service
        .rig()
        .open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    let before = bytes(&daemon);
    drop(a);
    eventually("the departing sender to give up and unkey the rig", || {
        daemon.rigs[0].service.ptt_owner().is_none() && bytes(&daemon) > before
    })
    .await;
    assert_eq!(b.ask("T 1").await, "RPRT 0\n");
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_service_shutdown]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_unkeys_even_when_no_owner_is_recorded() {
    let mut daemon = start(&config_text("", "kx3", "elecraft-kx3.toml", true, false)).await;
    let control = daemon.rigs[0].virtual_control.clone().expect("virtual rig");
    let before = control.bytes_received();
    assert_eq!(daemon.rigs[0].service.ptt_owner(), None);
    let served = daemon.rigs.remove(0);
    served.server.shutdown().await;
    served.service.shutdown().await;
    eventually("an unkey to reach the rig on shutdown", || {
        control.bytes_received() > before && !control.state().ptt
    })
    .await;
}

// Tests [@ANCHOR: radioctld_service_set_mode]
// Tests [@ANCHOR: radioctld_service_mode_before]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_width_the_rig_refuses_leaves_the_mode_as_it_was() {
    let daemon = start(&config_text("", "kx3", "elecraft-kx3.toml", false, false)).await;
    let mut client = Client::connect(&daemon).await;
    assert_eq!(client.ask("M USB 2400").await, "RPRT 0\n");
    // 505 Hz is not a bandwidth the KX3 can be given: the mode change must not stay behind.
    let reply = client.ask("M LSB 505").await;
    assert_ne!(reply, "RPRT 0\n", "{reply:?}");
    assert!(reply.starts_with("RPRT -"), "{reply:?}");
    assert!(client.ask("m").await.starts_with("USB\n"));
    assert_eq!(client.ask("M LSB 2400").await, "RPRT 0\n");
    assert!(client.ask("m").await.starts_with("LSB\n"));
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_service_send_morse]
// Tests [@ANCHOR: radioctld_service_key]
// Tests [@ANCHOR: radioctld_service_disconnect]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_command_does_not_drop_the_claim_the_client_already_held() {
    // This rig can key but has no Morse: the refused `b` must not give up A's earlier claim,
    // because the rig is still keyed and A's departure has to unkey it.
    let daemon = start(&config_text("", "g71", "kenwood-th-g71.toml", true, false)).await;
    let mut a = Client::connect(&daemon).await;
    assert_eq!(a.ask("T 1").await, "RPRT 0\n");
    assert_eq!(daemon.rigs[0].service.ptt_owner(), Some(1));
    assert_ne!(a.ask("b CQ").await, "RPRT 0\n", "the rig has no Morse");
    assert_eq!(
        daemon.rigs[0].service.ptt_owner(),
        Some(1),
        "A still holds the keyed transmitter"
    );
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_service_send_morse]
// Tests [@ANCHOR: radioctld_service_key]
// Tests [@ANCHOR: radioctld_service_unkey]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_morse_the_rig_refuses_gives_back_the_claim_it_just_made() {
    // This rig can key but has no Morse. A holds nothing, so the refused `b` must not leave A
    // owning a transmitter nobody keyed: B may key at once, and B's unkey ends it.
    let daemon = start(&config_text("", "g71", "kenwood-th-g71.toml", true, false)).await;
    let mut a = Client::connect(&daemon).await;
    let mut b = Client::connect(&daemon).await;
    assert_ne!(a.ask("b CQ").await, "RPRT 0\n", "the rig has no Morse");
    assert_eq!(
        daemon.rigs[0].service.ptt_owner(),
        None,
        "a refused Morse claims nothing"
    );
    assert_eq!(b.ask("T 1").await, "RPRT 0\n", "B may key: nobody holds it");
    eventually("B's key to reach the rig", || ptt(&daemon)).await;
    assert_eq!(b.ask("T 0").await, "RPRT 0\n");
    eventually("the rig to be unkeyed", || !ptt(&daemon)).await;
    assert_eq!(daemon.rigs[0].service.ptt_owner(), None);
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_service_key]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_the_rig_never_answers_gives_back_the_claim_and_leaves_the_rig_unkeyed() {
    // The IC-7300 answers a key-on with an ack. Every answer for the next while is lost, so A's
    // `T 1` fails; A must not own a transmitter nobody confirmed, and the rig must end unkeyed.
    let daemon = start(&config_text("", "ic7300", "icom-ic-7300.toml", true, false)).await;
    let mut a = Client::connect(&daemon).await;
    let mut b = Client::connect(&daemon).await;
    assert_eq!(
        a.ask("f").await.lines().count(),
        1,
        "the frequency is known"
    );
    daemon.rigs[0]
        .virtual_control
        .as_ref()
        .expect("virtual rig")
        .drop_replies(100);
    // Four unanswered attempts of a second each.
    a.send_raw(b"T 1\n").await;
    sleep(Duration::from_secs(5)).await;
    let reply = a.read_reply().await;
    assert!(reply.starts_with("RPRT -"), "{reply:?}");
    assert_eq!(
        daemon.rigs[0].service.ptt_owner(),
        None,
        "a key that failed claims nothing"
    );
    daemon.rigs[0]
        .virtual_control
        .as_ref()
        .expect("virtual rig")
        .drop_replies(0);
    eventually("the rig to end unkeyed", || !ptt(&daemon)).await;
    // Refused until a read-back has confirmed the off; then B may key, as nobody holds it.
    let mut reply = b.ask("T 1").await;
    for _ in 0..50 {
        if reply == "RPRT 0\n" {
            break;
        }
        sleep(Duration::from_millis(200)).await;
        reply = b.ask("T 1").await;
    }
    assert_eq!(reply, "RPRT 0\n", "B may key: nobody holds it");
    eventually("B's key to reach the rig", || ptt(&daemon)).await;
    assert_eq!(b.ask("T 0").await, "RPRT 0\n");
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_service_execute]
// Tests [@ANCHOR: radioctld_service_retunes_or_repowers]
// Tests [@ANCHOR: radioctld_service_ptt_owner]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_but_the_owner_retunes_a_keyed_rig() {
    let daemon = start(&config_text("", "kx3", "elecraft-kx3.toml", true, false)).await;
    let mut a = Client::connect(&daemon).await;
    let mut b = Client::connect(&daemon).await;
    assert_eq!(a.ask("T 1").await, "RPRT 0\n");
    eventually("the rig to be keyed", || ptt(&daemon)).await;
    let before = bytes(&daemon);
    for line in ["F 7074000", "M USB 2400", "L RFPOWER 0.5", "I 7075000"] {
        assert_eq!(b.ask(line).await, "RPRT -9\n", "{line} from a non-owner");
    }
    sleep(Duration::from_millis(60)).await;
    assert_eq!(bytes(&daemon), before, "a refused command reached the rig");
    assert_eq!(b.ask("f").await, "14060000\n", "reads stay open");
    assert_eq!(
        a.ask("F 14061000").await,
        "RPRT 0\n",
        "the owner may retune"
    );
    assert_eq!(b.ask("T 0").await, "RPRT 0\n");
    eventually("the rig to be unkeyed", || !ptt(&daemon)).await;
    assert_eq!(
        b.ask("F 7074000").await,
        "RPRT 0\n",
        "after unkey anyone may"
    );
    daemon.stop().await;
}
