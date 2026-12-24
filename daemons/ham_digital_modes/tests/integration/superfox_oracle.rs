// SPDX-License-Identifier: AGPL-3.0-or-later
//! Our SuperFox message symbols against WSJT-X's own packer (tools/sfox_oracle; test oracle only).
//! Set SFOX_ORACLE_DIR to the build output directory; the test is ignored by default and fails without it.
use ham_digital_modes::ftx::superfox_msg::{Body, Message};
use std::process::Command;

fn hounds(rr: &[&str], rp: &[(&str, i32)], text: Option<&str>, more: bool, sig: u32) -> Message {
    Message {
        fox: "KH1DX".into(),
        body: Body::Hounds {
            rr73: rr.iter().map(|s| s.to_string()).collect(),
            reports: rp.iter().map(|(c, r)| (c.to_string(), *r)).collect(),
            free_text: text.map(str::to_string),
        },
        more_cqs: more,
        signature: sig,
    }
}

fn oracle_line(m: &Message) -> (String, String) {
    match &m.body {
        Body::Hounds {
            rr73,
            reports,
            free_text,
        } => {
            let mut l = m.fox.clone();
            for c in rr73 {
                l += &format!(" {c}");
            }
            for (c, r) in reports {
                l += &format!(" {c} {r:+}");
            }
            (l, free_text.clone().unwrap_or_default())
        }
        Body::Cq { grid, free_text } => (
            format!("CQ {} {grid}", m.fox),
            free_text.clone().unwrap_or_default(),
        ),
    }
}

#[test]
#[ignore = "needs SFOX_ORACLE_DIR (tools/sfox_oracle/build.sh output)"]
// Tests [@ANCHOR: ftx_superfox_symbols]
// Tests [@ANCHOR: ftx_superfox_crc21]
fn superfox_symbols_match_wsjtx_sfox_pack() {
    let dir = std::env::var("SFOX_ORACLE_DIR").expect("set SFOX_ORACLE_DIR");
    let cases = [
        hounds(&["K1ABC"], &[], None, false, 0),
        hounds(&["K1ABC", "W9XYZ"], &[("G4AAA", -14)], None, true, 123_456),
        hounds(
            &["K1ABC", "W9XYZ", "G4AAA", "JA1ABC", "VK2ABC"],
            &[("N5AB", -18), ("W1AW", 12), ("K3LR", 0), ("DL1ABC", -5)],
            None,
            false,
            999_999,
        ),
        hounds(&["K1ABC"], &[("W9XYZ", -14)], Some("TNX QSL 73"), true, 42),
        hounds(&[], &[("W9XYZ", 3)], Some("UP 1 KHZ"), false, 7),
        Message {
            fox: "VP8PJ".into(),
            body: Body::Cq {
                grid: "GD18".into(),
                free_text: None,
            },
            more_cqs: false,
            signature: 0,
        },
        Message {
            fox: "3Y0J/B".into(),
            body: Body::Cq {
                grid: "JD15".into(),
                free_text: Some("UP 1 KHZ SPLIT".into()),
            },
            more_cqs: true,
            signature: 654_321,
        },
    ];
    for m in cases {
        let (line, text) = oracle_line(&m);
        let out = Command::new(format!("{dir}/sfox_pack"))
            .arg(&line)
            .arg(format!("    {:06}", m.signature))
            .arg(if m.more_cqs { "1" } else { "0" })
            .arg(&text)
            .output()
            .unwrap();
        let want: Vec<u8> = String::from_utf8(out.stdout)
            .unwrap()
            .split_whitespace()
            .map(|t| t.parse().unwrap())
            .collect();
        assert_eq!(want.len(), 50, "oracle refused {line:?}");
        assert_eq!(m.to_symbols().unwrap().to_vec(), want, "{m:?}");
    }
}
