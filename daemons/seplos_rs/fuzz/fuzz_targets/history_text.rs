// SPDX-License-Identifier: AGPL-3.0-or-later
//! The stored history file, which a damaged disk or an old version can leave in any state. Nothing panics, including the views built
//! from what loaded; a loaded history serialises and loads again to the same text.
#![no_main]
use libfuzzer_sys::fuzz_target;
use seplos_rs::history::History;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let offset = i64::from(data.first().copied().unwrap_or(0)) * 900 - 43_200;
    let h = History::from_text(text, offset);
    let _ = h.periods(|d| format!("{:04}", d.year));
    let _ = h.periods(|d| format!("{:02}", d.month));
    let again = History::from_text(&h.to_text(), offset);
    assert_eq!(again.to_text(), h.to_text());
});
