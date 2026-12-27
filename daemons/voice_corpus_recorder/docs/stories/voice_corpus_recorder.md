# Recording On-Air Voice For The Callsign Speech Corpus

As the person building the callsign speech model, I want a receive-only station to record every SSB voice
transmission it can hear on the HF phone sub-bands, with the frequency, band and time of each, and the FT8 traffic of
the same hours, so that the corpus gets real on-air callsigns (real noise, fading, accents and phonetics) instead of
only synthetic ones. Bruce, 2026-11-28: on-air reception is free to record, upload and train on. The recorder is a
client of the station's `radiod`, which owns the RX-888; the relay and bench_mcp use the same `radiod` at the same
time. Code: `daemons/voice_corpus_recorder/src/`. Install and labelling plan: the crate's `README.md`.

## Settings (`config.rs`)

- `Sideband` [@ANCHOR: vcr_config_sideband] and `Sideband::name` [@ANCHOR: vcr_config_sideband_name]: USB or LSB, written as `usb`/`lsb` in paths and sidecars.
- `Band` [@ANCHOR: vcr_config_band]: one phone sub-band (name, edges in Hz, sideband).
- `Ft8Channel` [@ANCHOR: vcr_config_ft8_channel]: one FT8 dial frequency and its band.
- `Config` [@ANCHOR: vcr_config_config] with `Config::default` [@ANCHOR: vcr_config_default]: everything the recorder needs; the defaults are the pi5-1 station's (radiod groups 239.88.8.1/2, SSRC base `0xF1000000`, `/srv/corpus`).
- `default_bands` [@ANCHOR: vcr_config_default_bands]: the US phone sub-bands 160 to 10 m (LSB below 10 MHz).
- `default_ft8` [@ANCHOR: vcr_config_default_ft8]: the nine usual FT8 dial frequencies.
- `parse` [@ANCHOR: vcr_config_parse] and `parse_band` [@ANCHOR: vcr_config_parse_band]: read the JSON file over the defaults; unknown keys, relative paths, unicast groups, out-of-range numbers and unsafe band names are refused.

## Finding voice and tracking channels (`detect.rs`)

- `Candidate` [@ANCHOR: vcr_detect_candidate]: a voice signal found in one pass (estimated dial, peak level, edges).
- `floor_db` [@ANCHOR: vcr_detect_floor_db]: the band's noise floor, the 30th percentile of its bins.
- `snap_dial` [@ANCHOR: vcr_detect_snap_dial]: the estimated carrier to the whole kHz within 300 Hz, else to 100 Hz.
- `find_voice` [@ANCHOR: vcr_detect_find_voice]: runs of bins over floor plus threshold, 1.2 to 3.6 kHz wide with gaps under 300 Hz bridged; the carrier 300 Hz below (USB) or above (LSB); strongest first, carriers outside the band dropped.
- `PeakHold` [@ANCHOR: vcr_detect_peak_hold], `PeakHold::new` [@ANCHOR: vcr_detect_peak_hold_new], `PeakHold::push` [@ANCHOR: vcr_detect_peak_hold_push]: the per-bin maximum over the last three passes, so speech pauses do not close a channel; a spectrum of another shape restarts it.
- `Active` [@ANCHOR: vcr_detect_active]: an open voice channel (SSRC, band, sideband, dial, when opened and last seen, levels).
- `Change` [@ANCHOR: vcr_detect_change]: open or close a channel in `radiod`.
- `Tracker` [@ANCHOR: vcr_detect_tracker], `Tracker::new` [@ANCHOR: vcr_detect_tracker_new], `Tracker::update` [@ANCHOR: vcr_detect_tracker_update], `Tracker::expire` [@ANCHOR: vcr_detect_tracker_expire], `Tracker::close_all` [@ANCHOR: vcr_detect_tracker_close_all]: a candidate within 1.5 kHz of an open channel keeps it; a new one opens a channel while fewer than `max_voice_channels` are open; a channel closes `hang_s` after it was last seen, or all close when recording pauses.

## Segment files (`segment.rs`)

- `wav_header` [@ANCHOR: vcr_segment_wav_header]: the 44-byte header of 16-bit PCM mono WAV.
- `Origin` [@ANCHOR: vcr_segment_origin]: site and receiver names for the sidecar.
- `Segment` [@ANCHOR: vcr_segment_segment], `Segment::open` [@ANCHOR: vcr_segment_open], `Segment::write` [@ANCHOR: vcr_segment_write], `Segment::duration_s` [@ANCHOR: vcr_segment_duration_s]: a WAV under `voice/<UTC day>/<band>/` named by start time, dial kHz and sideband, written as audio arrives.
- `Segment::finish` [@ANCHOR: vcr_segment_finish]: deletes a segment under `min_segment_s`; otherwise fixes the header, writes the JSON sidecar and, with `flac`, compresses on a background thread (the sidecar names the FLAC, or the WAV if `flac` failed; the WAV is deleted only after the sidecar names the FLAC).
- `write_atomic` [@ANCHOR: vcr_segment_write_atomic]: the sidecar is written to a `.json.tmp` file and renamed into place, so a reader never sees half of it.
- `file_name` [@ANCHOR: vcr_segment_file_name]: a path's last component as text.

## FT8 (`ft8log.rs`)

- `SlotBuffer` [@ANCHOR: vcr_ft8log_slot_buffer], `SlotBuffer::push` [@ANCHOR: vcr_ft8log_slot_buffer_push], `FullSlot` [@ANCHOR: vcr_ft8log_full_slot]: audio gathered into 15 s UTC slots; a slot with at least 12.8 s of audio is handed over when the next one starts.
- `decode_slot` [@ANCHOR: vcr_ft8log_decode_slot]: ft8_lib over one slot, 100 to 3000 Hz, one JSON object per decode (slot, band, dial, audio Hz, SNR, DT, text).
- `append` [@ANCHOR: vcr_ft8log_append]: appends the lines to `ft8/<UTC day>.jsonl`.

## Time stamps (`utc.rs`)

- `now` [@ANCHOR: vcr_utc_now], `civil` [@ANCHOR: vcr_utc_civil], `stamp` [@ANCHOR: vcr_utc_stamp], `iso` [@ANCHOR: vcr_utc_iso], `day` [@ANCHOR: vcr_utc_day]: Unix seconds to UTC dates for file names (`20261128T233005Z`), sidecars (ISO 8601 with milliseconds) and daily directories.

## The loops (`run.rs`, `main.rs`)

- `Shared` [@ANCHOR: vcr_run_shared] and `lock` [@ANCHOR: vcr_run_lock]: the open-channel table both loops read, behind a lock that survives a panic.
- `free_gb` [@ANCHOR: vcr_run_free_gb]: free space of the output file system (`df`), for the disk guard.
- `audio_cmd` [@ANCHOR: vcr_run_audio_cmd]: the closed-schema USB/LSB 16-bit PCM channel command with a 30 s lifetime.
- `control_loop` [@ANCHOR: vcr_run_control_loop]: opens the FT8 channels, then each pass takes every band's spectrum, applies the tracker's changes, refreshes every channel with its full command (re-creating one `radiod` lost), and once a minute checks the disk; on stop removes all its channels.
- `audio_loop` [@ANCHOR: vcr_run_audio_loop]: RTP from the data group into one segment per voice channel (ended when the channel goes, after 3 s of silence on the wire, or at `max_segment_s`) and into FT8 slots decoded on their own threads.
- `run` [@ANCHOR: vcr_run_run]: both loops on one runtime until stopped or SIGTERM/SIGINT.
- `main` [@ANCHOR: vcr_main]: `voice_corpus_recorder [--check] CONFIG.json`.

## Test support (`testdir.rs`)

- `TestDir` [@ANCHOR: vcr_testdir_test_dir]: the one way a test of this crate makes a scratch directory. **Fields:** one, the `PathBuf` of the directory, `vcr_<tag>_<process id>` under the system temp directory, which `TestDir::new(tag)` first removes if it is left over and then creates empty. It dereferences and converts (`AsRef<Path>`) to that path, so it is passed where a `&Path` is wanted. **Errors:** `new` panics when the directory cannot be created, which fails the test at once. **Special concerns:** `Drop` removes the whole tree, also while a failing test unwinds, so no scratch data is left behind; the process id in the name keeps parallel test processes apart, but two `TestDir`s with the same tag in one process share a path, so a test gives each its own tag. It is test-only and never used by the recorder itself.

Tests: the unit tests in each module and `tests/end_to_end.rs` (a fake `radiod` with one SSB hump on 20 m: a voice
channel opens on it at 14.250 MHz USB, a segment and sidecar are written, the FT8 channel is kept, and every channel
is removed at stop).
