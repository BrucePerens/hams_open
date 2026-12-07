pub mod ctrl;
pub mod frame;
pub mod fsk;
pub mod level;
pub mod ofdm;
pub mod psk;
pub mod rx;
pub mod tx;

use crate::dat::{RecordTables, hf_tables, parse_hf_dat};
use crate::format::Format;
use crate::seq;
use level::Bandwidth;
use num_complex::Complex64;
use std::f64::consts::PI;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, OnceLock};

type Phasors = Vec<Vec<Complex64>>;

static TABLES: [OnceLock<Vec<RecordTables>>; 4] = [OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new()];
static WHITE: LazyLock<Vec<u8>> = LazyLock::new(|| seq::whitening(seq::HF_SEED));
static SAT_WHITE: LazyLock<Vec<u8>> = LazyLock::new(|| seq::whitening(seq::SAT_SEED));
static SAT_PSK_PHASORS: LazyLock<Phasors> = LazyLock::new(|| phasors(seq::psk_phasor_index(seq::SAT_SEED)));
static SAT_OFDM_PHASORS: LazyLock<Phasors> = LazyLock::new(|| phasors(seq::ofdm_phasor_index(seq::SAT_SEED)));
static PSK_PHASORS: OnceLock<Phasors> = OnceLock::new();
static OFDM_PHASORS: OnceLock<Phasors> = OnceLock::new();

/// VARA HF 4.9.1's table set for 2027 on (it switches on `Year(Now) >= 2027`).  Its tables are
/// not generated from a seed, so they are read from a VARA install rather than shipped.
struct Set2027 {
    tables: [Vec<RecordTables>; 3],
    psk: Phasors,
    ofdm: Phasors,
    /// Added to every call key the control codebooks are seeded with: VARA's 687, or a named keying's own.
    key_shift: u32,
    /// VARA's own set also shifts the constant seeds (CQ, unproto); a named keying leaves them as they are.
    shift_constants: bool,
}
static SET_2027: OnceLock<Set2027> = OnceLock::new();
/// Whether objects built without an explicit `Format` use the 2027 set (`use_2027_tables`).
static DEFAULT_2027: AtomicBool = AtomicBool::new(false);

/// Load the 2027 table set, read from VARA HF 4.9.1's `Mod1.dat`, `Mod2.dat` and `Binary1-3.dat` in `vara_dir`, or a
/// named keying (`crate::keying`) in the same layout, for objects built with `Format::Y2027`.  Loads once per process.
pub fn load_2027_tables(vara_dir: &Path) -> Result<(), String> {
    let info = crate::keying::read_info(vara_dir, false)?;
    let key_shift = info.map_or(ctrl::KEY_SHIFT_2027, |i| i.seed_offset);
    let read = |name: &str, len: Option<usize>| -> Result<Vec<u8>, String> {
        let p = vara_dir.join(name);
        let b = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        match len {
            Some(n) if b.len() != n => Err(format!("{}: {} bytes, expected {n}", p.display(), b.len())),
            _ => Ok(b),
        }
    };
    let ofdm = read("Mod1.dat", Some(seq::OFDM_BINS * seq::OFDM_SYMBOLS))?;
    let psk = read("Mod2.dat", Some(seq::PSK_CARRIERS * seq::PSK_SYMBOLS))?;
    let mut tables: [Vec<RecordTables>; 3] = Default::default();
    for (bw, file) in
        [(Bandwidth::Hz500, "Binary1.dat"), (Bandwidth::Hz2300, "Binary2.dat"), (Bandwidth::Hz2750, "Binary3.dat")]
    {
        tables[bw as usize] = parse_hf_dat(bw, &read(file, None)?, true).map_err(|e| format!("{file}: {e}"))?;
    }
    let set = Set2027 {
        tables,
        psk: phasors(seq::psk_layout(psk.into_iter())),
        ofdm: phasors(seq::ofdm_layout(ofdm.into_iter())),
        key_shift,
        shift_constants: info.is_none(),
    };
    SET_2027.set(set).map_err(|_| "2027 tables already loaded".to_string())
}

/// Load the 2027 set (`load_2027_tables`) and make it the default for objects built without a `Format`: the whole
/// process speaks it, as upstream's `--tables 2027` and named keyings do.
pub fn use_2027_tables(vara_dir: &Path) -> Result<(), String> {
    load_2027_tables(vara_dir)?;
    DEFAULT_2027.store(true, Ordering::Relaxed);
    Ok(())
}

/// True once the 2027 set is loaded, so objects can be built with `Format::Y2027`.
pub fn has_2027_tables() -> bool {
    SET_2027.get().is_some()
}

/// True once `use_2027_tables` has made the 2027 set the process default.
pub fn uses_2027_tables() -> bool {
    DEFAULT_2027.load(Ordering::Relaxed)
}

/// The format of objects built without an explicit one.
pub fn default_format() -> Format {
    if uses_2027_tables() { Format::Y2027 } else { Format::Legacy }
}

fn set_2027(fmt: Format, bw: Bandwidth) -> Option<&'static Set2027> {
    match fmt {
        _ if bw == Bandwidth::Sat => None,
        Format::Legacy => None,
        Format::Y2027 => Some(SET_2027.get().expect("Format::Y2027 needs hf::load_2027_tables first")),
    }
}

/// What the control codebooks add to call keys: 0 on the legacy format.
pub fn key_shift() -> u32 {
    key_shift_in(default_format())
}

/// The call-key shift of `fmt`'s control codebooks.  2027 needs no table files for this: without a loaded set it is
/// VARA HF 4.9.1's 687.
pub fn key_shift_in(fmt: Format) -> u32 {
    match fmt {
        Format::Legacy => 0,
        Format::Y2027 => SET_2027.get().map_or(ctrl::KEY_SHIFT_2027, |s| s.key_shift),
    }
}

/// What `fmt`'s control codebooks add to their constant seeds (CQ, unproto): VARA HF 4.9.1 re-seeds everything with
/// seed_2027 (NMS air-interface spec, Table 13); a named keying shifts call keys only.
pub fn constant_shift_in(fmt: Format) -> u32 {
    match (fmt, SET_2027.get()) {
        (Format::Legacy, _) => 0,
        (Format::Y2027, Some(s)) if !s.shift_constants => 0,
        (Format::Y2027, _) => ctrl::KEY_SHIFT_2027,
    }
}

fn phasors<const N: usize>(idx: Vec<[u8; N]>) -> Phasors {
    idx.iter()
        .map(|r| r.iter().map(|&d| Complex64::from_polar(1.0, 2.0 * PI * f64::from(d) / 128.0)).collect())
        .collect()
}

pub fn tables(bw: Bandwidth) -> &'static [RecordTables] {
    tables_in(bw, default_format())
}

/// `bw`'s tables in format `fmt` (SAT has one format).
pub fn tables_in(bw: Bandwidth, fmt: Format) -> &'static [RecordTables] {
    match set_2027(fmt, bw) {
        Some(s) => &s.tables[bw as usize],
        None => TABLES[bw as usize].get_or_init(|| hf_tables(bw)),
    }
}

/// VARA SAT whitens its data frames with its own Rnd stream (seed 414; lab recordings, 2026-11-18).
pub fn whitening(bw: Bandwidth) -> &'static [u8] {
    if bw == Bandwidth::Sat { &SAT_WHITE } else { &WHITE }
}

pub fn warm(bw: Bandwidth) {
    tables(bw);
    whitening(bw);
    psk_phasors(bw);
    ofdm_phasors(bw);
}

/// VARA SAT draws its PSK training symbols from its whitening stream (seed 414), as HF does from 292; the 2027
/// set (VARA HF 4.9.1) replaces HF's, not SAT's.
pub fn psk_phasors(bw: Bandwidth) -> &'static [Vec<Complex64>] {
    psk_phasors_in(bw, default_format())
}

pub fn psk_phasors_in(bw: Bandwidth, fmt: Format) -> &'static [Vec<Complex64>] {
    match set_2027(fmt, bw) {
        _ if bw == Bandwidth::Sat => &SAT_PSK_PHASORS,
        Some(s) => &s.psk,
        None => PSK_PHASORS.get_or_init(|| phasors(seq::psk_phasor_index(seq::HF_SEED))),
    }
}

/// SAT's OFDM training symbols, from seed 414 as its PSK ones are (by analogy; not yet seen on air).
pub fn ofdm_phasors(bw: Bandwidth) -> &'static [Vec<Complex64>] {
    ofdm_phasors_in(bw, default_format())
}

pub fn ofdm_phasors_in(bw: Bandwidth, fmt: Format) -> &'static [Vec<Complex64>] {
    match set_2027(fmt, bw) {
        _ if bw == Bandwidth::Sat => &SAT_OFDM_PHASORS,
        Some(s) => &s.ofdm,
        None => OFDM_PHASORS.get_or_init(|| phasors(seq::ofdm_phasor_index(seq::HF_SEED))),
    }
}
