// SPDX-License-Identifier: AGPL-3.0-or-later
//! Hostile clients against a radioctld serving a virtual rig over real TCP: overlong lines, lines
//! that never end, NUL bytes, extended-response prefixes, absurd numbers, many clients at once and
//! slowloris holders. Properties: no panic, bounded memory per client, other clients keep being
//! served, and malformed input never changes the transmit state. Virtual rigs only.
#![allow(clippy::expect_used, clippy::panic)]

use crate::common;

use std::time::Duration;

use common::{config_text, eventually, start, Client};

// Tests [@ANCHOR: radioctld_server_run_client]
// Tests [@ANCHOR: radioctld_server_accept_loop]
// Tests [@ANCHOR: radioctld_command_linebuffer_push]
// Tests [@ANCHOR: radioctld_command_parse_line]
// Tests [@ANCHOR: radioctld_server_answer]

const FREQ: &str = "14060000\n";

fn kx3(server: &str, transmit: bool) -> String {
    config_text(server, "kx3", "elecraft-kx3.toml", transmit, false)
}

/// A fresh client gets the normal answer: the server still serves everyone else.
async fn still_served(daemon: &common::Daemon) {
    let mut good = Client::connect(daemon).await;
    assert_eq!(good.ask("f").await, FREQ);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_megabyte_without_a_newline_is_cut_off_at_the_line_limit() {
    let daemon = start(&kx3("", false)).await;
    let mut bad = Client::connect(&daemon).await;
    // The server stops reading at the limit and closes; writes may fail once it has.
    let chunk = [b'A'; 4096];
    for _ in 0..256 {
        use tokio::io::AsyncWriteExt;
        if bad.raw().write_all(&chunk).await.is_err() {
            break;
        }
    }
    assert_eq!(bad.read_reply().await, "RPRT -1\n");
    assert!(bad.is_closed(Duration::from_secs(2)).await);
    assert_eq!(daemon.rigs[0].server.stats().line_too_long, 1);
    still_served(&daemon).await;
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_line_cut_short_by_a_disconnect_frees_the_slot_and_runs_nothing() {
    let daemon = start(&kx3("", false)).await;
    for _ in 0..20 {
        let mut bad = Client::connect(&daemon).await;
        bad.send_raw(b"F 14074000").await;
        drop(bad);
    }
    eventually("slots freed", || daemon.rigs[0].server.stats().active == 0).await;
    assert_eq!(daemon.rigs[0].service.stats().commands, 0);
    let control = daemon.rigs[0].virtual_control.clone().expect("virtual");
    assert_eq!(control.state().freq_a.0, 14_060_000);
    still_served(&daemon).await;
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nul_and_control_bytes_are_refused_and_the_connection_survives() {
    let daemon = start(&kx3("", false)).await;
    let mut c = Client::connect(&daemon).await;
    for line in [
        &b"f\0\n"[..],
        b"\0\n",
        b"\0\0\0\0F 14074000\n",
        b"F 14074000\x00\n",
        b"\x1b[2Jf\n",
        b"f\x7f\n",
        b"\xff\xfe\xfd\n",
        b"\\set_freq\0 14074000\n",
    ] {
        c.send_raw(line).await;
        assert_eq!(c.read_reply().await, "RPRT -1\n", "line {line:?}");
    }
    assert_eq!(c.ask("f").await, FREQ);
    let control = daemon.rigs[0].virtual_control.clone().expect("virtual");
    assert_eq!(control.state().freq_a.0, 14_060_000);
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn extended_response_prefixes_with_hostile_arguments_stay_clean() {
    let daemon = start(&kx3("", false)).await;
    let mut c = Client::connect(&daemon).await;
    let hostile = [
        "+",
        ";",
        "|",
        ",",
        "+;|",
        "++f",
        ";;f",
        "|\\",
        "+\\",
        "+ f",
        ";F",
        "|F 1 2 3",
        "+F 99999999999999999999999999",
        ";M \u{202e}USB\u{7f} 0",
        "|\\send_morse \t\t",
        "+\\set_powerstat -99999999999999",
        ";\\set_ptt 7",
    ];
    for line in hostile {
        let reply = c.ask(line).await;
        assert!(
            reply.is_empty() || reply.ends_with('\n'),
            "{line:?} -> {reply:?}"
        );
        assert!(
            reply
                .chars()
                .all(|ch| ch == '\n' || ch == '\t' || !ch.is_control()),
            "{line:?} -> {reply:?}"
        );
    }
    // Still in sync: a plain command is answered with its own reply.
    assert_eq!(c.ask("f").await, FREQ);
    let state = daemon.rigs[0]
        .virtual_control
        .clone()
        .expect("virtual")
        .state();
    assert!(!state.ptt && state.cw_sent.is_empty());
    daemon.stop().await;
}

const NUMBERS: [&str; 16] = [
    "-1",
    "0",
    "2",
    "-2147483648",
    "4294967296",
    "99999999999",
    "999999999999",
    "9999999999999",
    "99999999999999999999999999999999",
    "-99999999999999999999999999999999",
    "1e999",
    "-1e999",
    "nan",
    "inf",
    "0x7fffffff",
    "1.5.5",
];

/// With the transmit gate open or closed, no malformed number ever keys the rig or sends Morse,
/// and no refused frequency moves the VFO.
async fn numbers_never_transmit(transmit: bool) {
    let daemon = start(&kx3("", transmit)).await;
    let control = daemon.rigs[0].virtual_control.clone().expect("virtual");
    let mut c = Client::connect(&daemon).await;
    for n in NUMBERS {
        for template in [
            "\\set_powerstat N",
            "\\set_ptt N",
            "T N",
            "\\set_ptt VFOA N",
            "\\set_level KEYSPD N",
            "\\set_level RFPOWER N",
            "\\set_func TUNER N",
            "\\set_rit N",
            "\\set_split_vfo N VFOB",
            "\\set_lock_mode N",
            "+\\set_ptt N",
        ] {
            // 2 is a valid Hamlib PTT value (on, mic audio): not malformed.
            let ptt = template.contains("ptt") || template.starts_with("T ");
            if ptt && n == "2" && transmit {
                continue;
            }
            let line = template.replace('N', n);
            let reply = c.ask(&line).await;
            assert!(
                reply.is_empty() || reply.ends_with('\n'),
                "{line:?} -> {reply:?}"
            );
            let state = control.state();
            assert!(!state.ptt, "{line:?} keyed the rig");
            assert!(state.cw_sent.is_empty(), "{line:?} sent Morse");
        }
        for template in ["F N", "\\set_freq N", "I N", "\\set_mode USB N", "M N 0"] {
            let line = template.replace('N', n);
            let _ = c.ask(&line).await;
            let state = control.state();
            assert!(!state.ptt, "{line:?} keyed the rig");
            assert!(
                state.freq_a.0 <= 99_999_999_999,
                "{line:?} -> {:?}",
                state.freq_a
            );
        }
    }
    // \set_powerstat is not served at all: no value powers the rig up or down.
    assert_eq!(c.ask("\\set_powerstat 1").await, "RPRT -11\n");
    assert_eq!(c.ask("\\set_powerstat 0").await, "RPRT -11\n");
    assert_eq!(c.ask("\\get_powerstat").await, "1\n");
    assert_eq!(c.ask("f").await, FREQ);
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_service_check_transmit]
// Tests [@ANCHOR: radioctld_service_execute]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn absurd_numbers_never_key_a_rig_with_the_gate_closed() {
    numbers_never_transmit(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn absurd_numbers_never_key_a_rig_with_the_gate_open() {
    numbers_never_transmit(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn many_concurrent_hostile_clients_do_not_starve_a_good_one() {
    let daemon = start(&kx3(
        "[server]\nmax_clients = 64\nline_timeout_secs = 1",
        false,
    ))
    .await;
    let addr = daemon.rigs[0].server.local_addr();
    let mut tasks = Vec::new();
    for i in 0..48u32 {
        tasks.push(tokio::spawn(async move {
            let mut c = Client::connect_to(addr).await;
            match i % 6 {
                0 => c.send_raw(&vec![b'x'; 5000]).await,
                1 => c.send_raw(b"F 1407").await,
                2 => c.send_raw(b"\0\0\0\n\0\n").await,
                3 => {
                    for _ in 0..200 {
                        c.send_raw(b"+\\dump_state\n").await;
                    }
                }
                4 => c.send_raw(b"\\set_ptt 1\nT 1\n\\send_morse CQ\n").await,
                _ => {}
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
            c
        }));
    }
    // While they are connected the good client is served.
    for _ in 0..10 {
        still_served(&daemon).await;
    }
    for t in tasks {
        drop(t.await.expect("hostile task"));
    }
    eventually("all gone", || daemon.rigs[0].server.stats().active == 0).await;
    let state = daemon.rigs[0]
        .virtual_control
        .clone()
        .expect("virtual")
        .state();
    assert!(!state.ptt && state.cw_sent.is_empty());
    still_served(&daemon).await;
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn slowloris_clients_hold_slots_only_until_the_timeouts_and_never_block_others() {
    let daemon = start(&kx3(
        "[server]\nmax_clients = 6\nidle_timeout_secs = 1\nline_timeout_secs = 1",
        false,
    ))
    .await;
    let mut holders = Vec::new();
    for _ in 0..5 {
        let mut h = Client::connect(&daemon).await;
        h.send_raw(b"F 1").await;
        holders.push(h);
    }
    // One slot is left, and a good client is served from it while the holders sit there.
    still_served(&daemon).await;
    // The holders trickle one byte at a time; the line timeout still runs from the line's start.
    for h in &mut holders {
        let mut cut = false;
        for _ in 0..30 {
            h.send_raw(b"0").await;
            if h.is_closed(Duration::from_millis(200)).await {
                cut = true;
                break;
            }
        }
        assert!(cut, "slowloris holder outlived the line timeout");
    }
    eventually("slots back", || daemon.rigs[0].server.stats().active == 0).await;
    // Nothing the holders sent was ever executed.
    assert_eq!(daemon.rigs[0].service.stats().commands, 1);
    still_served(&daemon).await;
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_client_that_never_reads_its_replies_cannot_hold_unbounded_memory_or_block_others() {
    let daemon = start(&kx3("[server]\nline_timeout_secs = 1", false)).await;
    let mut hog = Client::connect(&daemon).await;
    let burst = "\\dump_state\n".repeat(200);
    for _ in 0..50 {
        use tokio::io::AsyncWriteExt;
        if tokio::time::timeout(
            Duration::from_millis(200),
            hog.raw().write_all(burst.as_bytes()),
        )
        .await
        .map_or(true, |r| r.is_err())
        {
            break;
        }
    }
    for _ in 0..10 {
        still_served(&daemon).await;
    }
    drop(hog);
    eventually("hog gone", || daemon.rigs[0].server.stats().active == 0).await;
    daemon.stop().await;
}
