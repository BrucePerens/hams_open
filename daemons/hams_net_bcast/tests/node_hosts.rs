//! `pass` and the `hams_node_hosts` binary.
#![allow(clippy::unwrap_used)]
use hams_net_bcast::rank::Ranker;
use hams_net_bcast::store::*;
use std::fs;
use std::process::Command;

/// A scratch directory that removes itself, also when the test fails.
struct Scratch(std::path::PathBuf);
impl std::ops::Deref for Scratch {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn tmp(tag: &str) -> Scratch {
    // temp-dir-helper: Scratch's Drop removes the whole tree
    let d = std::env::temp_dir().join(format!("nodehosts-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    Scratch(d)
}

const BABEL: &str = "add route a prefix 10.0.0.2/32 installed yes metric 128 table 20 if br-fast\nadd route b prefix 10.0.0.1/32 installed yes metric 600 table 20 if br-fast\n";

// Tests [@ANCHOR: hams_net_store_pass]
// Tests [@ANCHOR: hams_net_store_mode]
#[test]
fn pass_ranks_and_reports_change_only_once() {
    let (s, o) = (tmp("p-s"), tmp("p-o"));
    save(
        &s,
        "K6BP/hosts",
        b"10.0.0.1 gw.k6bp.ham\n10.0.0.2 gw.k6bp.ham\n",
    )
    .unwrap();
    let mut r = Ranker::new();
    assert!(pass(&s, &o, Mode::Babel, BABEL, &mut r).unwrap());
    assert_eq!(
        fs::read_to_string(o.join(HOSTS_FILE)).unwrap(),
        "10.0.0.2 gw.k6bp.ham\n10.0.0.1 gw.k6bp.ham\n"
    );
    assert!(!pass(&s, &o, Mode::Babel, BABEL, &mut r).unwrap());
    assert!(pass(&s, &o, Mode::Babel, "", &mut r).unwrap());
    assert_eq!(
        fs::read_to_string(o.join(HOSTS_FILE)).unwrap(),
        "10.0.0.1 gw.k6bp.ham\n10.0.0.2 gw.k6bp.ham\n"
    );
    let k = "10.0.0.2 dev br-lan\n10.0.0.0/24 dev wg0\n";
    assert!(pass(&s, &o, Mode::Kernel, k, &mut r).unwrap());
    assert_eq!(
        fs::read_to_string(o.join(HOSTS_FILE)).unwrap(),
        "10.0.0.2 gw.k6bp.ham\n10.0.0.1 gw.k6bp.ham\n"
    );
}

// Tests [@ANCHOR: hams_net_node_hosts_main]
// Tests [@ANCHOR: hams_net_node_hosts_sh]
#[test]
fn binary_renders_reloads_on_change_and_survives_a_failed_source() {
    let (s, o) = (tmp("b-s"), tmp("b-o"));
    save(
        &s,
        "K6BP/hosts",
        b"10.0.0.1 gw.k6bp.ham\n10.0.0.2 gw.k6bp.ham\n",
    )
    .unwrap();
    let marks = o.join("reloads");
    let run = |routes_cmd: &str| {
        let st = Command::new(env!("CARGO_BIN_EXE_hams_node_hosts"))
            .args([
                "run",
                "--store",
                s.to_str().unwrap(),
                "--out",
                o.to_str().unwrap(),
                "--mode",
                "babel",
                "--once",
            ])
            .args([
                "--routes-cmd",
                routes_cmd,
                "--reload-cmd",
                &format!("echo x >> {}", marks.display()),
            ])
            .status()
            .unwrap();
        assert!(st.success());
    };
    let cmd = format!("printf '%s' '{BABEL}'");
    run(&cmd);
    assert_eq!(
        fs::read_to_string(o.join(HOSTS_FILE)).unwrap(),
        "10.0.0.2 gw.k6bp.ham\n10.0.0.1 gw.k6bp.ham\n"
    );
    run(&cmd);
    assert_eq!(
        fs::read_to_string(&marks).unwrap().lines().count(),
        1,
        "unchanged file: no second reload"
    );
    // a fresh process whose source fails has no earlier routes: canonical order, one more reload
    run("exit 1");
    assert_eq!(
        fs::read_to_string(o.join(HOSTS_FILE)).unwrap(),
        "10.0.0.1 gw.k6bp.ham\n10.0.0.2 gw.k6bp.ham\n"
    );
    assert_eq!(fs::read_to_string(&marks).unwrap().lines().count(), 2);
}
