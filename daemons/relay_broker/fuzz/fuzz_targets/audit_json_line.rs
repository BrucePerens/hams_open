// SPDX-License-Identifier: AGPL-3.0-or-later
//! `AuditEvent::to_json_line` with an arbitrary detail string (a client-supplied path or reason, written by hand-formatted JSON): the
//! record must stay exactly one line, and must parse as JSON that gives back the detail unchanged, so a client cannot forge or split
//! an audit line.
#![no_main]
use libfuzzer_sys::fuzz_target;
use relay_broker::audit::{json_escape, AuditEvent};

fuzz_target!(|data: &[u8]| {
    let Some((head, rest)) = data.split_at_checked(12) else {
        return;
    };
    let detail = String::from_utf8_lossy(rest).into_owned();
    let event = AuditEvent {
        uid: u32::from_be_bytes([head[0], head[1], head[2], head[3]]),
        pid: i32::from_be_bytes([head[4], head[5], head[6], head[7]]),
        action: "open_device",
        outcome: "denied",
        detail: detail.clone(),
    };
    let ts = u64::from(u32::from_be_bytes([head[8], head[9], head[10], head[11]]));
    let line = event.to_json_line(ts);
    assert!(line.ends_with('\n') && !line[..line.len() - 1].contains('\n'));
    let value: serde_json::Value = serde_json::from_str(&line).expect("an audit line is JSON");
    assert_eq!(value["detail"], detail.as_str());
    assert_eq!(value["uid"], event.uid);
    assert_eq!(value["pid"], event.pid);
    assert_eq!(value["ts"], ts);
    assert!(json_escape(&detail).bytes().all(|b| b >= 0x20));
});
