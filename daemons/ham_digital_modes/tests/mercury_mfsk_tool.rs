// SPDX-License-Identifier: AGPL-3.0-or-later

//! The `mercury-mfsk-tool` oracle tool, run for real: bad command lines end in an error message and exit status 2, never a
//! panic. Its good paths are covered by `tools/mercury_oracle/diff.py` and by `mercury_mfsk_tests.rs`. Offline files only.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A scratch directory that is removed with everything in it when dropped, also while a failing test unwinds.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(tag: &str) -> ScratchDir {
        // temp-dir-helper: `ScratchDir` removes the tree in its Drop, also while a failing test unwinds
        let dir = std::env::temp_dir().join(format!("{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        ScratchDir(dir)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(Path::new(&self.0));
    }
}

/// The `mercury_mfsk_tool` example, run through cargo (a no-op build when it is already built).
fn tool(args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO"));
    c.current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["run", "--quiet", "--example", "mercury_mfsk_tool", "--"])
        .args(args);
    c
}

fn run(args: &[&str]) -> (i32, String) {
    let o = tool(args).output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

// Tests [@ANCHOR: mercury_mfsk_tool_main]
// Tests [@ANCHOR: mercury_mfsk_tool_run]
// Tests [@ANCHOR: mercury_mfsk_tool_hex]
// Tests [@ANCHOR: mercury_mfsk_tool_lead]
// Tests [@ANCHOR: mercury_mfsk_tool_session_lists]
// Tests [@ANCHOR: mercury_mfsk_tool_lists_type]
#[test]
fn bad_command_lines_give_an_error_and_status_2_not_a_panic() {
    let dir = ScratchDir::new("mercury-mfsk-tool-test");
    let out = dir.join("x.s32");
    let out = out.to_str().unwrap();
    let missing = dir.join("missing.s32");
    let missing = missing.to_str().unwrap();
    let cases: &[&[&str]] = &[
        &[],
        &["nosuch"],
        &["mod"],
        &["mod", "0g", out],
        &["mod", "abc", out],
        &["mod", "éé", out],
        &["mod", "00", out, "x"],
        &["mod", "00", out, "0", "70000"],
        &["mod", "00", "/nonexistent-dir/x.s32"],
        &["omod", "NOSUCH", "00", out],
        &["omod", "DATAC0", "00"],
        &["odemod", "DATAC0", missing],
        &["odigest"],
        &["modpat", "ack"],
        &["modpat", "ack", out, "notakey"],
        &["detect", missing],
        &["demod", missing],
        &["demod", out, "seed"],
        &["arith"],
        &["call", out, "x", "K6BP", "W1AW", "2300"],
        &["call", out, "1", "K6BP", "W1AW", "7"],
        &["accept", out, "1"],
        &["patterns", "1x"],
    ];
    for c in cases {
        let (code, err) = run(c);
        assert_eq!(code, 2, "{c:?}: {err}");
        assert!(!err.contains("panicked"), "{c:?}: {err}");
        assert!(err.starts_with("mercury-mfsk-tool: "), "{c:?}: {err}");
    }
    // an empty argument to `patterns` is a callsign, not a crash
    assert_eq!(run(&["patterns", ""]).0, 0);
    // a good command still works, and a decode of silence is "nothing found" (1), not an error
    assert_eq!(run(&["mod", "6869", out, "0.1"]).0, 0);
    std::fs::write(out, [0u8; 4000]).unwrap();
    assert_eq!(run(&["demod", out]).0, 1);
}

// Tests [@ANCHOR: mercury_mfsk_tool_geom_of]
#[test]
fn the_500_commands_work_in_mfsk500s_geometry() {
    let dir = ScratchDir::new("mercury-mfsk-tool-test-500");
    let out = dir.join("b.s32");
    let out = out.to_str().unwrap();
    assert_eq!(run(&["mod500", "6869", out]).0, 0);
    // 328 symbols of 640 samples, 4 bytes each
    assert_eq!(std::fs::metadata(out).unwrap().len(), 209_920 * 4);
    assert_eq!(run(&["demod500", out]).0, 0);
    assert_eq!(run(&["demod", out]).0, 1);
    assert_eq!(run(&["modpat500", "ack", out]).0, 0);
    let o = tool(&["detect500", out]).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("ack"));
}
