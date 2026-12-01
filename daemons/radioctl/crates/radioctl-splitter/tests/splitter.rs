// SPDX-License-Identifier: AGPL-3.0-or-later
//! The splitter in front of a virtual KX3 driven by the real rig actor and the Elecraft engine,
//! with simulated external programs: CI-V and TS-2000 clients over in-memory streams, TCP and
//! pseudo-terminals. Nothing is keyed that is not a virtual rig.
#![allow(clippy::expect_used, clippy::panic)]
#![cfg(unix)]

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use radioctl_core::op::Op;
use radioctl_core::rig::{spawn, Freshness, RigHandle, RigOptions, TransmitPermit};
use radioctl_core::rigfile;
use radioctl_core::units::{Hz, Mode, Vfo};
use radioctl_protocols::elecraft::ElecraftEngine;
use radioctl_protocols::io::{spawn_virtual_rig, VirtualRigControl};
use radioctl_protocols::virtual_rig::{PanelChange, VirtualRig};
use radioctl_splitter::pty::attach_pty;
use radioctl_splitter::session::{Protocol, Splitter, SplitterConfig};
use serialport::SerialPort;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::runtime::Handle;
use tokio::time::{sleep, timeout};

const READ_FREQ: [u8; 6] = [0xFE, 0xFE, 0x94, 0xE0, 0x03, 0xFD];
const OK: [u8; 6] = [0xFE, 0xFE, 0xE0, 0x94, 0xFB, 0xFD];
const NG: [u8; 6] = [0xFE, 0xFE, 0xE0, 0x94, 0xFA, 0xFD];
const PTT_ON: [u8; 8] = [0xFE, 0xFE, 0x94, 0xE0, 0x1C, 0x00, 0x01, 0xFD];
const PTT_OFF: [u8; 8] = [0xFE, 0xFE, 0x94, 0xE0, 0x1C, 0x00, 0x00, 0xFD];

async fn virtual_kx3() -> (RigHandle, VirtualRigControl) {
    let desc = rigfile::parse(include_str!("../../../rigs/elecraft-kx3.toml"))
        .expect("kx3 file")
        .description;
    let radio = VirtualRig::from_description(&desc).expect("virtual rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), radio, Duration::ZERO);
    let engine = ElecraftEngine::new(desc).expect("engine");
    let mut options = RigOptions::default();
    options.poll.enabled = false;
    let rig = spawn(&Handle::current(), engine, stream, options).expect("spawn");
    rig.execute(Op::SetTransceive(true)).await.expect("AI2");
    (rig, control)
}

fn splitter(rig: &RigHandle, protocol: Protocol) -> Splitter {
    Splitter::new(rig.clone(), SplitterConfig::new(protocol))
}

fn civ(echo: bool) -> Protocol {
    Protocol::Civ {
        address: 0x94,
        echo,
    }
}

/// A simulated external program on an in-memory stream.
fn client(splitter: &Splitter) -> DuplexStream {
    let (near, far) = duplex(4096);
    splitter.attach_stream(&Handle::current(), far);
    near
}

async fn read_n(stream: &mut DuplexStream, n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n];
    timeout(Duration::from_secs(3), stream.read_exact(&mut out))
        .await
        .expect("bytes in time")
        .expect("read");
    out
}

async fn nothing_within(stream: &mut DuplexStream, wait: Duration) -> bool {
    let mut byte = [0u8; 1];
    timeout(wait, stream.read(&mut byte)).await.is_err()
}

fn freq_frame(to: u8, cmd: u8, bcd: [u8; 5]) -> Vec<u8> {
    let mut frame = vec![0xFE, 0xFE, to, 0x94, cmd];
    frame.extend(bcd);
    frame.push(0xFD);
    frame
}

const BCD_14060000: [u8; 5] = [0x00, 0x00, 0x06, 0x14, 0x00];
const BCD_7030000: [u8; 5] = [0x00, 0x00, 0x03, 0x07, 0x00];
const BCD_7100000: [u8; 5] = [0x00, 0x00, 0x10, 0x07, 0x00];

async fn wait_for(mut condition: impl FnMut() -> bool) {
    for _ in 0..100 {
        if condition() {
            return;
        }
        sleep(Duration::from_millis(20)).await;
    }
    panic!("condition not met in time");
}

// Tests [@ANCHOR: radioctl_splitter_new]
// Tests [@ANCHOR: radioctl_splitter_config_new]
// Tests [@ANCHOR: radioctl_splitter_attach_stream]
// Tests [@ANCHOR: radioctl_splitter_attach_channels]
// Tests [@ANCHOR: radioctl_splitter_run_client]
// Tests [@ANCHOR: radioctl_splitter_execute]
// Tests [@ANCHOR: radioctl_splitter_read]
// Tests [@ANCHOR: radioctl_splitter_set]
// Tests [@ANCHOR: radioctl_splitter_personality]
// Tests [@ANCHOR: radioctl_splitter_stats]
// Tests [@ANCHOR: radioctl_core_handle_execute_from]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_civ_clients_share_one_rig_one_queue_and_cached_reads() {
    let (rig, control) = virtual_kx3().await;
    let splitter = splitter(&rig, civ(false));
    let mut a = client(&splitter);
    let mut b = client(&splitter);
    a.write_all(&READ_FREQ).await.expect("write");
    assert_eq!(
        read_n(&mut a, 11).await,
        freq_frame(0xE0, 0x03, BCD_14060000)
    );
    let after_first = control.bytes_received();
    b.write_all(&READ_FREQ).await.expect("write");
    assert_eq!(
        read_n(&mut b, 11).await,
        freq_frame(0xE0, 0x03, BCD_14060000)
    );
    assert_eq!(
        control.bytes_received(),
        after_first,
        "the second program's read came from the cache, not the radio"
    );
    assert!(splitter.stats().cache_hits >= 1);
    // A sets the frequency; B sees it, and both are told by the radio's transceive frame.
    let mut set = vec![0xFE, 0xFE, 0x94, 0xE0, 0x05];
    set.extend(BCD_7030000);
    set.push(0xFD);
    a.write_all(&set).await.expect("write");
    assert_eq!(read_n(&mut a, 6).await, OK);
    assert_eq!(
        read_n(&mut a, 11).await,
        freq_frame(0x00, 0x00, BCD_7030000)
    );
    assert_eq!(
        read_n(&mut b, 11).await,
        freq_frame(0x00, 0x00, BCD_7030000)
    );
    // A Kenwood-family set has no reply, so the rig may see its bytes a moment after the client
    // is answered: wait for the state instead of reading it at once.
    wait_for(|| control.state().freq_a == Hz(7_030_000)).await;
    b.write_all(&READ_FREQ).await.expect("write");
    assert_eq!(
        read_n(&mut b, 11).await,
        freq_frame(0xE0, 0x03, BCD_7030000)
    );
    // Mode through B, read by A in the IC-7300's table (CW is 03).
    b.write_all(&[0xFE, 0xFE, 0x94, 0xE0, 0x06, 0x01, 0x01, 0xFD])
        .await
        .expect("write");
    assert_eq!(read_n(&mut b, 6).await, OK);
    wait_for(|| control.state().mode == Mode::Usb).await;
    a.write_all(&[0xFE, 0xFE, 0x94, 0xE0, 0x04, 0xFD])
        .await
        .expect("write");
    assert_eq!(
        read_n(&mut a, 8).await,
        vec![0xFE, 0xFE, 0xE0, 0x94, 0x04, 0x01, 0x01, 0xFD]
    );
    assert_eq!(rig.stats().commands_failed, 0);
    assert!(splitter.stats().clients == 2);
}

// Tests [@ANCHOR: radioctl_splitter_civ_parse]
// Tests [@ANCHOR: radioctl_splitter_civ_reply]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn civ_echo_semantics_follow_the_endpoint_setting() {
    let (rig, _control) = virtual_kx3().await;
    let echoing = splitter(&rig, civ(true));
    let mut with_echo = client(&echoing);
    with_echo.write_all(&READ_FREQ).await.expect("write");
    let heard = read_n(&mut with_echo, 6 + 11).await;
    assert_eq!(heard.get(..6), Some(&READ_FREQ[..]));
    assert_eq!(
        heard.get(6..),
        Some(freq_frame(0xE0, 0x03, BCD_14060000).as_slice())
    );
    let quiet = splitter(&rig, civ(false));
    let mut without = client(&quiet);
    without.write_all(&READ_FREQ).await.expect("write");
    let heard = read_n(&mut without, 11).await;
    assert_eq!(heard, freq_frame(0xE0, 0x03, BCD_14060000));
    assert!(nothing_within(&mut without, Duration::from_millis(150)).await);
}

// Tests [@ANCHOR: radioctl_splitter_civ_unsolicited]
// Tests [@ANCHOR: radioctl_splitter_ts2000_unsolicited]
// Tests [@ANCHOR: radioctl_splitter_session_protocol]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn front_panel_changes_reach_every_client_as_that_clients_unsolicited_frames() {
    let (rig, control) = virtual_kx3().await;
    let ci_v = splitter(&rig, civ(false));
    let cat = splitter(&rig, Protocol::Ts2000);
    let mut icom = client(&ci_v);
    let mut kenwood_off = client(&cat);
    let mut kenwood_on = client(&cat);
    kenwood_on.write_all(b"AI2;").await.expect("write");
    sleep(Duration::from_millis(100)).await;
    control.front_panel(PanelChange::Frequency(Hz(7_100_000)));
    assert_eq!(
        read_n(&mut icom, 11).await,
        freq_frame(0x00, 0x00, BCD_7100000)
    );
    assert_eq!(read_n(&mut kenwood_on, 14).await, b"FA00007100000;");
    assert!(nothing_within(&mut kenwood_off, Duration::from_millis(200)).await);
    control.front_panel(PanelChange::Mode(Mode::Lsb));
    assert_eq!(
        read_n(&mut icom, 8).await,
        vec![0xFE, 0xFE, 0x00, 0x94, 0x01, 0x00, 0x01, 0xFD]
    );
    assert_eq!(read_n(&mut kenwood_on, 4).await, b"MD1;");
}

// Tests [@ANCHOR: radioctl_splitter_key]
// Tests [@ANCHOR: radioctl_splitter_cleanup]
// Tests [@ANCHOR: radioctl_splitter_ptt_owner]
// Tests [@ANCHOR: radioctl_splitter_arbiter_try_key]
// Tests [@ANCHOR: radioctl_splitter_arbiter_release]
// Tests [@ANCHOR: radioctl_splitter_arbiter_clear]
// Tests [@ANCHOR: radioctl_splitter_arbiter_owner]
// Tests [@ANCHOR: radioctl_splitter_session_inner]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_client_owns_the_transmitter_and_its_departure_unkeys_the_rig() {
    let (rig, control) = virtual_kx3().await;
    let splitter = splitter(&rig, civ(false));
    let mut a = client(&splitter);
    let mut b = client(&splitter);
    // The gate is closed: nothing keys, nobody owns anything.
    a.write_all(&PTT_ON).await.expect("write");
    assert_eq!(read_n(&mut a, 6).await, NG);
    assert!(!control.state().ptt);
    assert_eq!(splitter.ptt_owner(), None);
    rig.open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    a.write_all(&PTT_ON).await.expect("write");
    assert_eq!(read_n(&mut a, 6).await, OK);
    wait_for(|| control.state().ptt).await;
    let owner = splitter.ptt_owner().expect("a owns it");
    // B cannot key while A holds it, and the rig stays as A left it.
    b.write_all(&PTT_ON).await.expect("write");
    assert_eq!(read_n(&mut b, 6).await, NG);
    assert_eq!(splitter.stats().ptt_conflicts, 1);
    assert_eq!(splitter.ptt_owner(), Some(owner));
    // CW from B is refused while A transmits.
    b.write_all(&[0xFE, 0xFE, 0x94, 0xE0, 0x17, b'C', b'Q', 0xFD])
        .await
        .expect("write");
    assert_eq!(read_n(&mut b, 6).await, NG);
    assert!(control.state().cw_sent.is_empty());
    // Anyone may unkey.
    b.write_all(&PTT_OFF).await.expect("write");
    assert_eq!(read_n(&mut b, 6).await, OK);
    wait_for(|| !control.state().ptt).await;
    assert_eq!(splitter.ptt_owner(), None);
    // B keys; B vanishing unkeys the rig.
    b.write_all(&PTT_ON).await.expect("write");
    assert_eq!(read_n(&mut b, 6).await, OK);
    wait_for(|| control.state().ptt).await;
    drop(b);
    wait_for(|| !control.state().ptt && splitter.ptt_owner().is_none()).await;
    // A third client reads the transmit state through the cache.
    a.write_all(&[0xFE, 0xFE, 0x94, 0xE0, 0x1C, 0x00, 0xFD])
        .await
        .expect("write");
    let state = read_n(&mut a, 8).await;
    assert_eq!(state, vec![0xFE, 0xFE, 0xE0, 0x94, 0x1C, 0x00, 0x00, 0xFD]);
}

// Tests [@ANCHOR: radioctl_splitter_ts2000_parse]
// Tests [@ANCHOR: radioctl_splitter_ts2000_reply]
// Tests [@ANCHOR: radioctl_splitter_ts2000_classify]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ts2000_client_reads_sets_and_is_refused_what_it_cannot_have() {
    let (rig, control) = virtual_kx3().await;
    let splitter = splitter(&rig, Protocol::Ts2000);
    let mut a = client(&splitter);
    a.write_all(b"FA;MD;ID;").await.expect("write");
    assert_eq!(
        read_n(&mut a, 14 + 4 + 6).await,
        b"FA00014060000;MD3;ID019;"
    );
    a.write_all(b"FA00007074000;MD2;").await.expect("write");
    wait_for(|| control.state().freq_a == Hz(7_074_000) && control.state().mode == Mode::Usb).await;
    a.write_all(b"ZZ;SM0;").await.expect("write");
    assert_eq!(read_n(&mut a, 2 + 8).await, b"?;SM00015;");
    a.write_all(b"TX;").await.expect("write");
    assert_eq!(read_n(&mut a, 2).await, b"?;");
    assert!(!control.state().ptt);
}

// Tests [@ANCHOR: radioctl_splitter_read_status]
// Tests [@ANCHOR: radioctl_splitter_read_frequency]
// Tests [@ANCHOR: radioctl_splitter_ts2000_status_answer]
// Tests [@ANCHOR: radioctl_splitter_session_splitter]
// Tests [@ANCHOR: radioctl_splitter_session_splitter_config]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ts2000_client_reads_the_composite_status_from_the_rigs_state() {
    let (rig, control) = virtual_kx3().await;
    let mut config = SplitterConfig::new(Protocol::Ts2000);
    config.max_age = Duration::from_millis(50);
    let splitter = Splitter::new(rig.clone(), config);
    let mut a = client(&splitter);
    a.write_all(b"FA00007074000;MD2;").await.expect("write");
    wait_for(|| control.state().freq_a == Hz(7_074_000) && control.state().mode == Mode::Usb).await;
    a.write_all(b"IF;").await.expect("write");
    assert_eq!(
        read_n(&mut a, 38).await,
        b"IF000070740000000+0000000000020000000;"
    );
    // The front panel changes the offset, split and the transmit state; the next IF follows.
    control.front_panel(PanelChange::RitOffset(-120));
    control.front_panel(PanelChange::Split(true));
    control.front_panel(PanelChange::Ptt(true));
    wait_for(|| {
        let state = control.state();
        state.rit_offset == -120 && state.split && state.ptt
    })
    .await;
    // Cached values are only as fresh as `max_age` (50 ms here): let the ones read above age out.
    sleep(Duration::from_millis(150)).await;
    a.write_all(b"IF;").await.expect("write");
    let answer = String::from_utf8(read_n(&mut a, 38).await).expect("ascii");
    assert_eq!(answer.get(..13), Some("IF00007074000"));
    assert_eq!(answer.get(17..23), Some("-00120"), "{answer}");
    assert_eq!(answer.get(28..29), Some("1"), "transmit: {answer}");
    assert_eq!(answer.get(29..30), Some("2"), "mode: {answer}");
    assert_eq!(answer.get(32..33), Some("1"), "split: {answer}");
}

// Tests [@ANCHOR: radioctl_splitter_serve_tcp]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tcp_clients_are_clients_too() {
    let (rig, _control) = virtual_kx3().await;
    let splitter = splitter(&rig, Protocol::Ts2000);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let task = splitter.serve_tcp(&Handle::current(), listener);
    let mut first = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let mut second = tokio::net::TcpStream::connect(addr).await.expect("connect");
    for stream in [&mut first, &mut second] {
        stream.write_all(b"FA;").await.expect("write");
        let mut reply = [0u8; 14];
        timeout(Duration::from_secs(3), stream.read_exact(&mut reply))
            .await
            .expect("in time")
            .expect("read");
        assert_eq!(&reply, b"FA00014060000;");
    }
    task.abort();
}

fn external_program(path: &Path) -> serialport::TTYPort {
    let mut port = serialport::new(path.to_string_lossy(), 9600)
        .open_native()
        .expect("open the virtual port as a program would");
    port.set_timeout(Duration::from_millis(100))
        .expect("timeout");
    port
}

fn program_read(port: &mut serialport::TTYPort, want: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buffer = [0u8; 64];
    for _ in 0..40 {
        if out.len() >= want {
            break;
        }
        if let Ok(n) = port.read(&mut buffer) {
            out.extend_from_slice(buffer.get(..n).unwrap_or(&[]));
        }
    }
    out
}

// Tests [@ANCHOR: radioctl_splitter_pty_attach]
// Tests [@ANCHOR: radioctl_splitter_pty_path]
// Tests [@ANCHOR: radioctl_splitter_pty_slave_path]
// Tests [@ANCHOR: radioctl_splitter_pty_drop]
// Tests [@ANCHOR: radioctl_splitter_pty_read_master]
// Tests [@ANCHOR: radioctl_splitter_pty_write_master]
// Tests [@ANCHOR: radioctl_splitter_pty_pty_endpoint]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_programs_on_two_virtual_serial_ports_share_the_radio_and_the_transmitter() {
    let (rig, control) = virtual_kx3().await;
    let splitter = splitter(&rig, civ(false));
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("pty-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let runtime = Handle::current();
    let (wsjtx_port, _a) =
        attach_pty(&splitter, &runtime, Some(dir.join("wsjtx"))).expect("pty one");
    let (fldigi_port, _b) =
        attach_pty(&splitter, &runtime, Some(dir.join("fldigi"))).expect("pty two");
    assert_eq!(wsjtx_port.path(), dir.join("wsjtx"));
    assert!(wsjtx_port.slave_path().starts_with("/dev/"));
    rig.open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    let (wsjtx_path, fldigi_path) = (
        wsjtx_port.path().to_path_buf(),
        fldigi_port.path().to_path_buf(),
    );
    let outcome = tokio::task::spawn_blocking(move || {
        let mut wsjtx = external_program(&wsjtx_path);
        let mut fldigi = external_program(&fldigi_path);
        wsjtx.write_all(&READ_FREQ).expect("write");
        let freq = program_read(&mut wsjtx, 11);
        fldigi.write_all(&READ_FREQ).expect("write");
        let freq_two = program_read(&mut fldigi, 11);
        wsjtx.write_all(&PTT_ON).expect("write");
        let first = program_read(&mut wsjtx, 6);
        fldigi.write_all(&PTT_ON).expect("write");
        let second = program_read(&mut fldigi, 6);
        // The program using the first port goes away (closes it) while it holds the PTT.
        drop(wsjtx);
        (freq, freq_two, first, second)
    })
    .await
    .expect("join");
    assert_eq!(outcome.0, freq_frame(0xE0, 0x03, BCD_14060000));
    assert_eq!(outcome.1, freq_frame(0xE0, 0x03, BCD_14060000));
    assert_eq!(outcome.2, OK.to_vec());
    assert_eq!(outcome.3, NG.to_vec());
    wait_for(|| !control.state().ptt).await;
    assert_eq!(splitter.ptt_owner(), None);
    let link = wsjtx_port.path().to_path_buf();
    drop(wsjtx_port);
    assert!(!link.exists(), "the symlink is removed with the endpoint");
    let _ = std::fs::remove_dir_all(&dir);
}

// Tests [@ANCHOR: radioctl_splitter_client_wait]
// Tests [@ANCHOR: radioctl_splitter_client_abort]
// Tests [@ANCHOR: radioctl_splitter_session_client_handle]
// Tests [@ANCHOR: radioctl_splitter_session_client_input]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_ends_when_its_stream_ends_or_when_aborted() {
    let (rig, _control) = virtual_kx3().await;
    let splitter = splitter(&rig, Protocol::Ts2000);
    let (near, far) = duplex(1024);
    let ended = splitter.attach_stream(&Handle::current(), far);
    drop(near);
    timeout(Duration::from_secs(3), ended.wait())
        .await
        .expect("the client ended with its stream");
    let (mut near, far) = duplex(1024);
    let running = splitter.attach_stream(&Handle::current(), far);
    running.abort();
    timeout(Duration::from_secs(3), running.wait())
        .await
        .expect("the aborted client ended");
    // The abort also ends the stream's reader and writer tasks, so the stream is dropped and the
    // far end sees it close instead of a reader task living on with the stream's read half.
    let mut byte = [0u8; 1];
    let closed = timeout(Duration::from_secs(3), near.read(&mut byte))
        .await
        .expect("the aborted client's stream was closed, not leaked to its reader task")
        .expect("read");
    assert_eq!(closed, 0);
}

// Tests [@ANCHOR: radioctl_splitter_serve_tcp]
// Tests [@ANCHOR: radioctl_splitter_config_new]
// Tests [@ANCHOR: radioctl_splitter_stats]
// Tests [@ANCHOR: radioctl_splitter_session_counters]
// Tests [@ANCHOR: radioctl_splitter_session_splitter_stats]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tcp_connections_past_the_client_limit_are_closed_and_a_freed_slot_is_reused() {
    let (rig, _control) = virtual_kx3().await;
    let config = SplitterConfig {
        max_clients: 2,
        ..SplitterConfig::new(Protocol::Ts2000)
    };
    let splitter = Splitter::new(rig, config);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let task = splitter.serve_tcp(&Handle::current(), listener);
    let mut first = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let mut second = tokio::net::TcpStream::connect(addr).await.expect("connect");
    for stream in [&mut first, &mut second] {
        stream.write_all(b"FA;").await.expect("write");
        let mut reply = [0u8; 14];
        timeout(Duration::from_secs(3), stream.read_exact(&mut reply))
            .await
            .expect("in time")
            .expect("read");
    }
    let mut third = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let mut byte = [0u8; 1];
    let closed = timeout(Duration::from_secs(3), third.read(&mut byte))
        .await
        .expect("the third connection was closed, not left hanging")
        .expect("read");
    assert_eq!(closed, 0, "closed before a byte was served");
    assert_eq!(splitter.stats().connections_refused, 1);
    // A client leaving frees its slot (after its tasks have noticed, so try for a while).
    drop(first);
    let started = std::time::Instant::now();
    let reply = loop {
        let mut fourth = tokio::net::TcpStream::connect(addr).await.expect("connect");
        fourth.write_all(b"FA;").await.expect("write");
        let mut reply = [0u8; 14];
        match timeout(Duration::from_secs(3), fourth.read_exact(&mut reply)).await {
            Ok(Ok(_)) => break reply,
            _ if started.elapsed() < Duration::from_secs(5) => {
                sleep(Duration::from_millis(50)).await;
            }
            other => panic!("the freed slot was never reused: {other:?}"),
        }
    };
    assert_eq!(&reply, b"FA00014060000;");
    task.abort();
}

// Tests [@ANCHOR: radioctl_splitter_attach_stream]
// Tests [@ANCHOR: radioctl_splitter_cleanup]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_client_is_disconnected_after_the_idle_timeout_and_gives_up_the_transmitter() {
    let (rig, control) = virtual_kx3().await;
    let config = SplitterConfig {
        idle_timeout: Duration::from_millis(300),
        ..SplitterConfig::new(Protocol::Ts2000)
    };
    let splitter = Splitter::new(rig.clone(), config);
    rig.open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    let (mut near, far) = duplex(1024);
    let handle = splitter.attach_stream(&Handle::current(), far);
    near.write_all(b"TX;").await.expect("write");
    wait_for(|| control.state().ptt).await;
    assert_eq!(splitter.ptt_owner(), Some(handle.id));
    // The client goes silent, holding the transmitter: the idle timeout disconnects it, which
    // gives up the transmitter and unkeys the rig.
    timeout(Duration::from_secs(3), handle.wait())
        .await
        .expect("the silent client was disconnected");
    wait_for(|| !control.state().ptt && splitter.ptt_owner().is_none()).await;
    assert_eq!(splitter.stats().idle_disconnects, 1);
    let mut byte = [0u8; 1];
    let closed = timeout(Duration::from_secs(3), near.read(&mut byte))
        .await
        .expect("closed")
        .expect("read");
    assert_eq!(closed, 0);
}

// Tests [@ANCHOR: radioctl_splitter_send_cw]
// Tests [@ANCHOR: radioctl_splitter_cleanup]
// Tests [@ANCHOR: radioctl_splitter_execute]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_morse_sender_owns_the_transmitter_and_its_departure_unkeys_the_rig() {
    let (rig, control) = virtual_kx3().await;
    let splitter = splitter(&rig, civ(false));
    let mut a = client(&splitter);
    let mut b = client(&splitter);
    rig.open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    a.write_all(&[0xFE, 0xFE, 0x94, 0xE0, 0x17, b'C', b'Q', 0xFD])
        .await
        .expect("write");
    assert_eq!(read_n(&mut a, 6).await, OK);
    wait_for(|| !control.state().cw_sent.is_empty()).await;
    // The rig is on the air while the message plays (the virtual rig does not model that).
    control.front_panel(PanelChange::Ptt(true));
    let owner = splitter
        .ptt_owner()
        .expect("Morse puts RF on the air, so the sender holds the transmitter");
    b.write_all(&PTT_ON).await.expect("write");
    assert_eq!(read_n(&mut b, 6).await, NG, "nobody else may key meanwhile");
    assert_eq!(splitter.ptt_owner(), Some(owner));
    // B, who owns nothing, may stop the Morse: a stop path has no owner check. The owner keeps
    // the transmitter (it may still be keyed) and the gate is not consulted.
    rig.close_transmit_gate();
    b.write_all(&[0xFE, 0xFE, 0x94, 0xE0, 0x17, 0xFF, 0xFD])
        .await
        .expect("write");
    assert_eq!(read_n(&mut b, 6).await, OK, "anybody may stop Morse");
    wait_for(|| control.state().cw_stops == 1).await;
    assert!(control.state().cw_sent.is_empty());
    assert_eq!(splitter.ptt_owner(), Some(owner));
    rig.open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    let before = control.bytes_received();
    drop(a);
    wait_for(|| splitter.ptt_owner().is_none() && control.bytes_received() > before).await;
    assert!(!control.state().ptt);
}

// Tests [@ANCHOR: radioctl_splitter_send_cw]
// Tests [@ANCHOR: radioctl_splitter_release_when_off_air]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_morse_sender_gives_the_transmitter_up_when_the_message_ends() {
    let (rig, control) = virtual_kx3().await;
    let splitter = splitter(&rig, civ(false));
    let mut a = client(&splitter);
    let mut b = client(&splitter);
    rig.open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    control.front_panel(PanelChange::Ptt(true));
    a.write_all(&[0xFE, 0xFE, 0x94, 0xE0, 0x17, b'C', b'Q', 0xFD])
        .await
        .expect("write");
    assert_eq!(read_n(&mut a, 6).await, OK);
    wait_for(|| splitter.ptt_owner().is_some()).await;
    b.write_all(&PTT_ON).await.expect("write");
    assert_eq!(
        read_n(&mut b, 6).await,
        NG,
        "refused while the message plays"
    );
    // The message ends: the rig stops transmitting, and A is still connected.
    control.front_panel(PanelChange::Ptt(false));
    wait_for(|| splitter.ptt_owner().is_none()).await;
    b.write_all(&PTT_ON).await.expect("write");
    assert_eq!(read_n(&mut b, 6).await, OK, "free once the message ended");
}

// Tests [@ANCHOR: radioctl_splitter_keyed_split_frequency]
// Nothing is keyed on hardware: the rig is virtual, the transmit gate is closed, and the "key"
// is the virtual rig's front-panel PTT.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plain_frequency_read_reports_the_transmit_frequency_while_keyed_in_split() {
    let (rig, control) = virtual_kx3().await;
    rig.set_frequency(Vfo::B, Hz(7_100_000)).await.expect("b");
    rig.execute(Op::SetSplit(true)).await.expect("split");
    let ts2000 = splitter(&rig, Protocol::Ts2000);
    let mut a = client(&ts2000);
    let mut civ_client = client(&splitter(&rig, civ(false)));

    // Not keyed: the receive frequency, as before.
    a.write_all(b"FA;").await.expect("write");
    assert_eq!(read_n(&mut a, 14).await, b"FA00014060000;");

    control.front_panel(PanelChange::Ptt(true));
    assert!(rig.ptt(Freshness::Fresh).await.expect("ptt").value);
    assert!(rig.transmit_permit().is_none(), "the gate stayed closed");
    // Keyed in split: a plain read says where the rig transmits; naming VFO B says the same,
    // and the receive VFO is still readable through the rig handle.
    a.write_all(b"FA;FB;").await.expect("write");
    assert_eq!(read_n(&mut a, 28).await, b"FA00007100000;FB00007100000;");
    civ_client.write_all(&READ_FREQ).await.expect("write");
    assert_eq!(
        read_n(&mut civ_client, 11).await,
        freq_frame(0xE0, 0x03, BCD_7100000)
            .iter()
            .enumerate()
            .map(|(i, b)| if i == 3 { 0x94 } else { *b })
            .collect::<Vec<u8>>()
    );
    assert_eq!(
        rig.rx_frequency(Freshness::Cached).await.expect("rx"),
        Hz(14_060_000)
    );

    // With the switch off, the plain read is the receive frequency while keyed.
    let mut config = SplitterConfig::new(Protocol::Ts2000);
    config.report_tx_frequency_while_keyed = false;
    let off = Splitter::new(rig.clone(), config);
    let mut b = client(&off);
    b.write_all(b"FA;").await.expect("write");
    assert_eq!(read_n(&mut b, 14).await, b"FA00014060000;");
}

// Tests [@ANCHOR: radioctl_splitter_send_cw]
// Tests [@ANCHOR: radioctl_splitter_key]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_morse_the_rig_refuses_gives_back_the_claim_it_just_made() {
    let (rig, control) = virtual_kx3().await;
    let splitter = splitter(&rig, civ(false));
    let mut a = client(&splitter);
    let mut b = client(&splitter);
    // The gate is closed: the message is refused, and A must not be left owning the transmitter.
    a.write_all(&[0xFE, 0xFE, 0x94, 0xE0, 0x17, b'C', b'Q', 0xFD])
        .await
        .expect("write");
    assert_eq!(read_n(&mut a, 6).await, NG);
    assert_eq!(splitter.ptt_owner(), None, "a refused Morse claims nothing");
    assert!(control.state().cw_sent.is_empty());
    // Once the gate opens, B keys at once and unkeys; the virtual rig ends unkeyed.
    rig.open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    b.write_all(&PTT_ON).await.expect("write");
    assert_eq!(read_n(&mut b, 6).await, OK);
    wait_for(|| control.state().ptt).await;
    b.write_all(&PTT_OFF).await.expect("write");
    assert_eq!(read_n(&mut b, 6).await, OK);
    wait_for(|| !control.state().ptt && splitter.ptt_owner().is_none()).await;
}
