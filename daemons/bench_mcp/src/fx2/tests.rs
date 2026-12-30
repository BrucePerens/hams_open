// SPDX-License-Identifier: AGPL-3.0-or-later
//! Tests of the bench FX2 driver, all against the simulated board in `testkit.rs`.

use super::proto::*;
use super::testkit::*;
use super::*;

fn bench(extra: &str) -> Vec<Instrument> {
    crate::config::parse(&format!(
        r#"{{"instruments":{{"b":{{"driver":"fx2","tier":"full"{extra}}}}}}}"#
    ))
    .unwrap()
}

fn run(sim: &SimFx2, insts: &[Instrument], tool: &str, args: Value) -> Result<Value, String> {
    call_with(&sim.connector(), insts, tool, &args)
}

/// The requests the simulator saw, without GET_INFO.
fn seen(sim: &SimFx2) -> Vec<u8> {
    sim.state()
        .log
        .iter()
        .map(|l| l.0)
        .filter(|r| *r != REQ_GET_INFO)
        .collect()
}

// Tests [@ANCHOR: fx2_config]
#[test]
fn config_takes_limits_with_defaults_and_refuses_bad_ones() {
    let v = bench("");
    assert_eq!(v[0].fx2, Config::default());
    let v = bench(r#","usb_id":"1209:7373","max_on_ms":250,"reserved_pins":[3,7]"#);
    assert_eq!(v[0].fx2.usb_id, (0x1209, 0x7373));
    assert_eq!(
        (v[0].fx2.max_on_ms, v[0].fx2.reserved_pins.clone()),
        (250, vec![3, 7])
    );
    for bad in [
        r#","max_on_ms":0"#,
        r#","max_on_ms":60000"#,
        r#","max_on_ms":"long""#,
        r#","usb_id":"1209""#,
        r#","usb_id":"zz:zz""#,
        r#","reserved_pins":[16]"#,
        r#","reserved_pins":"all""#,
    ] {
        let text = format!(r#"{{"instruments":{{"b":{{"driver":"fx2"{bad}}}}}}}"#);
        assert!(crate::config::parse(&text).is_err(), "{bad}");
    }
}

// Tests [@ANCHOR: fx2_parse_info]
// Tests [@ANCHOR: fx2_encode_info]
// Tests [@ANCHOR: bench_mcp_struct_fx2_info]
#[test]
fn info_record_round_trips_and_a_foreign_major_or_short_record_is_refused() {
    let i = bench_info();
    assert_eq!(parse_info(&encode_info(&i)).unwrap(), i);
    let mut b = encode_info(&i);
    b[1] = 1;
    assert!(parse_info(&b).unwrap_err().contains("major"));
    assert!(parse_info(&[21, 0, 2]).is_err());
    // Trailing bytes the host does not know are ignored.
    let mut long = encode_info(&i);
    long[0] = 24;
    long.extend_from_slice(&[9, 9, 9]);
    assert_eq!(parse_info(&long).unwrap(), i);
}

// Tests [@ANCHOR: fx2_open]
// Tests [@ANCHOR: fx2_need_cap]
// Tests [@ANCHOR: fx2_instrument]
// Tests [@ANCHOR: fx2_call_with]
// Tests [@ANCHOR: bench_mcp_struct_fx2_sim]
// Tests [@ANCHOR: bench_mcp_struct_fx2_sim_state]
#[test]
fn the_station_image_and_a_board_without_safety_fields_are_refused_before_any_other_request() {
    let insts = bench("");
    let sim = SimFx2::new();
    sim.state().info.devtype = DEVTYPE_STATION_IO;
    let e = run(&sim, &insts, "bench_fx2_gpio_read", json!({})).unwrap_err();
    assert!(e.contains("station I/O"), "{e}");
    assert_eq!(seen(&sim), Vec::<u8>::new());
    sim.state().info.devtype = 0x0077;
    assert!(run(&sim, &insts, "bench_fx2_info", json!({}))
        .unwrap_err()
        .contains("not the bench"));
    sim.state().info = bench_info();
    sim.state().info.caps &= !CAP_HEARTBEAT;
    assert!(run(&sim, &insts, "bench_fx2_info", json!({}))
        .unwrap_err()
        .contains("heartbeat"));
    sim.state().info = bench_info();
    sim.state().info.caps &= !CAP_I2C;
    assert!(run(&sim, &insts, "bench_fx2_i2c_scan", json!({}))
        .unwrap_err()
        .contains("i2c"));
    // Tier and name checks.
    let ro = crate::config::parse(r#"{"instruments":{"b":{"driver":"fx2","tier":"read_only"}}}"#)
        .unwrap();
    let sim = SimFx2::new();
    assert!(run(&sim, &ro, "bench_fx2_gpio_write", json!({}))
        .unwrap_err()
        .contains("tier"));
    assert!(run(&sim, &ro, "bench_fx2_nothing", json!({})).is_err());
    assert!(run(&sim, &ro, "bench_fx2_info", json!({"instrument": "x"})).is_err());
    assert!(run(&sim, &[], "bench_fx2_info", json!({})).is_err());
}

// Tests [@ANCHOR: fx2_info]
// Tests [@ANCHOR: fx2_caps_list]
#[test]
fn info_reports_the_board_and_the_owners_limits() {
    let v = run(
        &SimFx2::new(),
        &bench(r#","reserved_pins":[7]"#),
        "bench_fx2_info",
        json!({}),
    )
    .unwrap();
    assert_eq!(v["protocol"], "0.2");
    assert_eq!(v["device_type"], 2);
    assert!(v["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("capture")));
    assert_eq!(v["limits"]["reserved_pins"], json!([7]));
}

// Tests [@ANCHOR: fx2_gpio_read]
// Tests [@ANCHOR: fx2_pins]
#[test]
fn gpio_read_shows_levels_and_outputs() {
    let sim = SimFx2::new();
    sim.state().inputs = 0b1010;
    let v = run(&sim, &bench(""), "bench_fx2_gpio_read", json!({})).unwrap();
    assert_eq!(v["levels"][1], 1);
    assert_eq!(v["levels"][0], 0);
    assert_eq!(v["outputs"], json!([]));
}

// Tests [@ANCHOR: fx2_gpio_write]
// Tests [@ANCHOR: fx2_make_output]
// Tests [@ANCHOR: fx2_output_pin]
// Tests [@ANCHOR: fx2_not_reserved]
// Tests [@ANCHOR: fx2_guarded]
// Tests [@ANCHOR: fx2_release]
// Tests [@ANCHOR: fx2_send]
// Tests [@ANCHOR: fx2_read]
// Tests [@ANCHOR: fx2_int_arg]
// Tests [@ANCHOR: fx2_flag]
#[test]
fn gpio_write_drives_holds_then_releases_and_verifies() {
    let sim = SimFx2::new();
    let insts = bench(r#","max_on_ms":300,"reserved_pins":[5]"#);
    let v = run(
        &sim,
        &insts,
        "bench_fx2_gpio_write",
        json!({"pin": 2, "level": true, "hold_ms": 120}),
    )
    .unwrap();
    assert_eq!(v["verified_released"], true);
    assert!(v["readback_levels"]
        .as_array()
        .unwrap()
        .iter()
        .all(|l| *l == 1));
    assert!(
        v["readback_levels"].as_array().unwrap().len() >= 2,
        "the heartbeat read repeats while held"
    );
    let s = sim.state();
    assert_eq!(s.oe, 0);
    assert_eq!(
        s.max_on[2], 120,
        "the firmware was told the on-time limit before the pin was driven"
    );
    let order: Vec<u8> = s
        .log
        .iter()
        .map(|l| l.0)
        .filter(|r| *r != REQ_GET_INFO && *r != REQ_PIN_GET)
        .collect();
    assert_eq!(order, vec![REQ_PIN_CONFIG, REQ_PIN_SET, REQ_RELEASE_ALL]);
    drop(s);
    // Limits are checked before the first request.
    for (args, why) in [
        (json!({"pin": 2, "level": true, "hold_ms": 301}), "config"),
        (json!({"pin": 2, "level": true, "hold_ms": 0}), "hold_ms"),
        (json!({"pin": 8, "level": true, "hold_ms": 10}), "PA0"),
        (json!({"pin": 5, "level": true, "hold_ms": 10}), "reserved"),
        (json!({"pin": 2, "hold_ms": 10}), "level"),
        (json!({"pin": 2, "level": "yes", "hold_ms": 10}), "level"),
        (
            json!({"pin": 2, "level": true, "hold_ms": 10, "dry_run": 1}),
            "dry_run",
        ),
    ] {
        let sim = SimFx2::new();
        let e = run(&sim, &insts, "bench_fx2_gpio_write", args.clone()).unwrap_err();
        assert!(e.contains(why), "{args}: {e}");
        assert!(!seen(&sim).contains(&REQ_PIN_SET), "{args}");
    }
    // A pin the board does not report as drivable.
    let sim = SimFx2::new();
    sim.state().info.drivable = 0x0F;
    let e = run(
        &sim,
        &insts,
        "bench_fx2_gpio_write",
        json!({"pin": 6, "level": true, "hold_ms": 10}),
    )
    .unwrap_err();
    assert!(e.contains("cannot be driven"), "{e}");
    // A board that will not release: the answer is loud and says what to do by hand.
    let sim = SimFx2::new();
    sim.state().ignore_release = true;
    let e = run(
        &sim,
        &insts,
        "bench_fx2_gpio_write",
        json!({"pin": 1, "level": false, "hold_ms": 10}),
    )
    .unwrap_err();
    assert!(
        e.contains("SAFE STATE NOT CONFIRMED") && e.contains("unplug"),
        "{e}"
    );
    // A board that stalls the on-time request: refused, released.
    let sim = SimFx2::new();
    sim.state().info.drivable = 0x00;
    assert!(run(
        &sim,
        &insts,
        "bench_fx2_gpio_write",
        json!({"pin": 0, "level": true, "hold_ms": 10})
    )
    .is_err());
}

// Tests [@ANCHOR: fx2_safe_state]
#[test]
fn dry_run_sends_nothing_and_safe_state_releases() {
    let sim = SimFx2::new();
    let insts = bench("");
    let v = run(
        &sim,
        &insts,
        "bench_fx2_gpio_write",
        json!({"pin": 0, "level": true, "hold_ms": 50, "dry_run": true}),
    )
    .unwrap();
    assert_eq!(v["dry_run"], true);
    assert_eq!(seen(&sim), Vec::<u8>::new());
    {
        let mut s = sim.state();
        s.oe = 1;
        s.level = 1;
    }
    let v = run(&sim, &insts, "bench_fx2_safe_state", json!({})).unwrap();
    assert_eq!(v["verified"], true);
    assert_eq!(sim.state().oe, 0);
}

// Tests [@ANCHOR: fx2_i2c_scan]
// Tests [@ANCHOR: fx2_speed]
#[test]
fn i2c_scan_lists_acknowledging_addresses() {
    let sim = SimFx2::new();
    sim.state().i2c.insert(0x68, vec![0; 8]);
    let v = run(
        &sim,
        &bench(""),
        "bench_fx2_i2c_scan",
        json!({"speed_khz": 400}),
    )
    .unwrap();
    assert_eq!(v["addresses_hex"], json!(["0x50", "0x68"]));
    assert_eq!(v["speed_khz"], 400);
    assert!(run(
        &sim,
        &bench(""),
        "bench_fx2_i2c_scan",
        json!({"speed_khz": 50})
    )
    .is_err());
    // A link that dies mid-scan is an error, not a short list.
    sim.state().fail_after = Some(20);
    assert!(run(&sim, &bench(""), "bench_fx2_i2c_scan", json!({}))
        .unwrap_err()
        .contains("stopped at"));
}

// Tests [@ANCHOR: fx2_i2c_read]
// Tests [@ANCHOR: fx2_addr7]
#[test]
fn i2c_read_uses_a_register_with_repeated_start_and_names_a_missing_device() {
    let sim = SimFx2::new();
    let v = run(
        &sim,
        &bench(""),
        "bench_fx2_i2c_read",
        json!({"addr": 0x50, "reg": 16, "count": 4}),
    )
    .unwrap();
    assert_eq!(v["data_hex"], "10111213");
    assert_eq!(
        sim.state()
            .log
            .iter()
            .find(|l| l.0 == REQ_I2C_WRITE)
            .unwrap()
            .2,
        1,
        "no stop before the read"
    );
    let e = run(
        &sim,
        &bench(""),
        "bench_fx2_i2c_read",
        json!({"addr": 0x51, "count": 1}),
    )
    .unwrap_err();
    assert!(e.contains("0x51") && e.contains("acknowledged"), "{e}");
    for bad in [
        json!({"addr": 7, "count": 1}),
        json!({"addr": 0x50, "count": 33}),
        json!({"addr": 0x50, "count": 0}),
        json!({"addr": 0x50, "reg": 300, "count": 1}),
    ] {
        assert!(run(&sim, &bench(""), "bench_fx2_i2c_read", bad).is_err());
    }
}

// Tests [@ANCHOR: fx2_i2c_write]
// Tests [@ANCHOR: fx2_hex_arg]
#[test]
fn i2c_write_changes_the_device_and_dry_run_does_not() {
    let sim = SimFx2::new();
    let insts = bench("");
    let v = run(
        &sim,
        &insts,
        "bench_fx2_i2c_write",
        json!({"addr": 0x50, "data_hex": "20 aa bb", "dry_run": true}),
    )
    .unwrap();
    assert_eq!(v["dry_run"], true);
    assert_eq!(sim.state().i2c[&0x50][0x20], 0x20);
    let v = run(
        &sim,
        &insts,
        "bench_fx2_i2c_write",
        json!({"addr": 0x50, "data_hex": "20aabb"}),
    )
    .unwrap();
    assert_eq!(v["bytes"], 3);
    assert_eq!(sim.state().i2c[&0x50][0x21], 0xbb);
    assert!(run(
        &sim,
        &insts,
        "bench_fx2_i2c_write",
        json!({"addr": 0x77, "data_hex": "00"})
    )
    .unwrap_err()
    .contains("0x77"));
    for bad in ["", "abc", "zz", &"00".repeat(33)] {
        assert!(
            run(
                &sim,
                &insts,
                "bench_fx2_i2c_write",
                json!({"addr": 0x50, "data_hex": bad})
            )
            .is_err(),
            "{bad}"
        );
    }
}

// Tests [@ANCHOR: fx2_spi_transfer]
#[test]
fn spi_transfer_drives_three_pins_and_releases_them() {
    let sim = SimFx2::new();
    let insts = bench(r#","reserved_pins":[7]"#);
    let a = json!({"sck": 0, "mosi": 1, "miso": 9, "cs": 2, "data_hex": "9f0055"});
    let v = run(&sim, &insts, "bench_fx2_spi_transfer", a.clone()).unwrap();
    assert_eq!(v["rx_hex"], "60ffaa");
    assert_eq!(sim.state().oe, 0);
    let cfg = sim.state().spi_cfg.clone();
    assert_eq!(cfg[..5], [0, 1, 9, 2, 0]);
    let mut dry = a.clone();
    dry["dry_run"] = json!(true);
    let sim2 = SimFx2::new();
    assert_eq!(
        run(&sim2, &insts, "bench_fx2_spi_transfer", dry).unwrap()["dry_run"],
        true
    );
    assert_eq!(seen(&sim2), Vec::<u8>::new());
    for (k, v) in [
        ("cs", json!(1)),
        ("sck", json!(7)),
        ("miso", json!(0)),
        ("mode", json!(4)),
        ("half_period_us", json!(0)),
        ("miso", json!(16)),
    ] {
        let mut b = a.clone();
        b[k] = v;
        let sim = SimFx2::new();
        assert!(
            run(&sim, &insts, "bench_fx2_spi_transfer", b).is_err(),
            "{k}"
        );
        assert!(!seen(&sim).contains(&REQ_PIN_CONFIG), "{k}");
    }
}

// Tests [@ANCHOR: fx2_capture]
#[test]
fn capture_returns_samples_edges_and_refuses_unknown_rates() {
    let sim = SimFx2::new();
    sim.state().capture = (0..100u8).map(|i| i & 1).collect();
    let v = run(
        &sim,
        &bench(""),
        "bench_fx2_capture",
        json!({"samples": 100, "rate_hz": 2_000_000}),
    )
    .unwrap();
    assert_eq!(v["samples"], 100);
    assert_eq!(v["changes_per_channel"][0], 99);
    assert_eq!(v["changes_per_channel"][1], 0);
    assert_eq!(v["samples_hex"].as_str().unwrap().len(), 200);
    let st = sim
        .state()
        .log
        .iter()
        .find(|l| l.0 == REQ_CAPTURE_START)
        .unwrap()
        .3
        .clone();
    assert_eq!(st[0], 4, "2 MHz is rate code 4");
    for bad in [
        json!({"rate_hz": 3}),
        json!({"samples": 4097}),
        json!({"samples": 0}),
        json!({"trigger_mask": 256}),
    ] {
        assert!(run(&sim, &bench(""), "bench_fx2_capture", bad).is_err());
    }
    // More samples than one control transfer carries are fetched in chunks.
    let sim = SimFx2::new();
    let v = run(
        &sim,
        &bench(""),
        "bench_fx2_capture",
        json!({"samples": 300}),
    )
    .unwrap();
    assert_eq!(v["samples_hex"].as_str().unwrap().len(), 600);
    assert!(
        sim.state()
            .log
            .iter()
            .filter(|l| l.0 == REQ_CAPTURE_READ)
            .count()
            >= 5
    );
}

// Tests [@ANCHOR: fx2_pulse]
#[test]
fn pulse_is_bounded_by_the_on_time_limit_and_the_train_length() {
    let sim = SimFx2::new();
    let insts = bench(r#","max_on_ms":100"#);
    let v = run(
        &sim,
        &insts,
        "bench_fx2_pulse",
        json!({"pin": 3, "width_us": 500, "gap_us": 1500, "count": 10}),
    )
    .unwrap();
    assert_eq!(v["train_us"], 20000);
    assert_eq!(v["verified_released"], true);
    assert_eq!(sim.state().pulses, vec![(3, 1, 500, 1500, 10)]);
    assert_eq!(sim.state().oe, 0);
    let v = run(
        &sim,
        &insts,
        "bench_fx2_pulse",
        json!({"pin": 3, "width_us": 100, "active_high": false}),
    )
    .unwrap();
    assert_eq!(v["gap_us"], 100);
    assert_eq!(sim.state().pulses[1].1, 0);
    for bad in [
        json!({"pin": 3, "width_us": 100_001}),
        json!({"pin": 3, "width_us": 9}),
        json!({"pin": 3, "width_us": 100_000, "gap_us": 1_000_000, "count": 10}),
        json!({"pin": 9, "width_us": 100}),
        json!({"pin": 3, "width_us": 100, "count": 1001}),
    ] {
        let sim = SimFx2::new();
        assert!(
            run(&sim, &insts, "bench_fx2_pulse", bad.clone()).is_err(),
            "{bad}"
        );
        assert!(!seen(&sim).contains(&REQ_PULSE), "{bad}");
    }
    let sim = SimFx2::new();
    let d = run(
        &sim,
        &insts,
        "bench_fx2_pulse",
        json!({"pin": 3, "width_us": 100, "dry_run": true}),
    )
    .unwrap();
    assert_eq!(d["dry_run"], true);
    assert_eq!(seen(&sim), Vec::<u8>::new());
}

// Tests [@ANCHOR: fx2_frequency]
#[test]
fn frequency_counts_edges_over_the_gate() {
    let sim = SimFx2::new();
    sim.state().freq_hz.insert(9, 12_500.0);
    let v = run(
        &sim,
        &bench(""),
        "bench_fx2_frequency",
        json!({"pin": 9, "gate_ms": 40}),
    )
    .unwrap();
    assert_eq!(v["edges"], 500);
    assert_eq!(v["frequency_hz"], 12_500.0);
    assert_eq!(v["above_design_limit"], false);
    sim.state().freq_hz.insert(9, 500_000.0);
    let v = run(
        &sim,
        &bench(""),
        "bench_fx2_frequency",
        json!({"pin": 9, "gate_ms": 10}),
    )
    .unwrap();
    assert_eq!(v["above_design_limit"], true);
    assert!(run(&sim, &bench(""), "bench_fx2_frequency", json!({"pin": 16})).is_err());
    assert!(run(
        &sim,
        &bench(""),
        "bench_fx2_frequency",
        json!({"pin": 1, "gate_ms": 5})
    )
    .is_err());
}

// Tests [@ANCHOR: fx2_self_test]
#[test]
fn self_test_names_the_failed_checks() {
    let sim = SimFx2::new();
    let v = run(&sim, &bench(""), "bench_fx2_self_test", json!({})).unwrap();
    assert_eq!(v["failed_mask"], 0);
    sim.state().self_test_result = 0b0100;
    let v = run(&sim, &bench(""), "bench_fx2_self_test", json!({})).unwrap();
    assert_eq!(
        v["checks"][2],
        json!({"name": "port_logic", "failed": true})
    );
    assert_eq!(v["checks"][0]["failed"], false);
}

// Tests [@ANCHOR: fx2_open_usb]
// Tests [@ANCHOR: fx2_usb_control_in]
// Tests [@ANCHOR: fx2_usb_control_out]
// (the two control calls run only in the ignored hardware test tests/hil_fx2.rs)
// Tests [@ANCHOR: bench_mcp_struct_fx2_usb]
#[test]
fn a_missing_board_is_a_plain_error_with_the_next_step() {
    let insts = bench(r#","usb_id":"1209:fff0""#);
    match open_usb_for_test(&insts[0]) {
        Err(e) => assert!(
            e.contains("no USB device 1209:fff0") || e.contains("libusb"),
            "{e}"
        ),
        Ok(_) => panic!("a board answered at the unused id 1209:fff0"),
    }
}

fn open_usb_for_test(i: &Instrument) -> Result<(), String> {
    usb::open_usb(i).map(|_| ())
}

// Tests [@ANCHOR: bench_mcp_struct_fx2_link_error]
#[test]
fn a_link_that_dies_while_driving_ends_in_the_loud_unplug_message() {
    let sim = SimFx2::new();
    // GET_INFO, PIN_CONFIG, PIN_SET succeed; the fourth request fails and so does every release attempt.
    sim.state().fail_after = Some(3);
    let e = run(
        &sim,
        &bench(""),
        "bench_fx2_gpio_write",
        json!({"pin": 0, "level": true, "hold_ms": 50}),
    )
    .unwrap_err();
    assert!(e.contains("SAFE STATE NOT CONFIRMED"), "{e}");
}
