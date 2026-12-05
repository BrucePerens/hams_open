//! Every decoder that takes over-the-air or KISS-client bytes, fed random and mutated input.
use std::panic::catch_unwind;
use xara_arq::compression::FilesReader;
use xara_arq::kiss::{self, Command, Reassembler};
use xara_arq::{ax25, cq, fm, hf};
use xara_phy::fm::frame::Record0;
use xara_phy::hf::level::Record;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

fn text(r: &mut Rng, n: usize) -> Vec<u8> {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 -!:#$%&'()*+,./;>}@=\r\n";
    (0..n).map(|_| A[r.next() as usize % A.len()]).collect()
}

fn guarded(name: &str, f: impl Fn(&mut Rng) + std::panic::RefUnwindSafe) {
    let mut seen = std::collections::BTreeMap::<String, u64>::new();
    for seed in 1..=20_000u64 {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        if let Err(e) = catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut r))) {
            let m = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
            seen.entry(m.unwrap_or_default()).or_insert(seed);
        }
    }
    assert!(seen.is_empty(), "{name}: {seen:#?}");
}

#[test]
fn air_decoders_do_not_panic() {
    guarded("ax25::decode / kiss::decode", |r| {
        let n = r.next() as usize % 120;
        let mut b = r.bytes(n);
        if !b.is_empty() {
            b[0] = [0x00, 0x08, 0x10, 0x18, 0x40, 0x48, 0x20, 0x21, 0x07, 0x0f][r.next() as usize % 10]
                | (r.next() as u8 & 7);
        }
        let _ = kiss::decode(&b);
        let _ = ax25::decode(&b);
    });
    guarded("Reassembler", |r| {
        let mut re = Reassembler::default();
        for _ in 0..40 {
            let level = Record::new(1 + r.next() as usize % 4).unwrap();
            let len = if r.next() % 4 == 0 { r.next() as usize % 300 } else { kiss::frame_len(level) };
            let _ = re.push(&r.bytes(len), level);
        }
    });
    guarded("FilesReader", |r| {
        let mut fr = FilesReader::default();
        for _ in 0..20 {
            let n = r.next() as usize % 200;
            let _ = fr.push(r.bytes(n));
        }
    });
    guarded("Record0::parse / Header::parse / hf frames::parse / cq::parse", |r| {
        let n = r.next() as usize % 80;
        let b = r.bytes(n);
        let _ = Record0::parse(&b);
        let _ = xara_phy::hf::frame::Header::parse(&b);
        let _ = hf::frames::parse(&b, r.next() as u8);
        let _ = cq::parse(&b);
    });
    guarded("fm broadcast", |r| {
        let n = r.next() as usize % 200;
        let _ = fm::broadcast::receive(&r.bytes(n));
        let n = r.next() as usize % 200;
        let _ = fm::broadcast::interpret(&r.bytes(n));
    });
}

#[test]
fn kiss_client_frames_do_not_panic() {
    guarded("ax25::encode / kiss::encode", |r| {
        let n = r.next() as usize % 120;
        let b = if r.next() % 2 == 0 { r.bytes(n) } else { text(r, n) };
        for cmd in [Command::Ax25, Command::Ax25Long, Command::Generic] {
            if let Ok(buf) = kiss::encode(cmd, &b) {
                let _ = kiss::fragments(&buf);
                let _ = kiss::decode(&buf.bytes);
            }
        }
    });
}

/// What a client can encode, a station on the other end must decode back to the same frame.
#[test]
fn ax25_round_trip() {
    let mut bad = Vec::new();
    let mut r = Rng(77);
    for _ in 0..3000 {
        let mut f = Vec::new();
        let digis = r.next() as usize % 3;
        let call = |r: &mut Rng| {
            let n = 3 + r.next() as usize % 4;
            let mut c = String::new();
            for _ in 0..n {
                c.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"[r.next() as usize % 36] as char);
            }
            (c, r.next() as u8 % 16)
        };
        for (i, (c, ssid)) in (0..2 + digis).map(|_| call(&mut r)).enumerate() {
            let mut a = [0x40u8; 7];
            for (o, ch) in a.iter_mut().zip(c.bytes()) {
                *o = ch << 1;
            }
            a[6] = 0x60 | (ssid << 1) | u8::from(i == 1 + digis);
            f.extend(a);
        }
        f.extend([0x03, 0xF0]);
        let n = r.next() as usize % 40;
        f.extend(text(&mut r, n).iter().filter(|&&c| c != b'\r' && c != b'\n'));
        if let Ok(b) = kiss::encode(Command::Ax25Long, &f) {
            if let Some((_, back)) = kiss::decode(&b.bytes) {
                if back != f {
                    bad.push((f.clone(), back));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} frames changed: first {:?}", bad.len(), bad.first());
}
