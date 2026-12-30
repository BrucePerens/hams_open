// SPDX-License-Identifier: AGPL-3.0-or-later
use super::vendor::Vendor;
use super::*;
use crate::testdir::TestDir;
use std::fs;
use std::os::fd::FromRawFd;

fn nv(_: &Found) -> Result<Box<dyn Vendor>, String> {
    Err("no vendor interface in this test".into())
}

// [@ANCHOR: bench_mcp_struct_ch347_sim]
/// A simulated chip: a SPI flash that answers 0x9f with a JEDEC id, and an I2C device at 0x50 holding bytes 0..; it records
/// every packet and whether chip select ended high.
struct Sim {
    out: std::collections::VecDeque<Vec<u8>>,
    cs_low: bool,
    sent: Vec<u8>,
    spi_pending: Vec<u8>,
    log: std::rc::Rc<std::cell::RefCell<Vec<Vec<u8>>>>,
}

impl Vendor for Sim {
    fn write(&mut self, d: &[u8]) -> Result<(), String> {
        self.log.borrow_mut().push(d.to_vec());
        match d[0] {
            0xC0 => self.out.push_back(d.to_vec()),
            0xC1 => self.cs_low = d[3] == 0x80,
            0xC4 => {
                self.spi_pending.extend_from_slice(&d[3..]);
                self.out.push_back(vec![0xC4, 1, 0, 0]);
            }
            0xC3 => {
                let n = u32::from_le_bytes([d[3], d[4], d[5], d[6]]) as usize;
                let id = [0xef, 0x40, 0x17];
                let data: Vec<u8> = (0..n)
                    .map(|i| {
                        if self.spi_pending == [0x9f] {
                            id[i % 3]
                        } else {
                            0xff
                        }
                    })
                    .collect();
                for c in data.chunks(100) {
                    let mut p = vec![0xC3, c.len() as u8, 0];
                    p.extend_from_slice(c);
                    self.out.push_back(p);
                }
            }
            0xC2 => {
                // MOSI wired to MISO: every byte comes back.
                let mut p = vec![0xC2, d[1], d[2]];
                p.extend_from_slice(&d[3..]);
                self.out.push_back(p);
            }
            0xAA => {
                if d[1] & 0xF0 == 0x60 {
                    return Ok(()); // speed set: no answer
                }
                // A frame is 0xAA, the stream, 0x00. Simulated device at 0x50: OUT bytes are acknowledged when the
                // address matches; IN bytes count up from 0.
                let s = &d[1..d.len() - 1];
                let (mut i, mut present, mut first, mut count) = (0, false, true, 0u8);
                let mut acks = vec![];
                let mut data = vec![];
                while i < s.len() {
                    match s[i] {
                        0x74 => {
                            first = true;
                            i += 1;
                        }
                        0x75 => i += 1,
                        op if op & 0xC0 == 0x80 => {
                            let n = (op & 0x3f) as usize;
                            for (j, b) in s[i + 1..i + 1 + n].iter().enumerate() {
                                if j == 0 && first {
                                    present = b >> 1 == 0x50;
                                    first = false;
                                }
                                acks.push(u8::from(present));
                            }
                            i += 1 + n;
                        }
                        op if op & 0xC0 == 0xC0 => {
                            let n = (op & 0x3f).max(1);
                            if present {
                                for _ in 0..n {
                                    data.push(count);
                                    count += 1;
                                }
                            } else {
                                data.extend(std::iter::repeat_n(0xff, n as usize));
                            }
                            i += 1;
                        }
                        _ => return Err("bad stream".into()),
                    }
                }
                acks.extend(data);
                self.out.push_back(acks);
            }
            _ => return Err("bad command".into()),
        }
        let _ = &self.sent;
        Ok(())
    }
    fn read(&mut self, _: usize) -> Result<Vec<u8>, String> {
        self.out.pop_front().ok_or_else(|| "timeout".to_string())
    }
}

// [@ANCHOR: bench_mcp_struct_test_log]
type Log = std::rc::Rc<std::cell::RefCell<Vec<Vec<u8>>>>;

fn sim(log: Log) -> impl Fn(&Found) -> Result<Box<dyn Vendor>, String> {
    move |_| {
        Ok(Box::new(Sim {
            out: Default::default(),
            cs_low: false,
            sent: vec![],
            spi_pending: vec![],
            log: log.clone(),
        }) as Box<dyn Vendor>)
    }
}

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
    let v = call_with(
        &r,
        &nv,
        &bench("read_only"),
        "bench_ch347_status",
        &json!({}),
    )
    .unwrap();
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
        &nv,
        &bench("read_only"),
        "bench_ch347_status",
        &json!({"need": "spi"}),
    )
    .unwrap();
    assert_eq!(v["devices"][0]["need"]["ready"], false);
    let v = call_with(
        &r,
        &nv,
        &bench("read_only"),
        "bench_ch347_status",
        &json!({"need": "uart2"}),
    )
    .unwrap();
    assert_eq!(v["devices"][0]["need"]["ready"], true);
    assert!(call_with(
        &r,
        &nv,
        &bench("read_only"),
        "bench_ch347_status",
        &json!({"need": "gpio"})
    )
    .is_err());
    // Tier gate and listing.
    assert!(call_with(
        &r,
        &nv,
        &bench("read_only"),
        "bench_ch347_uart_transact",
        &json!({})
    )
    .unwrap_err()
    .contains("tier"));
    assert_eq!(tool_defs(&bench("read_only")).len(), 1);
    assert_eq!(tool_defs(&bench("read_config")).len(), 6);
    assert!(call_with(&r, &nv, &bench("full"), "nope", &json!({})).is_err());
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
        &nv,
        &insts,
        "bench_ch347_uart_transact",
        &json!({"data_hex": "48 69 0d", "baud": 9600, "read_ms": 5000, "max_bytes": 3}),
    )
    .unwrap();
    assert_eq!(v["tx_bytes"], 3);
    assert_eq!(v["rx_hex"], "48690d");
    assert_eq!(v["baud"], 9600);
    // Read-only window with nothing sent.
    let v = call_with(
        &r,
        &nv,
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
            call_with(&r, &nv, &insts, "bench_ch347_uart_transact", &bad).is_err(),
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
        &nv,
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
        &nv,
        &bench("read_config"),
        "bench_ch347_uart_transact",
        &json!({}),
    )
    .unwrap_err();
    assert!(e.contains("mode M0"), "{e}");
}

// Tests [@ANCHOR: ch347_open_vendor]
// Tests [@ANCHOR: ch347_spi]
// Tests [@ANCHOR: ch347_spi_transfer]
// Tests [@ANCHOR: ch347_spi_body]
// Tests [@ANCHOR: ch347_spi_cfg_packet]
// Tests [@ANCHOR: ch347_cs_packet]
// Tests [@ANCHOR: ch347_opt_hex]
// Tests [@ANCHOR: ch347_hexs]
// Tests [@ANCHOR: bench_mcp_struct_ch347_sim]
// Tests [@ANCHOR: bench_mcp_struct_test_log]
// Tests [@ANCHOR: bench_mcp_struct_spi_cfg]
// Tests [@ANCHOR: bench_mcp_struct_open_vendor]
#[test]
fn spi_reads_a_jedec_id_releases_chip_select_and_refuses_the_wrong_mode_with_the_instruction() {
    let t = TestDir::new("ch347_spi");
    let r = tree(&t, "55db", &["ttyACM0"]);
    let log: Log = Default::default();
    let ov = sim(log.clone());
    let insts = bench("read_config");
    let v = call_with(
        &r,
        &ov,
        &insts,
        "bench_ch347_spi_transfer",
        &json!({"tx_hex": "9f", "rx_len": 3, "mode": 3, "clock_div": 5}),
    )
    .unwrap();
    assert_eq!(v["rx_hex"], "ef4017");
    let l = log.borrow();
    assert_eq!(l[0][0], 0xC0);
    assert_eq!(l[0][15], 5 << 3);
    assert_eq!((l[0][9], l[0][11]), (2, 1));
    assert_eq!(l.last().unwrap()[0], 0xC1);
    assert_eq!(l.last().unwrap()[3], 0xC0, "chip select ends high");
    drop(l);
    for bad in [
        json!({"cs": 2}),
        json!({"mode": 4}),
        json!({"clock_div": 8}),
        json!({"rx_len": 70000}),
        json!({"tx_hex": "xyz"}),
    ] {
        assert!(
            call_with(&r, &ov, &insts, "bench_ch347_spi_transfer", &bad).is_err(),
            "{bad}"
        );
    }
    // Wrong mode: M0 has no SPI.
    let t0 = TestDir::new("ch347_spi_m0");
    let r0 = tree(&t0, "55da", &["ttyACM0", "ttyACM1"]);
    let e = call_with(
        &r0,
        &ov,
        &insts,
        "bench_ch347_spi_transfer",
        &json!({"tx_hex": "9f"}),
    )
    .unwrap_err();
    assert!(
        e.contains("mode M1")
            && e.contains("switch 1 OFF, switch 2 ON")
            && e.contains("bench_ch347_status"),
        "{e}"
    );
}

// Tests [@ANCHOR: ch347_i2c]
// Tests [@ANCHOR: ch347_i2c_scan]
// Tests [@ANCHOR: ch347_i2c_read]
// Tests [@ANCHOR: ch347_i2c_write]
// Tests [@ANCHOR: ch347_i2c_read_stream]
// Tests [@ANCHOR: ch347_i2c_write_stream]
// Tests [@ANCHOR: ch347_i2c_frame]
// Tests [@ANCHOR: ch347_i2c_speed]
// Tests [@ANCHOR: ch347_addr_arg]
// Tests [@ANCHOR: ch347_speed_arg]
#[test]
fn i2c_scan_read_and_write_against_a_simulated_device_at_0x50() {
    let t = TestDir::new("ch347_i2c");
    let r = tree(&t, "55db", &["ttyACM0"]);
    let log: Log = Default::default();
    let ov = sim(log.clone());
    let insts = bench("read_config");
    let v = call_with(
        &r,
        &ov,
        &insts,
        "bench_ch347_i2c_scan",
        &json!({"speed_hz": 400000}),
    )
    .unwrap();
    assert_eq!(v["addresses"], json!([0x50]));
    let v = call_with(
        &r,
        &ov,
        &insts,
        "bench_ch347_i2c_read",
        &json!({"addr": 0x50, "n": 4, "reg_hex": "00"}),
    )
    .unwrap();
    assert_eq!(v["rx_hex"], "00010203");
    let v = call_with(
        &r,
        &ov,
        &insts,
        "bench_ch347_i2c_read",
        &json!({"addr": 0x51, "n": 1}),
    )
    .unwrap();
    assert_eq!(v["acknowledged"], false);
    let v = call_with(
        &r,
        &ov,
        &insts,
        "bench_ch347_i2c_write",
        &json!({"addr": 0x50, "data_hex": "0011"}),
    )
    .unwrap();
    assert_eq!(v["acknowledged"], true);
    let v = call_with(
        &r,
        &ov,
        &insts,
        "bench_ch347_i2c_write",
        &json!({"addr": 0x20, "data_hex": "00"}),
    )
    .unwrap();
    assert_eq!(v["acknowledged"], false);
    for (tool, bad) in [
        ("bench_ch347_i2c_read", json!({"addr": 3, "n": 1})),
        ("bench_ch347_i2c_read", json!({"addr": 0x50})),
        ("bench_ch347_i2c_read", json!({"addr": 0x50, "n": 31})),
        ("bench_ch347_i2c_write", json!({"addr": 0x50})),
        (
            "bench_ch347_i2c_write",
            json!({"addr": 0x50, "data_hex": ""}),
        ),
        ("bench_ch347_i2c_scan", json!({"speed_hz": 123})),
    ] {
        assert!(
            call_with(&r, &ov, &insts, tool, &bad).is_err(),
            "{tool} {bad}"
        );
    }
    let t0 = TestDir::new("ch347_i2c_m3");
    let r3 = tree(&t0, "55dd", &["ttyACM0"]);
    let e = call_with(&r3, &ov, &insts, "bench_ch347_i2c_scan", &json!({})).unwrap_err();
    assert!(e.contains("mode M1"), "{e}");
}

// Tests [@ANCHOR: ch347_open_usb]
// Tests [@ANCHOR: ch347_usb_vendor_write]
// Tests [@ANCHOR: ch347_usb_vendor_read]
// (the two bulk calls run only in the ignored hardware test tests/integration/hil_ch347.rs)
// Tests [@ANCHOR: bench_mcp_struct_usb_vendor]
#[test]
fn the_real_opener_refuses_an_address_that_is_not_on_the_bus() {
    let f = Found {
        usb_path: "9-9".into(),
        mode: MODES[1],
        ttys: vec![],
        bus: 250,
        address: 250,
    };
    let e = vendor::open_usb(&f).err().unwrap();
    assert!(
        e.contains("no longer on the bus") || e.contains("libusb"),
        "{e}"
    );
}

// Tests [@ANCHOR: ch347_spi_duplex]
// Tests [@ANCHOR: ch347_unknown_args]
// Tests [@ANCHOR: ch347_i2c_set_speed]
// Tests [@ANCHOR: ch347_i2c_answer]
#[test]
fn spi_full_duplex_returns_what_was_clocked_and_unknown_or_empty_arguments_are_errors() {
    let t = TestDir::new("ch347_spi_dup");
    let r = tree(&t, "55db", &["ttyACM0"]);
    let log: Log = Default::default();
    let ov = sim(log.clone());
    let insts = bench("read_config");
    let v = call_with(
        &r,
        &ov,
        &insts,
        "bench_ch347_spi_transfer",
        &json!({"tx_hex": "9f000000", "full_duplex": true}),
    )
    .unwrap();
    assert_eq!(v["tx_bytes"], 4);
    assert_eq!(v["rx_hex"], "9f000000");
    // The misspelt name that once did nothing, an empty call, and bad duplex use.
    for bad in [
        json!({"data_hex": "9f000000"}),
        json!({}),
        json!({"tx_hex": "9f", "rx_len": 1, "full_duplex": true}),
        json!({"rx_len": 2, "full_duplex": true}),
        json!({"full_duplex": "yes", "tx_hex": "9f"}),
    ] {
        let e = call_with(&r, &ov, &insts, "bench_ch347_spi_transfer", &bad).unwrap_err();
        assert!(!e.is_empty(), "{bad}");
    }
    let e = call_with(
        &r,
        &ov,
        &insts,
        "bench_ch347_spi_transfer",
        &json!({"data_hex": "9f"}),
    )
    .unwrap_err();
    assert!(e.contains("data_hex") && e.contains("tx_hex"), "{e}");
    assert!(
        log.borrow().iter().all(|p| p[0] != 0xC4),
        "nothing may have been sent for refused calls"
    );
}
