//! The command port takes whatever a client sends: random text, including non-ASCII, must not panic the parser.
use std::panic::catch_unwind;
use xara_host::command::parse;
use xara_host::response::{Response, shown_call};

#[test]
fn parse_never_panics() {
    let words = [
        "CONNECT",
        "MYCALL",
        "CQFRAME",
        "RETRIES",
        "TUNE",
        "DRIVELEVEL",
        "BW2300",
        "VIA",
        "N0CALL",
        "N0CALL-15",
        "&H",
        "&O",
        "1e5",
        "-",
        "+",
        ".",
        "D",
        "E",
        "é",
        "\u{3000}",
        "９",
        "0x",
        "99999999999999999999",
        "NaN",
        "inf",
        "?",
        "OFF",
        "",
    ];
    let mut s = 0x1234_5678_9abc_def1u64;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let mut bad = Vec::new();
    for _ in 0..300_000 {
        let n = 1 + next() % 6;
        let line: String = (0..n)
            .map(|_| words[next() as usize % words.len()])
            .collect::<Vec<_>>()
            .join(if next() % 4 == 0 { "" } else { " " });
        if catch_unwind(|| {
            let _ = parse(&line);
            let _ = shown_call(&line);
            let _ = Response::Line(line.clone()).to_string();
        })
        .is_err()
        {
            bad.push(line);
            if bad.len() > 5 {
                break;
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}
