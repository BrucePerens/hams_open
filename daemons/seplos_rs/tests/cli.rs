// SPDX-License-Identifier: AGPL-3.0-or-later
//! Command-line behaviour of the `seplos_rs` binary.

use std::process::Command;

// Tests [@ANCHOR: seplos_rs_main]
#[test]
fn out_of_range_arguments_exit_2() {
    for args in [
        ["--latitude", "91", "--longitude", "0"],
        ["--latitude", "0", "--longitude", "181"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_seplos_rs"))
            .args(args)
            .output()
            .expect("run");
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("latitude"));
    }
    let out = Command::new(env!("CARGO_BIN_EXE_seplos_rs"))
        .args(["--latitude", "0", "--longitude", "0", "--address", "16"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(2));
}
