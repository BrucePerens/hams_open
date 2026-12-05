use super::level::{Level, Record};
use crate::dat::{RecordTables, fm_tables};
use crate::decode::{FrameOut, decode_frame};
use crate::fec::{frame_bits, interleave, turbo_encode, whiten};
use crate::fm::level::FmBandwidth;
use crate::format::Format;
use crate::rnd::VbRnd;
use crate::seq;
use crate::turbo::Decoder;
use num_complex::Complex64;
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

pub const PHASOR_ROWS: usize = 201;
pub const BINS: usize = 128;

pub type Phasors = Vec<[Complex64; PHASOR_ROWS]>;

static NARROW: OnceLock<Vec<RecordTables>> = OnceLock::new();
static WIDE: OnceLock<Vec<RecordTables>> = OnceLock::new();
static WHITE: LazyLock<Vec<u8>> = LazyLock::new(|| seq::whitening(seq::FM_SEED));

/// Narrow and wide tables, and what the codebooks add to call keys for the seed and for the skip count.
type Set2027 = ([Vec<RecordTables>; 2], (u32, u32));
static FM_2027: OnceLock<Set2027> = OnceLock::new();

static DEFAULT_2027: AtomicBool = AtomicBool::new(false);

/// Load VARA FM 4.4.1's 2027 table set, read from `Binary1.dat` (narrow) and `Binary2.dat` (wide) in `vara_dir`, for
/// objects built with `Format::Y2027`.  Its tables are not generated from a seed.  `vara_dir` can also hold an FM named
/// keying (`crate::keying`).  The FM phase scramble is left as is: no date gate on it has been found.
pub fn load_2027_tables(vara_dir: &std::path::Path) -> Result<(), String> {
    let shifts = crate::keying::read_info(vara_dir, true)?
        .map_or((crate::fm::ctrl::KEY_SHIFT_2027, crate::fm::ctrl::SKIP_SHIFT_2027), |i| {
            (i.seed_offset, i.skip_offset)
        });
    let load = |bw, name: &str| {
        let p = vara_dir.join(name);
        let raw = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        crate::dat::parse_fm_dat(bw, &raw, true).map_err(|e| format!("{name}: {e}"))
    };
    let set = [load(FmBandwidth::Narrow, "Binary1.dat")?, load(FmBandwidth::Wide, "Binary2.dat")?];
    FM_2027.set((set, shifts)).map_err(|_| "2027 tables already loaded".to_string())
}

/// Load the 2027 set and make it the default for objects built without a `Format` (the whole process speaks it).
pub fn use_2027_tables(vara_dir: &std::path::Path) -> Result<(), String> {
    load_2027_tables(vara_dir)?;
    DEFAULT_2027.store(true, Ordering::Relaxed);
    Ok(())
}

/// True once the 2027 set is loaded, so objects can be built with `Format::Y2027`.
pub fn has_2027_tables() -> bool {
    FM_2027.get().is_some()
}

/// True once `use_2027_tables` has made the 2027 set the process default.
pub fn uses_2027_tables() -> bool {
    DEFAULT_2027.load(Ordering::Relaxed)
}

pub fn default_format() -> Format {
    if uses_2027_tables() { Format::Y2027 } else { Format::Legacy }
}

/// What the control codebooks add to call keys, for the seed and for the skip count: (0, 0) on the legacy format.
pub fn key_shifts() -> (u32, u32) {
    key_shifts_in(default_format())
}

/// `key_shifts` of format `fmt`.  2027 needs no table files for this: without a loaded set it is VARA FM 4.4.1's.
pub fn key_shifts_in(fmt: Format) -> (u32, u32) {
    match fmt {
        Format::Legacy => (0, 0),
        Format::Y2027 => {
            FM_2027.get().map_or((crate::fm::ctrl::KEY_SHIFT_2027, crate::fm::ctrl::SKIP_SHIFT_2027), |&(_, k)| k)
        }
    }
}

pub fn tables(bw: FmBandwidth) -> &'static [RecordTables] {
    tables_in(bw, default_format())
}

pub fn tables_in(bw: FmBandwidth, fmt: Format) -> &'static [RecordTables] {
    if fmt == Format::Y2027 {
        let (s, _) = FM_2027.get().expect("Format::Y2027 needs fm::code::load_2027_tables first");
        return &s[bw as usize];
    }
    match bw {
        FmBandwidth::Narrow => NARROW.get_or_init(|| fm_tables(bw)),
        FmBandwidth::Wide => WIDE.get_or_init(|| fm_tables(bw)),
    }
}

pub fn whitening() -> &'static [u8] {
    &WHITE
}

pub fn warm() {
    for bw in [FmBandwidth::Narrow, FmBandwidth::Wide] {
        tables(bw);
    }
    whitening();
}

pub fn phase_indices(key: Option<u32>) -> Vec<[u8; PHASOR_ROWS]> {
    let mut r = match key {
        None => VbRnd::stream(seq::FM_SEED),
        Some(k) => {
            let mut r = VbRnd::new();
            r.seed_rnd(k);
            r
        }
    };
    (0..BINS).map(|_| std::array::from_fn(|_| r.rand_int(32) as u8)).collect()
}

pub fn phasors(key: Option<u32>) -> Arc<Phasors> {
    static CACHE: Mutex<Vec<(Option<u32>, Arc<Phasors>)>> = Mutex::new(Vec::new());
    let mut c = CACHE.lock().unwrap();
    if let Some((_, p)) = c.iter().find(|(k, _)| *k == key) {
        return p.clone();
    }
    let p: Arc<Phasors> = Arc::new(
        phase_indices(key).iter().map(|r| r.map(|d| Complex64::from_polar(1.0, PI * f64::from(d) / 15.0))).collect(),
    );
    if c.len() >= 8 {
        c.remove(0);
    }
    c.push((key, p.clone()));
    p
}

pub const fn record_key(record: Record, key: u32) -> Option<u32> {
    if record.keyed() { Some(key) } else { None }
}

pub struct Codec {
    pub bw: FmBandwidth,
    pub format: Format,
    turbo: Decoder,
    pub early: bool,
}

impl Codec {
    pub fn new(bw: FmBandwidth) -> Self {
        Self::with_format(bw, default_format())
    }

    pub fn with_format(bw: FmBandwidth, format: Format) -> Self {
        Self { bw, format, turbo: Decoder::default(), early: true }
    }

    pub fn level(&self, record: Record) -> Level {
        self.bw.level(record)
    }

    pub fn tables(&self, record: Record) -> &'static RecordTables {
        &tables_in(self.bw, self.format)[record.index()]
    }

    pub fn encode(&self, record: Record, frame: &[u8]) -> Vec<u8> {
        encode_in(self.bw, self.format, record, frame)
    }

    pub fn decode(&self, record: Record, llr_tx: &[f64]) -> FrameOut {
        let l = self.level(record);
        let shape = (l.layout.k as usize, l.n(), l.puncture_period() as usize);
        decode_frame(&self.turbo, self.tables(record), shape, whitening(), self.early, llr_tx)
    }
}

pub fn encode(bw: FmBandwidth, record: Record, frame: &[u8]) -> Vec<u8> {
    encode_in(bw, default_format(), record, frame)
}

pub fn encode_in(bw: FmBandwidth, fmt: Format, record: Record, frame: &[u8]) -> Vec<u8> {
    let l = bw.level(record);
    let t = &tables_in(bw, fmt)[record.index()];
    let mut info = frame_bits(frame, l.layout.k as usize);
    whiten(&mut info, whitening());
    interleave(&turbo_encode(&info, &t.turbo, l.puncture_period(), l.n()), &t.chan)
}
