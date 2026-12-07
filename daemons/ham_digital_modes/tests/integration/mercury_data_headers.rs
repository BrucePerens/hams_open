// SPDX-License-Identifier: AGPL-3.0-or-later
//! Every Mercury data table names its licence on its first line: the tables taken from codec2 keep codec2's LGPL-2.1-only, the
//! ones from Mercury are AGPL-3.0-or-later with the 17 USC 102(b) note.

use std::path::Path;

// Tests [@ANCHOR: mercury_data_headers]
#[test]
fn mercury_data_tables_carry_their_licence() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/mercury/data");
    let mut seen = 0;
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&p).unwrap();
        let first = text.lines().next().unwrap_or("");
        let from_codec2 = name == "mercury_ofdm_filters.txt"
            || (name.starts_with("mercury_ofdm_H") && !name.contains("IRA"))
            || name.starts_with("mercury_ofdm_HRA");
        let want = if from_codec2 {
            "# SPDX-License-Identifier: LGPL-2.1-only"
        } else {
            "# SPDX-License-Identifier: AGPL-3.0-or-later"
        };
        assert_eq!(first, want, "{name}");
        if !from_codec2 {
            assert!(
                text.contains("102(b)"),
                "{name}: missing the 17 USC 102(b) note"
            );
        }
        seen += 1;
    }
    assert_eq!(seen, 14);
}
