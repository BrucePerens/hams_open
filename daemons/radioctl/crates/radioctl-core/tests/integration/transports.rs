// SPDX-License-Identifier: AGPL-3.0-or-later
//! The real transports against pseudo-terminal pairs and loopback sockets: serial bytes in both
//! directions, a virtual KX3 behind a pty driven by the rig actor, hot-plug reconnect with
//! backoff, bounded failures, line keying behind the transmit gate, and TCP. No radio, no
//! transmitter: the keying tests use a recording set of lines.
#![allow(clippy::expect_used, clippy::panic)]
#![cfg(unix)]

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use radioctl_core::backoff::Backoff;
use radioctl_core::description::RigDescription;
use radioctl_core::error::{ErrorKind, RigError};
use radioctl_core::keyer::{ControlLine, ControlLines, KeyLine, LineKeyer};
use radioctl_core::rig::{spawn, Freshness, RigOptions, TransmitPermit};
use radioctl_core::rigfile;
use radioctl_core::serial::{
    open_serial, resolve, Flow, LineControl, LinkStatus, PortTarget, SerialConfig,
};

use radioctl_core::tcp::{connect_tcp, TcpConfig};
use radioctl_core::units::{Hz, Vfo};
use radioctl_core::usb::{list_ports, list_sysfs, PortInfo, UsbMatcher};
use radioctl_protocols::elecraft::ElecraftEngine;
use radioctl_protocols::virtual_rig::VirtualRig;
use serialport::{SerialPort, TTYPort};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::runtime::Handle;
use tokio::time::{sleep, timeout};

fn kx3() -> RigDescription {
    rigfile::parse(include_str!("../../../../rigs/elecraft-kx3.toml"))
        .expect("kx3 file")
        .description
}

/// A pty pair: the master plays the radio side, the slave path is what a rig would be on.
///
/// A copy of the master is kept open until the process ends, so the kernel never hands this pty
/// number to another test while this test's supervisor thread may still hold the old slave
/// (that gave "Device or resource busy" on the next test's open). A test that must hang the
/// port up uses `pty_unpluggable`.
fn pty() -> (TTYPort, PathBuf) {
    static PARKED: std::sync::Mutex<Vec<TTYPort>> = std::sync::Mutex::new(Vec::new());
    let (master, path) = pty_unpluggable();
    let copy = master.try_clone_native().expect("clone master");
    PARKED.lock().expect("parked").push(copy);
    (master, path)
}

/// Like `pty`, but dropping the master really closes it: the slave hangs up.
fn pty_unpluggable() -> (TTYPort, PathBuf) {
    let (master, slave) = TTYPort::pair().expect("pty pair");
    let path = PathBuf::from(slave.name().expect("slave name"));
    drop(slave);
    (master, path)
}

fn fast_config(path: &Path) -> SerialConfig {
    let mut config = SerialConfig::new(PortTarget::Path(path.to_path_buf()), 38400);
    config.lines = LineControl::Unmanaged;
    config.backoff = Backoff {
        initial: Duration::from_millis(20),
        max: Duration::from_millis(80),
        factor: 2,
    };
    config
}

/// Reads from the master until `want` bytes arrived or two seconds passed.
fn master_read(master: &mut TTYPort, want: usize) -> Vec<u8> {
    master
        .set_timeout(Duration::from_millis(100))
        .expect("timeout");
    let mut out = Vec::new();
    let mut buffer = [0u8; 64];
    for _ in 0..20 {
        if out.len() >= want {
            break;
        }
        if let Ok(n) = master.read(&mut buffer) {
            out.extend_from_slice(buffer.get(..n).unwrap_or(&[]));
        }
    }
    out
}

async fn read_exactly(link: &mut tokio::io::DuplexStream, want: usize) -> Vec<u8> {
    let mut out = vec![0u8; want];
    timeout(Duration::from_secs(3), link.read_exact(&mut out))
        .await
        .expect("bytes arrive in time")
        .expect("read");
    out
}

// Tests [@ANCHOR: radioctl_core_serial_open]
// Tests [@ANCHOR: radioctl_core_serial_open_port]
// Tests [@ANCHOR: radioctl_core_serial_resolve]
// Tests [@ANCHOR: radioctl_core_serial_config_new]
// Tests [@ANCHOR: radioctl_core_serial_supervisor_run]
// Tests [@ANCHOR: radioctl_core_serial_session]
// Tests [@ANCHOR: radioctl_core_serial_read_loop]
// Tests [@ANCHOR: radioctl_core_serial_write_fully]
// Tests [@ANCHOR: radioctl_core_serial_link_status]
// Tests [@ANCHOR: radioctl_core_serial_link_stats]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bytes_flow_both_ways_over_a_pty() {
    let (mut master, path) = pty();
    let mut link = open_serial(&Handle::current(), fast_config(&path))
        .await
        .expect("open");
    assert!(matches!(
        link.status(),
        LinkStatus::Connected { generation: 1, .. }
    ));
    master.write_all(b"FA00014060000;").expect("master write");
    assert_eq!(
        read_exactly(&mut link.transport, 14).await,
        b"FA00014060000;"
    );
    link.transport.write_all(b"FA;").await.expect("write");
    let heard = tokio::task::spawn_blocking(move || master_read(&mut master, 3))
        .await
        .expect("join");
    assert_eq!(heard, b"FA;");
    let stats = link.stats();
    assert_eq!((stats.bytes_in, stats.bytes_out), (14, 3));
    assert_eq!(
        resolve(&PortTarget::Path(path.clone())).expect("path"),
        path
    );
}

// Tests [@ANCHOR: radioctl_core_serial_open]
// Tests [@ANCHOR: radioctl_core_rig_spawn]
// Tests [@ANCHOR: radioctl_core_rig_actor]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rig_actor_reads_a_virtual_kx3_through_a_pty() {
    let (mut master, path) = pty();
    let desc = kx3();
    let mut radio = VirtualRig::from_description(&desc).expect("virtual rig");
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done_in_thread = Arc::clone(&done);
    let radio_thread = std::thread::spawn(move || {
        master
            .set_timeout(Duration::from_millis(50))
            .expect("timeout");
        let mut buffer = [0u8; 128];
        let started = std::time::Instant::now();
        while !done_in_thread.load(std::sync::atomic::Ordering::Acquire)
            && started.elapsed() < Duration::from_secs(8)
        {
            if let Ok(n) = master.read(&mut buffer) {
                let reply = radio.feed(buffer.get(..n).unwrap_or(&[]), started.elapsed());
                if !reply.is_empty() {
                    master.write_all(&reply).expect("reply");
                }
            }
        }
    });
    let link = open_serial(&Handle::current(), fast_config(&path))
        .await
        .expect("open");
    let mut options = RigOptions::default();
    options.poll.enabled = false;
    let engine = ElecraftEngine::new(desc).expect("engine");
    let rig = spawn(&Handle::current(), engine, link.transport, options).expect("spawn");
    let read = rig.frequency(Vfo::A, Freshness::Fresh).await.expect("read");
    assert_eq!(read.value, Hz(14_060_000));
    rig.set_frequency(Vfo::A, Hz(7_030_000)).await.expect("set");
    let back = rig.frequency(Vfo::A, Freshness::Fresh).await.expect("read");
    assert_eq!(back.value, Hz(7_030_000));
    assert_eq!(rig.stats().commands_failed, 0);
    drop(rig);
    done.store(true, std::sync::atomic::Ordering::Release);
    radio_thread.join().expect("radio thread");
}

// Tests [@ANCHOR: radioctl_core_serial_open]
// Tests [@ANCHOR: radioctl_core_serial_sleep_dropping]
// Tests [@ANCHOR: radioctl_core_serial_link_watch]
// Tests [@ANCHOR: radioctl_core_backoff_delay]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_vanished_port_is_reopened_with_backoff_and_bytes_in_between_are_dropped() {
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("hotplug-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let link_path = dir.join("rig");
    let relink = |target: &Path| {
        let _ = std::fs::remove_file(&link_path);
        std::os::unix::fs::symlink(target, &link_path).expect("symlink");
    };
    let (first_master, first_path) = pty_unpluggable();
    relink(&first_path);
    let mut link = open_serial(&Handle::current(), fast_config(&link_path))
        .await
        .expect("open");
    let mut watch = link.watch();
    // Unplug: the node disappears and the master goes away, the slave hangs up, the supervisor
    // starts retrying. The symlink goes first: a retry must never reach the old pty number, which
    // the kernel hands to another test's pty as soon as the master is closed.
    let _ = std::fs::remove_file(&link_path);
    drop(first_master);
    timeout(Duration::from_secs(3), async {
        loop {
            if matches!(*watch.borrow_and_update(), LinkStatus::Reconnecting { .. }) {
                break;
            }
            watch.changed().await.expect("status");
        }
    })
    .await
    .expect("noticed the unplug");
    link.transport
        .write_all(b"lost;")
        .await
        .expect("write while down");
    sleep(Duration::from_millis(100)).await;
    assert!(link.stats().bytes_dropped >= 5, "{:?}", link.stats());
    // Plug in again, at a different device node.
    let (mut second_master, second_path) = pty();
    relink(&second_path);
    timeout(Duration::from_secs(5), async {
        loop {
            if matches!(
                *watch.borrow_and_update(),
                LinkStatus::Connected { generation: 2, .. }
            ) {
                break;
            }
            watch.changed().await.expect("status");
        }
    })
    .await
    .expect("reconnected");
    assert_eq!(link.stats().reconnects, 1);
    second_master.write_all(b"MD3;").expect("master write");
    assert_eq!(read_exactly(&mut link.transport, 4).await, b"MD3;");
    link.transport.write_all(b"MD;").await.expect("write");
    let heard = tokio::task::spawn_blocking(move || master_read(&mut second_master, 3))
        .await
        .expect("join");
    assert_eq!(heard, b"MD;");
    drop(link.transport);
    timeout(Duration::from_secs(3), async {
        while !matches!(*watch.borrow_and_update(), LinkStatus::Closed) {
            watch.changed().await.expect("status");
        }
    })
    .await
    .expect("closed after the stream was dropped");
    let _ = std::fs::remove_dir_all(&dir);
}

// Tests [@ANCHOR: radioctl_core_serial_open]
// Tests [@ANCHOR: radioctl_core_serial_resolve]
// Tests [@ANCHOR: radioctl_core_serial_supervisor_run]
// Tests [@ANCHOR: radioctl_core_serial_link_watch]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replug_at_another_device_path_is_not_found_by_a_path_target_until_the_path_is_back() {
    // A real USB unplug can renumber `/dev/ttyUSB0` to `/dev/ttyUSB1`. A `path =` target names
    // one node, so the supervisor keeps retrying that node and never opens the new one (a
    // `usb = { vid, pid }` target looks the device up again each time). Here the node is a
    // symlink: the radio comes back at a different pty under another name.
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("renumber-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let link_path = dir.join("ttyUSB0");
    let renumbered = dir.join("ttyUSB1");
    let (first_master, first_path) = pty_unpluggable();
    std::os::unix::fs::symlink(&first_path, &link_path).expect("symlink");
    let link = open_serial(&Handle::current(), fast_config(&link_path))
        .await
        .expect("open");
    let mut watch = link.watch();
    // Remove the node before the master goes: the old pty number is reused by other tests.
    std::fs::remove_file(&link_path).expect("unplug");
    drop(first_master);
    let (mut second_master, second_path) = pty();
    std::os::unix::fs::symlink(&second_path, &renumbered).expect("symlink");
    timeout(Duration::from_secs(3), async {
        while !matches!(*watch.borrow_and_update(), LinkStatus::Reconnecting { .. }) {
            watch.changed().await.expect("status");
        }
    })
    .await
    .expect("noticed the unplug");
    // Several retry periods pass (the test config retries every few milliseconds): still down.
    sleep(Duration::from_millis(500)).await;
    assert!(
        matches!(*watch.borrow(), LinkStatus::Reconnecting { .. }),
        "the renumbered node must not be opened by a path target: {:?}",
        *watch.borrow()
    );
    assert_eq!(link.stats().reconnects, 0, "{:?}", link.stats());
    // The radio answers at the new node, but nobody is listening there.
    let _ = second_master.write_all(b"MD3;");
    // Putting the path back (the device node is at the old name again) reconnects.
    std::os::unix::fs::symlink(&second_path, &link_path).expect("symlink");
    timeout(Duration::from_secs(5), async {
        while !matches!(
            *watch.borrow_and_update(),
            LinkStatus::Connected { generation: 2, .. }
        ) {
            watch.changed().await.expect("status");
        }
    })
    .await
    .expect("reconnected once the path exists again");
    let _ = std::fs::remove_dir_all(&dir);
}

// Tests [@ANCHOR: radioctl_core_serial_open_port]
// Tests [@ANCHOR: radioctl_core_serial_control_set_line]
// Tests [@ANCHOR: radioctl_core_serial_control_set_control]
// Tests [@ANCHOR: radioctl_core_serial_line_control]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_port_without_modem_lines_cannot_be_opened_as_managed_and_is_honest_when_unmanaged() {
    let (_master, path) = pty();
    let mut managed = fast_config(&path);
    managed.lines = LineControl::Managed;
    let error = open_serial(&Handle::current(), managed)
        .await
        .err()
        .expect("a pty has no DTR");
    assert_eq!(error.kind, ErrorKind::LinkDown);
    assert!(error.detail.contains("DTR"), "{}", error.detail);
    let link = open_serial(&Handle::current(), fast_config(&path))
        .await
        .expect("unmanaged");
    let refused = link
        .control
        .set_line(KeyLine::Rts, true)
        .expect_err("no lines");
    assert_eq!(refused.kind, ErrorKind::Unsupported);
    for line in [ControlLine::Rts, ControlLine::Dtr, ControlLine::Break] {
        let refused = link
            .control
            .set_control(line, true)
            .expect_err("no lines to drive as data either");
        assert_eq!(refused.kind, ErrorKind::Unsupported);
    }
}

// Tests [@ANCHOR: radioctl_core_serial_open]
// Tests [@ANCHOR: radioctl_core_serial_resolve]
// Tests [@ANCHOR: radioctl_core_usb_select_port]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opening_what_is_not_there_fails_after_the_stated_attempts_with_a_typed_error() {
    let mut config = fast_config(Path::new("/dev/does-not-exist-radioctl"));
    config.first_open_attempts = 3;
    let started = std::time::Instant::now();
    let error = open_serial(&Handle::current(), config)
        .await
        .err()
        .expect("must fail");
    assert_eq!(error.kind, ErrorKind::LinkDown);
    assert!(started.elapsed() >= Duration::from_millis(60));
    let usb = SerialConfig::new(
        PortTarget::Usb(UsbMatcher {
            vid: 0xFFFF,
            pid: 0xFFFF,
            serial: None,
        }),
        9600,
    );
    let error = open_serial(&Handle::current(), usb)
        .await
        .err()
        .expect("must fail");
    assert_eq!(error.kind, ErrorKind::LinkDown);
    assert!(error.detail.contains("ffff:ffff"), "{}", error.detail);
}

#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<(KeyLine, bool)>>>);

impl ControlLines for Lines {
    fn set_line(&self, line: KeyLine, asserted: bool) -> Result<(), RigError> {
        self.0.lock().expect("lock").push((line, asserted));
        Ok(())
    }
}

// Tests [@ANCHOR: radioctl_core_keyer_new]
// Tests [@ANCHOR: radioctl_core_keyer_key]
// Tests [@ANCHOR: radioctl_core_keyer_release]
// Tests [@ANCHOR: radioctl_core_serial_control_set_line]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn line_keying_needs_the_open_gate_but_release_never_does() {
    let desc = kx3();
    let radio = VirtualRig::from_description(&desc).expect("virtual rig");
    let (stream, _control) =
        radioctl_protocols::io::spawn_virtual_rig(&Handle::current(), radio, Duration::ZERO);
    let engine = ElecraftEngine::new(desc).expect("engine");
    let rig = spawn(&Handle::current(), engine, stream, RigOptions::default()).expect("spawn");
    let lines = Lines::default();
    let keyer = LineKeyer::new(lines.clone(), KeyLine::Rts, true).expect("keyer");
    let error = keyer.key(&rig).expect_err("gate is closed");
    assert_eq!(error.kind, ErrorKind::TransmitGateClosed);
    assert_eq!(*lines.0.lock().expect("lock"), vec![(KeyLine::Rts, false)]);
    keyer.release().expect("release works with the gate closed");
    rig.open_transmit_gate(TransmitPermit::new("test: recording lines, no radio"));
    keyer.key(&rig).expect("gate open");
    rig.close_transmit_gate();
    keyer.release().expect("release");
    assert_eq!(
        *lines.0.lock().expect("lock"),
        vec![
            (KeyLine::Rts, false),
            (KeyLine::Rts, false),
            (KeyLine::Rts, true),
            (KeyLine::Rts, false)
        ]
    );
    // A real link without an open port reports it instead of pretending.
    let mut config = fast_config(Path::new("/dev/does-not-exist-radioctl"));
    config.first_open_attempts = 1;
    assert!(open_serial(&Handle::current(), config).await.is_err());
}

// Tests [@ANCHOR: radioctl_core_tcp_connect]
// Tests [@ANCHOR: radioctl_core_tcp_tcp_config]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tcp_connects_moves_bytes_and_fails_in_bounded_time() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buffer = [0u8; 16];
        let n = socket.read(&mut buffer).await.expect("read");
        socket
            .write_all(buffer.get(..n).unwrap_or(&[]))
            .await
            .expect("echo");
    });
    let config = TcpConfig::default();
    let mut stream = connect_tcp(addr, &config).await.expect("connect");
    stream.write_all(b"ID;").await.expect("write");
    let mut echoed = [0u8; 3];
    stream.read_exact(&mut echoed).await.expect("read");
    assert_eq!(&echoed, b"ID;");
    // A port nobody listens on: the closed listener's address.
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let dead = closed.local_addr().expect("addr");
    drop(closed);
    let quick = TcpConfig {
        connect_timeout: Duration::from_millis(200),
        attempts: 2,
        backoff: Backoff {
            initial: Duration::from_millis(20),
            max: Duration::from_millis(20),
            factor: 2,
        },
    };
    let error = connect_tcp(dead, &quick).await.expect_err("refused");
    assert_eq!(error.kind, ErrorKind::LinkDown);
    assert!(error.detail.contains("2 attempts"), "{}", error.detail);
}

// Tests [@ANCHOR: radioctl_core_usb_list_sysfs]
// Tests [@ANCHOR: radioctl_core_usb_read_trimmed]
// Tests [@ANCHOR: radioctl_core_usb_list_ports]
// Tests [@ANCHOR: radioctl_core_usb_port_info]
#[test]
fn sysfs_lists_usb_ports_and_skips_the_rest() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sysfs-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let usb = root.join("sys/devices/pci0/usb1/1-2");
    let interface = usb.join("1-2:1.0");
    let tty = interface.join("ttyUSB0");
    fs::create_dir_all(&tty).expect("tree");
    for (file, value) in [
        ("idVendor", "0403\n"),
        ("idProduct", "6001\n"),
        ("serial", "A50285BI\n"),
        ("product", "FT232R USB UART\n"),
    ] {
        fs::write(usb.join(file), value).expect("attribute");
    }
    let class = root.join("sys/class/tty");
    fs::create_dir_all(class.join("ttyUSB0")).expect("class");
    std::os::unix::fs::symlink(&interface, class.join("ttyUSB0/device")).expect("link");
    fs::create_dir_all(class.join("tty1")).expect("console");
    fs::create_dir_all(class.join("ttyACM3")).expect("acm without a device link");
    let ports = list_sysfs(&root.join("sys"), Path::new("/dev"));
    assert_eq!(
        ports,
        vec![PortInfo {
            path: PathBuf::from("/dev/ttyUSB0"),
            vid: Some(0x0403),
            pid: Some(0x6001),
            serial: Some("A50285BI".into()),
            product: Some("FT232R USB UART".into()),
            cdc_acm: false,
        }]
    );
    assert!(list_sysfs(&root.join("missing"), Path::new("/dev")).is_empty());
    let _ = fs::remove_dir_all(&root);
    // The real machine: whatever it has, listing must not panic.
    let _ = list_ports();
}

// Tests [@ANCHOR: radioctl_core_serial_link_into_parts]
// Tests [@ANCHOR: radioctl_core_serial_monitor_status]
// Tests [@ANCHOR: radioctl_core_serial_monitor_watch]
// Tests [@ANCHOR: radioctl_core_serial_monitor_stats]
// Tests [@ANCHOR: radioctl_core_serial_session_end]
// Tests [@ANCHOR: radioctl_core_serial_supervisor]
// Tests [@ANCHOR: radioctl_core_serial_command]
// Tests [@ANCHOR: radioctl_core_serial_serial_monitor]
// Tests [@ANCHOR: radioctl_core_serial_serial_link]
// Tests [@ANCHOR: radioctl_core_serial_shared_port]
// Tests [@ANCHOR: radioctl_core_serial_serial_stats]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_split_link_keeps_status_and_counters_on_the_monitor() {
    let (mut master, path) = pty();
    let link = open_serial(&Handle::current(), fast_config(&path))
        .await
        .expect("open");
    let (mut transport, monitor) = link.into_parts();
    assert!(matches!(
        monitor.status(),
        LinkStatus::Connected { generation: 1, .. }
    ));
    assert!(matches!(
        monitor.watch().borrow().clone(),
        LinkStatus::Connected { generation: 1, .. }
    ));
    master.write_all(b"FA;").expect("master write");
    assert_eq!(read_exactly(&mut transport, 3).await, b"FA;");
    // The monitor sees the traffic of the stream it was split from.
    assert_eq!(monitor.stats().bytes_in, 3);
    // Dropping the monitor does not close the port: the stream still carries bytes.
    drop(monitor);
    master.write_all(b"MD;").expect("master write");
    assert_eq!(read_exactly(&mut transport, 3).await, b"MD;");
}

// Tests [@ANCHOR: radioctl_core_serial_config_with_description]
// Tests [@ANCHOR: radioctl_core_serial_open_port]
// Tests [@ANCHOR: radioctl_core_rigfile_parse]
// Tests [@ANCHOR: radioctl_core_engine_line_step]
// Tests [@ANCHOR: radioctl_core_serial_stop_bits]
// Tests [@ANCHOR: radioctl_core_serial_parity]
// Tests [@ANCHOR: radioctl_core_serial_data_bits]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_vendor_descriptions_seven_even_two_line_reaches_the_port() {
    // The RFT EKD-500 states 7 data bits, even parity, 2 stop bits and RTS/CTS flow control in its
    // `[vendor]` section; a bad parity letter is refused at load.
    let text = include_str!("../../../../rigs/rft-ekd-500.toml");
    let description = rigfile::parse(text).expect("file").description;
    let (master, path) = pty();
    let config = fast_config(&path).with_description_line(&description);
    // A pty keeps eight data bits whatever the open asks for, so the 7-bit value and the parity
    // are checked on the configuration and the settings a pty honours on the port.
    assert_eq!(config.data_bits, radioctl_core::serial::DataBits::Seven);
    assert_eq!(config.parity, radioctl_core::serial::Parity::Even);
    let link = open_serial(&Handle::current(), config).await.expect("open");
    assert_eq!(master.stop_bits().expect("stop"), serialport::StopBits::Two);
    assert_eq!(
        master.flow_control().expect("flow"),
        serialport::FlowControl::Hardware
    );
    drop(link);
    for (from, to) in [
        ("parity = \"E\"", "parity = \"X\""),
        ("data_bits = 7", "data_bits = 9"),
        ("stop_bits = 2", "stop_bits = 3"),
        ("flow = \"rtscts\"", "flow = \"dtr\""),
    ] {
        assert!(text.contains(from), "{from}");
        assert!(rigfile::parse(&text.replace(from, to)).is_err(), "{to}");
    }
}

// Tests [@ANCHOR: radioctl_core_serial_config_with_description]
// Tests [@ANCHOR: radioctl_core_serial_open_port]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_descriptions_line_settings_reach_the_port() {
    // A receiver description (AR8000: 8 data bits, no parity, two stop bits, XON/XOFF) must be what
    // the port is opened with; a Yaesu legacy description carries only its stop bits; an
    // Elecraft one states none and keeps 8N1.
    let cases = [
        (
            include_str!("../../../../rigs/aor-ar8000.toml"),
            serialport::StopBits::Two,
            serialport::FlowControl::Software,
        ),
        (
            include_str!("../../../../rigs/yaesu-ft-817.toml"),
            serialport::StopBits::Two,
            serialport::FlowControl::None,
        ),
        (
            include_str!("../../../../rigs/elecraft-kx3.toml"),
            serialport::StopBits::One,
            serialport::FlowControl::None,
        ),
    ];
    for (text, stop, flow) in cases {
        let description = rigfile::parse(text).expect("file").description;
        let (master, path) = pty();
        let config = fast_config(&path).with_description_line(&description);
        let link = open_serial(&Handle::current(), config).await.expect("open");
        // A pty's termios is shared by both ends, so the master reports what the open set.
        assert_eq!(master.stop_bits().expect("stop bits"), stop, "{text:.60}");
        assert_eq!(master.flow_control().expect("flow"), flow, "{text:.60}");
        assert_eq!(
            master.data_bits().expect("data bits"),
            serialport::DataBits::Eight
        );
        assert_eq!(master.parity().expect("parity"), serialport::Parity::None);
        drop(link);
    }
}

// Tests [@ANCHOR: radioctl_core_serial_control_check_rts_free]
// Tests [@ANCHOR: radioctl_core_keyer_new]
// Tests [@ANCHOR: radioctl_core_serial_serial_control]
// Tests [@ANCHOR: radioctl_core_serial_flow]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rts_cannot_key_or_carry_data_on_a_port_whose_rts_is_flow_control() {
    let (_master, path) = pty();
    let mut config = fast_config(&path);
    config.flow = Flow::Hardware;
    let link = open_serial(&Handle::current(), config)
        .await
        .expect("a pty opens with hardware flow control");
    for asserted in [true, false] {
        let refused = link
            .control
            .set_line(KeyLine::Rts, asserted)
            .expect_err("RTS is the driver's");
        assert_eq!(refused.kind, ErrorKind::Unsupported);
        assert!(
            refused.detail.contains("flow control"),
            "{}",
            refused.detail
        );
        let refused = link
            .control
            .set_control(ControlLine::Rts, asserted)
            .expect_err("RTS is the driver's, as data too");
        assert!(
            refused.detail.contains("flow control"),
            "{}",
            refused.detail
        );
    }
    // No keyer can be built on it: the first thing a keyer does is make the line inactive.
    let keyer = LineKeyer::new(link.control.clone(), KeyLine::Rts, true);
    assert!(
        keyer.is_err(),
        "a keyer on a flow-control RTS must not exist"
    );
    // DTR is not flow control here: the refusal there is only the unmanaged port's own.
    let dtr = link
        .control
        .set_line(KeyLine::Dtr, true)
        .expect_err("a pty has no lines");
    assert!(
        dtr.detail.contains("no modem control lines"),
        "{}",
        dtr.detail
    );
}
