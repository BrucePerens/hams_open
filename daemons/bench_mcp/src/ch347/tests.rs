// SPDX-License-Identifier: AGPL-3.0-or-later
use super::*;
use crate::testdir::TestDir;
use std::fs;
use std::os::fd::FromRawFd;

fn bench(tier: &str) -> Vec<Instrument> {
    crate::config::parse(&format!(
        r#"{{"instruments":{{"ch":{{"driver":"ch347","tier":"{tier}"}}}}}}"#
    ))
    .unwrap()
}

/// A fake `/sys/bus/usb/devices` and `/dev` with one adapter of product id `pid` and the given serial names (links made by the caller).
fn tree(t: &TestDir, pid: &str, ttys: &[&str]) -> Roots {
    let sys = t.path().join("sys");
    let dev = t.path().join("dev");
    fs::create_dir_all(&dev).unwrap();
    fs::create_dir_all(sys.join("3-2")).unwrap();
    fs::write(sys.join("3-2/idVendor"), "1a86\n").unwrap();
    fs::write(sys.join("3-2/idProduct"), format!("{pid}\n")).unwrap();
    // A stranger on the bus is ignored.
    fs::create_dir_all(sys.join("3-3")).unwrap();
    fs::write(sys.join("3-3/idVendor"), "0403\n").unwrap();
    fs::write(sys.join("3-3/idProduct"), "6001\n").unwrap();
    for (i, n) in ttys.iter().enumerate() {
        fs::create_dir_all(sys.join(format!("3-2:1.{}/tty/{n}", i * 2))).unwrap();
    }
    Roots { sys_usb: sys, dev }
}

/// A pty whose slave is linked as `dev/<name>`; the master echoes every byte back (a TX-to-RX loopback), until dropped.
fn echo_pty(r: &Roots, name: &str) -> std::thread::JoinHandle<()> {
    let (mut m, mut s) = (0, 0);
    // SAFETY: openpty fills two descriptors; the name buffer is null (not wanted).
    let rc = unsafe {
        libc::openpty(
            &mut m,
            &mut s,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    assert_eq!(rc, 0);
    let mut buf = [0u8; 64];
    // SAFETY: ttyname of a valid fd returns a static string.
    let path = unsafe { std::ffi::CStr::from_ptr(libc::ttyname(s)) }
        .to_string_lossy()
        .into_owned();
    std::os::unix::fs::symlink(path, r.dev.join(name)).unwrap();
    // SAFETY: `m` is a descriptor this thread now owns.
    let mut master = unsafe { std::fs::File::from_raw_fd(m) };
    // Keep the slave open here so the master does not see a hang-up before the tool opens it.
    // SAFETY: `s` is owned by this function.
    let slave = unsafe { std::fs::File::from_raw_fd(s) };
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        let _keep = slave;
        // The line discipline would echo; a raw tool sets raw mode, so the loopback is done here.
        while let Ok(n) = master.read(&mut buf) {
            if n == 0 || master.write_all(&buf[..n]).is_err() {
                break;
            }
        }
    })
}

// Tests [@ANCHOR: ch347_detect]
// Tests [@ANCHOR: ch347_status]
// Tests [@ANCHOR: ch347_call_with]
// Tests [@ANCHOR: ch347_instrument]
// Tests [@ANCHOR: ch347_tool_defs]
// Tests [@ANCHOR: ch347_accessible]
#[test]
fn mode_zero_reports_two_uarts_and_tells_the_operator_how_to_get_i2c_spi_and_jtag() {
    let t = TestDir::new("ch347_status");
    let r = tree(&t, "55da", &["ttyACM0", "ttyACM1"]);
    for n in ["ttyACM0", "ttyACM1"] {
        fs::write(r.dev.join(n), "").unwrap();
    }
    let v = call_with(&r, &bench("read_only"), "bench_ch347_status", &json!({})).unwrap();
    let d = &v["devices"][0];
    assert_eq!(d["vid_pid"], "1a86:55da");
    assert_eq!(d["mode"], "M0");
    assert_eq!(d["dip_switch"], "switch 1 OFF, switch 2 OFF");
    assert_eq!(d["uart_ports"].as_array().unwrap().len(), 2);
    assert_eq!(d["uart_ports"][1]["header"], "UART1");
    assert_eq!(d["functions"]["uart_second_port"]["available"], true);
    let i2c = d["functions"]["i2c_spi"]["operator_instruction"]
        .as_str()
        .unwrap();
    assert!(
        i2c.contains("mode M1")
            && i2c.contains("switch 1 OFF, switch 2 ON")
            && i2c.contains("55db")
            && i2c.contains("unplug"),
        "{i2c}"
    );
    let jtag = d["functions"]["jtag"]["operator_instruction"]
        .as_str()
        .unwrap();
    assert!(
        jtag.contains("mode M3")
            && jtag.contains("switch 1 ON, switch 2 ON")
            && jtag.contains("55dd"),
        "{jtag}"
    );
    // `need` asks for one function and gets ready or the instruction.
    let v = call_with(
        &r,
        &bench("read_only"),
        "bench_ch347_status",
        &json!({"need": "spi"}),
    )
    .unwrap();
    assert_eq!(v["devices"][0]["need"]["ready"], false);
    let v = call_with(
        &r,
        &bench("read_only"),
        "bench_ch347_status",
        &json!({"need": "uart2"}),
    )
    .unwrap();
    assert_eq!(v["devices"][0]["need"]["ready"], true);
    assert!(call_with(
        &r,
        &bench("read_only"),
        "bench_ch347_status",
        &json!({"need": "gpio"})
    )
    .is_err());
    // Tier gate and listing.
    assert!(call_with(
        &r,
        &bench("read_only"),
        "bench_ch347_uart_transact",
        &json!({})
    )
    .unwrap_err()
    .contains("tier"));
    assert_eq!(tool_defs(&bench("read_only")).len(), 1);
    assert_eq!(tool_defs(&bench("read_config")).len(), 2);
    assert!(call_with(&r, &bench("full"), "nope", &json!({})).is_err());
}

// Tests [@ANCHOR: ch347_operator_instruction]
// Tests [@ANCHOR: ch347_met_by]
// Tests [@ANCHOR: ch347_wanted]
// Tests [@ANCHOR: ch347_need_parse]
#[test]
fn the_switch_is_re_detected_after_a_replug() {
    let t = TestDir::new("ch347_redetect");
    let r = tree(&t, "55da", &["ttyACM0", "ttyACM1"]);
    let before = status(&r, &json!({"need": "i2c"})).unwrap();
    assert_eq!(before["devices"][0]["need"]["ready"], false);
    // The operator sets M1 and replugs: the same bus path now shows 55db with one serial port.
    fs::write(r.sys_usb.join("3-2/idProduct"), "55db\n").unwrap();
    fs::remove_dir_all(r.sys_usb.join("3-2:1.2")).unwrap();
    let after = status(&r, &json!({"need": "i2c"})).unwrap();
    let d = &after["devices"][0];
    assert_eq!(d["mode"], "M1");
    assert_eq!(d["need"]["ready"], true);
    assert_eq!(d["uart_ports"][0]["header"], "UART1");
    assert_eq!(d["functions"]["uart_second_port"]["available"], false);
    for (pid, board) in [("55dc", "M2"), ("55dd", "M3"), ("55de", "CH347F")] {
        fs::write(r.sys_usb.join("3-2/idProduct"), format!("{pid}\n")).unwrap();
        assert_eq!(status(&r, &json!({})).unwrap()["devices"][0]["mode"], board);
    }
}

#[test]
fn no_adapter_gives_the_operator_the_whole_switch_table() {
    let t = TestDir::new("ch347_none");
    let r = Roots {
        sys_usb: t.path().join("sys"),
        dev: t.path().join("dev"),
    };
    let e = status(&r, &json!({})).unwrap_err();
    assert!(
        e.contains("M0") && e.contains("M1") && e.contains("M3") && e.contains("plug"),
        "{e}"
    );
}

// Tests [@ANCHOR: ch347_uart_transact]
// Tests [@ANCHOR: ch347_hex]
// Tests [@ANCHOR: ch347_int]
#[test]
fn uart_loopback_on_a_pty_and_every_refusal_names_what_to_do() {
    let t = TestDir::new("ch347_uart");
    let r = tree(&t, "55da", &["ttyACM0", "ttyACM1"]);
    let _echo = echo_pty(&r, "ttyACM0");
    fs::write(r.dev.join("ttyACM1"), "").unwrap();
    let insts = bench("read_config");
    let v = call_with(
        &r,
        &insts,
        "bench_ch347_uart_transact",
        &json!({"data_hex": "48 69 0d", "baud": 9600, "read_ms": 300}),
    )
    .unwrap();
    assert_eq!(v["tx_bytes"], 3);
    assert_eq!(v["rx_hex"], "48690d");
    assert_eq!(v["baud"], 9600);
    // Read-only window with nothing sent.
    let v = call_with(
        &r,
        &insts,
        "bench_ch347_uart_transact",
        &json!({"read_ms": 0}),
    )
    .unwrap();
    assert_eq!(v["rx_bytes"], 0);
    for bad in [
        json!({"baud": 12345}),
        json!({"port": 2}),
        json!({"read_ms": 99999}),
        json!({"data_hex": "abc"}),
        json!({"data_hex": "zz"}),
        json!({"max_bytes": 0}),
    ] {
        assert!(
            call_with(&r, &insts, "bench_ch347_uart_transact", &bad).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn a_missing_port_in_this_mode_carries_the_operator_instruction() {
    let t = TestDir::new("ch347_uart_mode");
    let r = tree(&t, "55db", &["ttyACM0"]);
    fs::write(r.dev.join("ttyACM0"), "").unwrap();
    let e = call_with(
        &r,
        &bench("read_config"),
        "bench_ch347_uart_transact",
        &json!({"port": 1}),
    )
    .unwrap_err();
    assert!(
        e.contains("mode M0")
            && e.contains("switch 1 OFF, switch 2 OFF")
            && e.contains("bench_ch347_status"),
        "{e}"
    );
    let t2 = TestDir::new("ch347_hid");
    let r = tree(&t2, "55dc", &[]);
    let e = call_with(
        &r,
        &bench("read_config"),
        "bench_ch347_uart_transact",
        &json!({}),
    )
    .unwrap_err();
    assert!(e.contains("mode M0"), "{e}");
}
