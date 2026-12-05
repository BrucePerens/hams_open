// SPDX-License-Identifier: AGPL-3.0-or-later
//! Every `docs/<dir>/MERCURY_*.md` the Mercury sources, tables and stories name must exist (the specs live in `docs/references/`).

use std::path::Path;

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

// Tests [@ANCHOR: mercury_doc_refs_resolve]
#[test]
fn mercury_spec_references_resolve() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    walk(&root.join("src/mercury"), &mut files);
    walk(&root.join("docs/stories"), &mut files);
    let mut missing = Vec::new();
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        for (i, _) in text.match_indices("docs/") {
            let rest = &text[i..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || "/_.-".contains(c)))
                .unwrap_or(rest.len());
            let path = rest[..end].trim_end_matches('.');
            if path.contains("/MERCURY_") && !root.join(path).exists() {
                missing.push(format!("{}: {path}", f.display()));
            }
        }
    }
    assert!(missing.is_empty(), "dangling spec references: {missing:?}");
}
