<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
# Mercury MFSK floor mode, CALL/ACCEPT frames and tone patterns

Part of the Mercury-compatible modem, `ham_digital_modes::mercury` (`mercury_modem.md` is the overview).

## Mercury MFSK floor mode (`src/mercury/mfsk.rs`, `examples/mercury_mfsk_tool.rs`)

Written from `docs/references/MERCURY_PROTOCOL_SPEC.md`; samples in and out, no audio device, no PTT. `tools/mercury_oracle/diff.py` runs a real Mercury beside it (FIFO audio, `-P none`, in `unshare -rn`) and counts differences. Tests: `src/mercury/mfsk_tests.rs`.

## `crc16` [@ANCHOR: mercury_mfsk_crc16]

The frame check: CRC-CCITT, initial 0xFFFF, no reflection, no final XOR.

## `make_frame`, `frame_ok` [@ANCHOR: mercury_mfsk_make_frame] [@ANCHOR: mercury_mfsk_frame_ok]

The 100 byte modem frame: 98 payload bytes (zero padded) and the CRC, big-endian, XORed with the session seed (0 is plain). `frame_ok` checks it with a seed.

## `interleaver` [@ANCHOR: mercury_mfsk_interleaver]

The fixed 1600 slot permutation (xorshift64 Fisher-Yates); slot `t` carries coded bit `perm[t]`.

## `Ldpc::encode` [@ANCHOR: mercury_mfsk_ldpc_encode]

Systematic encoder for the rate 1/2, N=1600 code from `data/mercury_ldpc_8_16.txt`: parity accumulates down the checks.

## `Ldpc::decode` [@ANCHOR: mercury_mfsk_ldpc_decode]

Normalised min-sum (0.75), stops when every check holds; `None` when it does not converge.

## `modulate` [@ANCHOR: mercury_mfsk_modulate]

The whole burst for a frame: 4 preamble symbols, 320 data symbols (5 bits each, Gray, hop 13), 4 postamble symbols, 8000 Hz, cross-faded, centred on 1500 Hz. Equal to Mercury's output to within a rounding error.

## `pattern` [@ANCHOR: mercury_mfsk_pattern]

The 16 symbol ACK, BREAK or HAIL burst of an 8 tone list.

## `demodulate` [@ANCHOR: mercury_mfsk_demodulate]

Finds a burst (preamble and postamble correlated together, then refined on the data symbols' tone peaks) at up to +-94 Hz dial offset, reads soft bits, decodes, and accepts the frame only if its CRC holds with the seed (or plain). Decodes to about -12 dB SNR in 3 kHz.

## Mercury CALL and ACCEPT frames (`src/mercury/connect.rs`)

The callsign coder, the callsign check and the 14 byte CALL and ACCEPT frames (`docs/references/MERCURY_SPEC_CONNECT.md`). Tests: `src/mercury/connect_tests.rs`; `diff.py` checks them against Mercury.

## `bw_token` [@ANCHOR: mercury_connect_bw_token]

500, 2300 and 2750 Hz map to the tokens 1, 2 and 3; other bandwidths have none.

## `callsign_crc` [@ANCHOR: mercury_connect_callsign_crc]

CRC-16 of the upper-cased callsign, sent little-endian.

## `arith_encode`, `arith_decode` [@ANCHOR: mercury_connect_arith_encode] [@ANCHOR: mercury_connect_arith_decode]

The uniform-model arithmetic coder over `A-Z 0-9 -` and an end symbol; decode returns what it has if the data ends mid-callsign.

## `build_call` [@ANCHOR: mercury_connect_build_call]

The CALL frame: session, check of the called station, coded caller; refused when the coded caller does not fit 10 bytes.

## `build_accept` [@ANCHOR: mercury_connect_build_accept]

The ACCEPT frame: session with the high bit, both callsign checks, nonce, start rung, control-deaf flag, SNR byte.

## `parse` [@ANCHOR: mercury_connect_parse]

Reads a CALL or ACCEPT; rejects other types, minors below 2, unknown bandwidths and an ACCEPT with reserved bits set.
## `Ldpc::new` [@ANCHOR: mercury_mfsk_ldpc_new]

Reads the code graph from `data/mercury_ldpc_8_16.txt`.

## `Synth::new` [@ANCHOR: mercury_mfsk_synth_new]

Starts a burst synthesiser: the raised-cosine ramp and the carrier table (period 1024 samples).

## `Synth::symbol` [@ANCHOR: mercury_mfsk_synth_symbol]

Adds one symbol (one lit tone) with its guard, the cross-fade into the previous symbol and the carrier.

## `gray_to_binary` [@ANCHOR: mercury_mfsk_gray_to_binary]

Gray code to tone index.

## `data_tones` [@ANCHOR: mercury_mfsk_data_tones]

The tone of each of the 320 data symbols for a frame: encode, interleave, 5 bits a symbol, Gray, hop.

## `probe_table` [@ANCHOR: mercury_mfsk_probe_table]

Cosine and sine of every tone at every searched half-bin offset over one 256 sample window, built once.

## `ProbeTable` [@ANCHOR: mercury_mfsk_probe_table_type]

**Purpose.** The type `probe_table` returns and caches: `Vec<Vec<(f64, f64)>>`. **Fields.** The outer vector has one row for each (tone, offset) pair, tone-major: row `tone * (2 * hb_range + 1) + (offset + hb_range)` for the geometry's `hb_range`; each row holds one (cosine, sine) pair for each of the `nfft` (256) samples of the window, at the tone's frequency shifted by that many half-bin steps. **Arguments and return.** It is a plain alias with no constructor of its own: `probe_table` builds one per geometry (three geometries, each built once and kept for the process's life) and `corr` indexes it. **Errors.** None; a row index outside the table would panic, and `corr` computes the index only from the tone and offset ranges the geometry allows. **Special concerns.** It is large (tones times offsets times 256 pairs), which is why it is built once instead of per window.

## `corr` [@ANCHOR: mercury_mfsk_corr]

Complex correlation of a 256 sample window with a tone at an offset.

## `sync_metric` [@ANCHOR: mercury_mfsk_sync_metric]

Share of the window energy at the expected tone, averaged over a known tone sequence.

## `find_syncs` [@ANCHOR: mercury_mfsk_find_syncs]

Candidate burst starts from the preamble and postamble scored together, best first.

## `bandpass_taps` [@ANCHOR: mercury_mfsk_bandpass_taps]

The receiver's 127 tap band-pass of a geometry (900 to 2100 Hz at the floor, 400 to 2600 Hz at MFSK2K), built once each; `snr3k` takes the band's equivalent noise bandwidth from it.

## `snr3k` [@ANCHOR: mercury_mfsk_snr3k]

The SNR in 3 kHz of a burst that decoded, from what it carried: the frame's tones are known, so each data symbol's tone energy is measured at a dial offset searched to 0.5 Hz and a timing searched to one sample. The rest of each window's energy is the noise the band-pass let through, referred from the band's equivalent noise bandwidth to 3 kHz, with the tone's own bin of noise taken out. On white noise it reads within 0.2 dB from -10 to +30 dB (38 at 40). Mercury estimates it from the strongest tone bin against the bins outside the tones, with a fitted -1.3 dB; the two agree in definition (signal power over noise in 3 kHz).

## `bandpass` [@ANCHOR: mercury_mfsk_bandpass]

Zero-phase 900 to 2100 Hz FIR in front of sync and demodulation.

## `data_peakiness` [@ANCHOR: mercury_mfsk_data_peakiness]

Share of 48 data symbols energy in their strongest tone: aligns timing and frequency.

## `refine` [@ANCHOR: mercury_mfsk_refine]

Improves a candidate start (+-48 samples) and offset (+-1 half-bin) with the data peakiness.

## `data_llrs` [@ANCHOR: mercury_mfsk_data_llrs]

Soft bits of the 320 data symbols (positive favours 0, clamped to +-5).

## `Geom` [@ANCHOR: mercury_mfsk_geom]

**Purpose.** One geometry of the MFSK burst (spec sections 3.1, 3.6 and 3.7): `FLOOR` (Nfft 256, 13.12 s), `W2` (MFSK2K, Mercury's MFSK_W2, level 1 of the BW2300 and BW2750 ladders: Nfft 128, 62.5 Hz tones from 531.25 to 2468.75 Hz, 6.56 s) and `N500` (MFSK500, Mercury's MFSK_N32, the 500 Hz floor: Nfft 512, 15.625 Hz tones from 1257.8 to 1742.2 Hz, 26.24 s). Frame, code, interleaver and tone lists are the same in all three; patterns go in the session floor's geometry (`FLOOR` or `N500`), never `W2`. Derives `Debug`, `PartialEq`.

**Definition.** `pub struct Geom` in `daemons/ham_digital_modes/src/mercury/mfsk.rs`; the three values are the constants `FLOOR`, `W2` and `N500`.

| Field | Type | Meaning |
|---|---|---|
| `name` | `&'static str` | Mercury's name of the mode: `MFSK`, `MFSK2K` or `MFSK500`. |
| `nfft` | `usize` | The FFT size: 256, 128 or 512 (bins of 31.25, 62.5 or 15.625 Hz). |
| `fc` | `f64` | The carrier in Hz, half a bin below 1500 Hz: 1484.375, 1468.75 or 1492.1875. |
| `hb_range` | `i32` | Private. Dial offsets the receiver searches, in steps of `hb_hz` either side: 7, 6 or 12 (+-109, +-94 or +-94 Hz). |
| `hb_hz` | `f64` | Private. One step of the dial search: 15.625 Hz at the floor and MFSK2K (a half and a quarter bin), 7.8125 Hz (a half bin) at MFSK500. |
| `band` | `(f64, f64)` | Private. The receiver's band-pass in Hz: 900 to 2100, 400 to 2600 or 1100 to 1900. |

**Notes.** Constants; nothing to own or share.

## `Geom::index` [@ANCHOR: mercury_mfsk_geom_index]

Which geometry this is (0 the floor, 1 MFSK2K, 2 MFSK500), the slot of its probe and band-pass tables.

## `Geom::guard` [@ANCHOR: mercury_mfsk_geom_guard]

The guard: a quarter of the FFT (64 samples at the floor, 32 at MFSK2K, where the 32 sample cross-fade fills it, 128 at MFSK500).

## `Geom::sym` [@ANCHOR: mercury_mfsk_geom_sym]

Samples in a symbol, guard included: 320 at the floor, 160 at MFSK2K, 640 at MFSK500.

## `Geom::burst_samples` [@ANCHOR: mercury_mfsk_geom_burst_samples]

Samples in a burst of 328 symbols: 104 960 at the floor, 52 480 at MFSK2K, 209 920 at MFSK500.

## `modulate_in` [@ANCHOR: mercury_mfsk_modulate_in]

`modulate` in a given geometry; `modulate` is the floor's.

## `demodulate_in` [@ANCHOR: mercury_mfsk_demodulate_in]

`demodulate` in a given geometry; `demodulate` is the floor's. The dial search is +-109 Hz at the floor and +-94 Hz at MFSK2K, in 15.625 Hz steps, and +-94 Hz in 7.8125 Hz steps at MFSK500.

## `tone_hz` [@ANCHOR: mercury_mfsk_tone_hz]

Audio frequency of a tone in a geometry at a dial search step: the carrier plus (16 - t) bins, so tone 0 is the highest.

## `write_s32` [@ANCHOR: mercury_mfsk_tool_write_s32]

Writes a burst as mono s32 little-endian, with leading silence.

## `main` [@ANCHOR: mercury_mfsk_tool_main]

The oracle tool: mod, modpat, demod for `tools/mercury_oracle/diff.py`. Exit status 0 when done, 1 when a decode found no frame, 2 on a bad command line (with `mercury-mfsk-tool: <error>` and the usage on stderr); it never panics on its input.

## `geom_of` [@ANCHOR: mercury_mfsk_tool_geom_of]

The geometry a command's name selects: a `2k` suffix MFSK2K, a `500` suffix MFSK500 (`mod500`, `demod500`, `modpat500`, `detect500`), otherwise the floor.

## `run` [@ANCHOR: mercury_mfsk_tool_run]

One command of the tool. `Ok(true)` done, `Ok(false)` nothing decoded, `Err` with the message for bad input: a missing argument, bad hex, a number that does not parse, an unknown mode, a file that cannot be read or written, or a CALL/ACCEPT that cannot be built.

## `hex` [@ANCHOR: mercury_mfsk_tool_hex]

Bytes from an even number of hex digits; anything else is an error naming the text.

## `lead` [@ANCHOR: mercury_mfsk_tool_lead]

The optional LEAD_S argument (seconds of silence before the burst, 0 to 3600) as samples at 8000 Hz; absent is 0.

## `session_lists` [@ANCHOR: mercury_mfsk_tool_session_lists]

The session ACK and BREAK lists of an optional KEY argument (the session seed); an error when it is not a number.

## `Lists` [@ANCHOR: mercury_mfsk_tool_lists_type]

**Purpose.** The type `session_lists` returns inside its `Option`: a pair `([usize; 8], [usize; 8])` of the session's ACK list and its BREAK list. **Fields.** The first array is the ACK list and the second the BREAK list; each holds eight tone numbers, the tones the pattern modes (`modpat`, `detect`) send or listen for in place of the fixed `ACK_TONES` and `BREAK_TONES`. **Arguments and return.** It is a plain tuple alias with no constructor; `mercury_patterns::session_patterns(key)` makes it, and `session_lists` hands it back, or `None` when no KEY was given or the key has none (the callers then use the fixed lists). **Errors.** None of its own; a KEY that is not a number is the error of `session_lists`.


## `bw_from_token` [@ANCHOR: mercury_connect_bw_from_token]

Bandwidth in Hz of a token; 0 is none.

## `header` [@ANCHOR: mercury_connect_header]

The framer byte of a CALL or ACCEPT: type 6, minor 2, bandwidth token, MFSK-only bit.

## `BitWriter::bit` [@ANCHOR: mercury_connect_bitwriter_bit]

Appends one bit, most significant first.

## `BitWriter::bit_and_pending` [@ANCHOR: mercury_connect_bitwriter_pending]

Emits a bit and then the pending opposite bits of the arithmetic coder.


## Mercury tone patterns (`src/mercury/patterns.rs`)

NAV classes, directed HAIL, session-bound ACK/BREAK lists and the session seed (`docs/references/MERCURY_SPEC_PATTERNS.md`). Tests: `src/mercury/patterns_tests.rs`.

## `pattern_from_tones` [@ANCHOR: mercury_mfsk_pattern_from_tones]

A burst of one tone per symbol in a geometry, as the patterns and the hail use.

## `pattern_in` [@ANCHOR: mercury_mfsk_pattern_in]

An ACK, BREAK or HAIL pattern burst in a geometry: the session floor's (`FLOOR`, or `N500` in a session on the 500 Hz floor); `pattern` is the floor's.

## `corr_at` [@ANCHOR: mercury_mfsk_corr_at]

Correlation of a geometry's window with a tone.

## `bandpass_f64` [@ANCHOR: mercury_mfsk_bandpass_f64]

Public entry of a geometry's tone band-pass.

## `nav_tones` [@ANCHOR: mercury_patterns_nav_tones]

The twelve NAV tone lists from the data file.

## `nav_class_ms` [@ANCHOR: mercury_patterns_nav_class_ms]

Keydown length a NAV class covers (2 s to 32 s).

## `nav_class_for_ms` [@ANCHOR: mercury_patterns_nav_class_for_ms]

Smallest NAV class covering a time.

## `hail_directed_tones` [@ANCHOR: mercury_patterns_hail_directed]

The 20 tones of a directed HAIL: global HAIL then 4 from the callsign hash (FNV-1a).

## `hail_directed_burst` [@ANCHOR: mercury_patterns_hail_directed_burst]

The audio of a directed HAIL.

## `tone_burst` [@ANCHOR: mercury_patterns_tone_burst]

A burst from explicit tones.

## `expand` [@ANCHOR: mercury_patterns_expand]

The 16 symbol tone sequence of an 8 tone list.

## `xmatch` [@ANCHOR: mercury_patterns_xmatch]

Most symbols two sequences agree on at any shift.

## `session_patterns` [@ANCHOR: mercury_patterns_session]

Session-bound ACK and BREAK lists from a 32 bit key (seeded search).

## `session_seed` [@ANCHOR: mercury_patterns_session_seed]

The 16 bit session seed from session id, nonce, piece size and both callsigns.

## `detect` [@ANCHOR: mercury_patterns_detect]

Best score of a pattern in audio, with its position (the 1 kHz floor's geometry).

## `detect_in` [@ANCHOR: mercury_patterns_detect_in]

`detect` for patterns in a given geometry (MFSK500's in a session on the 500 Hz floor).


## `splitmix64` [@ANCHOR: mercury_patterns_splitmix64]

The 64 bit mixer behind the session list search.

## `window_score` [@ANCHOR: mercury_patterns_window_score]

How many symbols of a 16 symbol window have the expected strongest tone at a dial shift.



## `BitWriter` [@ANCHOR: mercury_connect_bitwriter_struct]

**Purpose.** The bit sink of the callsign arithmetic coder in `src/mercury/connect.rs`: the coder produces single bits, most significant first, and this packs them into bytes. Private to the module; one is made inside `arith_encode` for each call and dropped when it returns.

**Definition.** `struct BitWriter` (struct) in `daemons/ham_digital_modes/src/mercury/connect.rs`; no derives.

| Field | Type | Meaning |
|---|---|---|
| `bytes` | `Vec<u8>` | The packed output so far; a new zero byte is pushed when the bit count reaches a multiple of 8, and the next bit is OR-ed into the last byte from bit 7 downward. |
| `nbits` | `usize` | How many bits have been written; `nbits % 8` is the position inside the last byte, and the final partial byte stays zero-padded. |

**Notes.** Built by hand as `BitWriter { bytes: Vec::new(), nbits: 0 }`. Methods `bit` and `bit_and_pending` only append; nothing is ever read back or removed, and nothing here can fail.

## `Connect` [@ANCHOR: mercury_connect_connect_enum]

**Purpose.** What `parse` returns for a received CALL or ACCEPT control frame of the Mercury ARQ link set-up, so the session code can match the called and calling stations and start the data link. Derives `Debug`, `Clone`, `PartialEq`.

**Definition.** `pub enum Connect` in `daemons/ham_digital_modes/src/mercury/connect.rs`, two variants.

| Variant and field | Type | Meaning |
|---|---|---|
| `Call.session` | `u8` | The 7-bit session number the caller chose (the high bit of the byte is the CALL/ACCEPT flag, clear for a CALL). |
| `Call.bw_hz` | `u32` | The bandwidth the caller asks for, in Hz, from the frame's bandwidth token. |
| `Call.minor` | `u8` | The protocol minor version (2 or 3 is accepted; lower is refused by `parse`). |
| `Call.tx_mfsk_only` | `bool` | The caller will use only the MFSK floor modulation. |
| `Call.called_crc` | `u16` | CRC-16 of the called station's callsign (little-endian on the wire), compared with `callsign_crc` of our own call. |
| `Call.caller` | `String` | The calling callsign, decoded from the 10-byte arithmetic-coded field. |
| `Accept.session` | `u8` | The session number being accepted (high bit cleared again). |
| `Accept.bw_hz`, `minor`, `tx_mfsk_only` | `u32`, `u8`, `bool` | The same three settings, as the accepting station grants them. |
| `Accept.caller_crc`, `called_crc` | `u16` | CRC-16 of the calling and called callsigns. |
| `Accept.nonce` | `u16` | Value that makes this ACCEPT unique for its CALL. |
| `Accept.start_rung` | `u8` | The speed-ladder rung the data link starts on. |
| `Accept.control_deaf` | `bool` | The accepting station cannot hear control frames at the higher rungs. |
| `Accept.snr_db` | `Option<i32>` | The accepter's measurement of the call's SNR in dB, `None` when the byte is 0 (not measured). |

**Notes.** Produced only by `parse`, which returns `None` instead of an error value for anything malformed; the enum is plain data, owned by the caller, and never sent back onto the wire (`build_call` and `build_accept` write frames from separate arguments).

## `Ldpc` [@ANCHOR: mercury_mfsk_ldpc_struct]

**Purpose.** The rate 1/2 LDPC code of the Mercury MFSK floor modem: the parity-check graph both the encoder (`encode`) and the soft-decision decoder walk. Built from the data file by `Ldpc::new`; read-only afterwards, so one can be shared between decodes.

**Definition.** `pub struct Ldpc` in `daemons/ham_digital_modes/src/mercury/mfsk.rs`; no derives.

| Field | Type | Meaning |
|---|---|---|
| `checks` | `Vec<Vec<usize>>` | One entry per parity check, in file order: the indexes of the code bits (variables) that check covers. Parsed from `data/mercury_ldpc_8_16.txt` (blank and `#` lines skipped); parity bits accumulate down the checks in `encode`. |

**Notes.** `new` panics at start-up if the compiled-in data file has a non-numeric field, which cannot happen for the checked-in file.

## `Synth` [@ANCHOR: mercury_mfsk_synth_struct]

**Purpose.** The streaming burst synthesiser of the MFSK transmitter: `symbol` adds one tone at a time so the raised-cosine cross-fade and the carrier phase continue from one symbol into the next. Private; `modulate` makes one per burst and returns its `out`.

**Definition.** `struct Synth` in `daemons/ham_digital_modes/src/mercury/mfsk.rs`; no derives.

| Field | Type | Meaning |
|---|---|---|
| `g` | `&'static Geom` | The geometry of the burst (FFT size, guard, carrier). |
| `out` | `Vec<i16>` | The 8 kHz audio samples written so far, clamped to the 16-bit range. |
| `n` | `usize` | Samples emitted so far; indexes the carrier table (`n & 1023`) so the carrier phase is continuous across symbols. |
| `tail` | `Option<Vec<(f64, f64)>>` | The fading-out end of the previous symbol (`XFADE` complex samples), added into the start of the next; `None` at the start and after the last symbol. |
| `rise` | `[f64; XFADE]` | The raised-cosine ramp 0.5(1 - cos) used for the fade-in (and reversed, fade-out). |
| `carrier` | `Vec<(f64, f64)>` | One 1024-sample period of the 1500 Hz-centred carrier as (cos, sin) pairs. |

**Notes.** Owned by `modulate`; no sharing, no failure paths.

## `Decoded` [@ANCHOR: mercury_mfsk_decoded_struct]

**Purpose.** What `demodulate` returns for a burst it found and whose frame check held: the 100-byte frame and where and how it was found, so the caller can report the dial offset and signal quality. Derives `Debug`, `Clone`, `PartialEq`.

**Definition.** `pub struct Decoded` in `daemons/ham_digital_modes/src/mercury/mfsk.rs`.

| Field | Type | Meaning |
|---|---|---|
| `frame` | `[u8; FRAME_BYTES]` | The decoded frame, 100 bytes, its check verified with the seed (or plain, when plain frames were accepted). |
| `start` | `usize` | Start sample of the burst, the beginning of its preamble, in the input. |
| `half_bins` | `i32` | The dial offset found, in steps of 15.625 Hz (half FFT bins at the floor, quarter bins at MFSK2K). |
| `metric` | `f64` | The synchronisation metric of the burst (higher is a cleaner match). |
| `snr_db` | `f32` | The burst's SNR in 3 kHz in dB (`snr3k`), what a poll's SNR code (1 dB steps) carries. |

**Notes.** Plain data owned by the caller; `demodulate` gives `None` when no burst decodes.
