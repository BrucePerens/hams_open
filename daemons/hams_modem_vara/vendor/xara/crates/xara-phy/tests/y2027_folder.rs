// SPDX-License-Identifier: AGPL-3.0-or-later
//! An operator's VARA 2027 table folder: checked against the published SHA-256 digests (NMS air interface specification,
//! Table 25) before it is loaded, and refused with a clear line when a file differs. Without a folder nothing changes.
use xara_phy::format::{FM_2027_DIGESTS, HF_2027_DIGESTS, load_optional_2027, verify_2027_files};

fn dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("xara-2027-folder-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn the_digest_tables_hold_the_published_names_and_64_hex_digits() {
    fn names<'a>(l: &[(&'a str, &str)]) -> Vec<&'a str> {
        l.iter().map(|(n, _)| *n).collect()
    }
    assert_eq!(names(&HF_2027_DIGESTS), ["Binary1.dat", "Binary2.dat", "Binary3.dat", "Mod1.dat", "Mod2.dat"]);
    assert_eq!(names(&FM_2027_DIGESTS), ["Binary1.dat", "Binary2.dat"]);
    for (_, d) in HF_2027_DIGESTS.iter().chain(&FM_2027_DIGESTS) {
        assert!(d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()), "{d}");
    }
}

#[test]
fn a_file_that_differs_is_refused_naming_the_file_and_both_digests() {
    let d = dir("wrong");
    for (n, _) in HF_2027_DIGESTS {
        std::fs::write(d.join(n), b"not VARA's file").unwrap();
    }
    let e = verify_2027_files(&d, false).unwrap_err();
    assert!(e.contains("Binary1.dat") && e.contains(HF_2027_DIGESTS[0].1) && e.contains("VARA HF 4.9.1"), "{e}");
    let e = verify_2027_files(&d, true).unwrap_err();
    assert!(e.contains("Binary1.dat") && e.contains(FM_2027_DIGESTS[0].1) && e.contains("VARA FM 4.4.1"), "{e}");
    // a missing file is an error too
    std::fs::remove_file(d.join("Mod2.dat")).unwrap();
    assert!(verify_2027_files(&d, false).unwrap_err().contains("Binary1.dat"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn without_a_folder_or_with_a_refused_one_the_2027_format_is_not_offered() {
    assert!(!load_optional_2027(None));
    assert!(!load_optional_2027(Some(std::path::Path::new("/nonexistent/vara"))));
    let d = dir("refused");
    for (n, _) in HF_2027_DIGESTS {
        std::fs::write(d.join(n), b"x").unwrap();
    }
    assert!(!load_optional_2027(Some(&d)));
    let _ = std::fs::remove_dir_all(&d);
}

/// With the real files (a VARA HF 4.9.1 folder in XARA_VARA_DIR) the digests match and the format is offered.
#[test]
fn a_real_vara_hf_491_folder_matches_the_published_digests() {
    let Some(vara) = std::env::var_os("XARA_VARA_DIR") else {
        eprintln!("XARA_VARA_DIR not set: skipping the real-file digest check");
        return;
    };
    let vara = std::path::PathBuf::from(vara);
    verify_2027_files(&vara, false).unwrap();
    assert!(load_optional_2027(Some(&vara)));
    assert!(xara_phy::hf::has_2027_tables());
}
