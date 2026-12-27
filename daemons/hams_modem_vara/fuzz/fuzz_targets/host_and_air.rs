// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a host program sends the modem's TCP ports (command lines, KISS bytes) and what arrives over the air (AX.25 and
//! generic KISS payloads, fragments, compressed text and file blocks): nothing panics.
#![no_main]
use libfuzzer_sys::fuzz_target;
use xara_arq::compression::FilesReader;
use xara_arq::kiss::{decode, Reassembler};
use xara_arq::textcomp::decompress;
use xara_host::command::parse;
use xara_host::kiss::Deframer;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    for line in text.split(['\r', '\n']) {
        let _ = parse(line);
    }
    let _ = Deframer::default().feed(data);
    let _ = decode(data);
    let _ = decompress(data);
    let mut files = FilesReader::default();
    let mut joined = Reassembler::default();
    for part in data.chunks(1 + data.first().map_or(0, |&b| usize::from(b))) {
        let _ = files.push(part.to_vec());
        let _ = joined.join(part, part.len().saturating_sub(1));
    }
});
