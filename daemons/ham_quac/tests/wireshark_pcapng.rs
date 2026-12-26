//! The pcapng writer of the Wireshark sample captures (`wireshark/samples/pcapng.rs`).
#![allow(clippy::unwrap_used)]
#[path = "../../../wireshark/samples/pcapng.rs"]
mod pcapng;

// [@ANCHOR: test_wireshark_pcapng_blocks]
// Tests [@ANCHOR: wireshark_pcapng_block]
// Tests [@ANCHOR: wireshark_pcapng_option]
// Tests [@ANCHOR: wireshark_pcapng_new]
// Tests [@ANCHOR: wireshark_pcapng_udp]
// Tests [@ANCHOR: wireshark_pcapng_save]
#[test]
fn a_capture_is_a_run_of_whole_blocks_ending_in_the_datagram() {
    let mut cap = pcapng::Capture::new("K1ABC", "test");
    cap.udp(1, 1000, 2, 8443, b"cq");
    let path = std::env::temp_dir().join(format!("hams-pcapng-{}", std::process::id()));
    cap.save(path.to_str().unwrap()).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let (mut at, mut kinds) = (0, Vec::new());
    while at < bytes.len() {
        let len = word(at + 4);
        assert_eq!((len % 4, word(at + len - 4)), (0, len));
        kinds.push(word(at));
        at += len;
    }
    assert_eq!(kinds, [0x0A0D_0D0A, 1, 6]);
    assert!(bytes.windows(5).any(|w| w == b"K1ABC"));
    // the last block: the datagram, padded to four bytes, then the length
    assert_eq!(&bytes[bytes.len() - 8..bytes.len() - 4], b"cq\0\0");
}
