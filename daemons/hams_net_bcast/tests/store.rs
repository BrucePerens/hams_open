//! Host-table store and renderer tests.
#![allow(clippy::unwrap_used)]
use hams_net_bcast::hosts::{parse, Entry};
use hams_net_bcast::store::*;
use std::fs;

/// A scratch directory that removes itself when dropped, including when a failing test unwinds.
struct Scratch(std::path::PathBuf);

impl std::ops::Deref for Scratch {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl AsRef<std::path::Path> for Scratch {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// temp-dir-helper: the returned Scratch removes the directory when dropped
fn tmp(tag: &str) -> Scratch {
    let d = std::env::temp_dir().join(format!("hosttbl-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    Scratch(d)
}

fn entries(text: &str) -> Vec<Entry> {
    parse(text.as_bytes(), None).entries
}

// Tests [@ANCHOR: hams_net_store_save]
// Tests [@ANCHOR: hams_net_store_load]
// Tests [@ANCHOR: hams_net_store_file_name]
// Tests [@ANCHOR: hams_net_store_write_atomic]
#[test]
fn saved_channels_come_back_and_are_compressed() {
    let d = tmp("save");
    let big = "10.0.0.1 gw.k6bp.ham\n".repeat(200);
    save(&d, "K6BP/hosts", big.as_bytes()).unwrap();
    assert!(fs::metadata(d.join("K6BP~hosts.zst")).unwrap().len() < big.len() as u64 / 10);
    save(&d, "hams.com/hosts", b"10.0.0.2 gw.w1aw.ham\n").unwrap();
    save(&d, "K6BP/hosts", b"10.0.0.3 gw.k6bp.ham\n").unwrap(); // replaces
    let got = load(&d).unwrap();
    assert_eq!(
        got,
        vec![
            ("K6BP/hosts".to_string(), b"10.0.0.3 gw.k6bp.ham\n".to_vec()),
            (
                "hams.com/hosts".to_string(),
                b"10.0.0.2 gw.w1aw.ham\n".to_vec()
            )
        ]
    );
    assert!(fs::metadata(d.join("K6BP~hosts.zst")).is_ok());
    assert!(fs::read_dir(&d).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with('.')));
}

#[test]
fn missing_store_is_empty_and_damaged_file_is_skipped() {
    let d = tmp("missing");
    assert!(load(&d.join("none")).unwrap().is_empty());
    fs::write(d.join("K6BP~hosts.zst"), b"not zstd").unwrap();
    save(&d, "W1AW/hosts", b"10.0.0.2 gw.w1aw.ham\n").unwrap();
    assert_eq!(load(&d).unwrap().len(), 1);
}

// Tests [@ANCHOR: hams_net_store_merged]
#[test]
fn owner_channels_win_over_the_aggregate_and_two_gateways_union() {
    let ch = vec![
        ("K6BP/hosts".to_string(), b"10.0.0.1 gw.k6bp.ham\n".to_vec()),
        (
            "K6BP/hosts.gw2".to_string(),
            b"10.0.0.2 gw.k6bp.ham\n".to_vec(),
        ),
        // stale aggregate: has a name K6BP removed, a foreign name for W1AW, and a spoofed line is dropped from the owner file below
        (
            "hams.com/hosts".to_string(),
            b"10.0.0.9 old.k6bp.ham\n10.0.1.1 gw.w1aw.ham\n".to_vec(),
        ),
        (
            "N0CALL/hosts".to_string(),
            b"10.0.2.2 gw.k6bp.ham\n10.0.2.3 gw.n0call.ham\n".to_vec(),
        ),
    ];
    let (m, dropped) = merged(&ch);
    let text: Vec<String> = m.iter().map(|e| format!("{} {}", e.addr, e.name)).collect();
    assert_eq!(
        text,
        [
            "10.0.0.1 gw.k6bp.ham",
            "10.0.0.2 gw.k6bp.ham",
            "10.0.2.3 gw.n0call.ham",
            "10.0.1.1 gw.w1aw.ham"
        ]
    );
    assert_eq!(dropped, 1);
}

// Tests [@ANCHOR: hams_net_store_publish]
// Tests [@ANCHOR: hams_net_store_hosts_bytes]
#[test]
fn publish_writes_in_given_order_and_reports_change_once() {
    let d = tmp("pub");
    let ranked = entries("10.0.0.2 a.k6bp.ham\n10.0.0.1 a.k6bp.ham\n");
    // parse sorts; build the ranked order by hand
    let ranked: Vec<Entry> = vec![ranked[1].clone(), ranked[0].clone()];
    assert!(publish(&d, &ranked).unwrap());
    assert_eq!(
        fs::read_to_string(d.join(HOSTS_FILE)).unwrap(),
        "10.0.0.2 a.k6bp.ham\n10.0.0.1 a.k6bp.ham\n"
    );
    assert!(
        !publish(&d, &ranked).unwrap(),
        "same bytes: no rewrite, no signal"
    );
    let changed: Vec<Entry> = vec![ranked[0].clone()];
    assert!(publish(&d, &changed).unwrap());
    assert_eq!(
        fs::read_to_string(d.join(HOSTS_FILE)).unwrap(),
        "10.0.0.2 a.k6bp.ham\n"
    );
    assert!(fs::read_dir(&d)
        .unwrap()
        .all(|e| e.unwrap().file_name() == HOSTS_FILE));
}
