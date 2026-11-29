# voice_corpus_recorder

Receive-only recorder for the callsign speech corpus (hams_com `ham_speech_corpus`,
`docs/proposals/HAM_SPEECH_AND_TRANSLATION_MODEL.md`). It watches the HF phone sub-bands of a local ka9q-radio
`radiod` (an RX-888 on the pi5-1 station), opens an SSB channel on every voice signal it finds, writes each
transmission period as a segment with a JSON sidecar, and decodes FT8 into a daily log. Bruce, 2026-11-28: on-air
reception is free to record, upload and train on.

It is a `radiod` client like the relay and bench_mcp: `radiod` owns the receiver and any number of clients share
it, each in its own SSRC range. Nothing here opens the USB device, and nothing can transmit.

## What it does

* **Finding voice.** Every `poll_interval_s` (2 s) it takes each band's spectrum (100 Hz bins, 10 averaged), holds
  the per-bin peak over three passes, and looks for runs 1.2 to 3.6 kHz wide, `threshold_db` (10 dB) over the 30th
  percentile floor. The carrier goes 300 Hz below the run (USB) or above it (LSB), snapped to the whole kHz within
  300 Hz, else to 100 Hz. CW, FT8 and carriers are too narrow, AM and broadband noise too wide.
* **Channels.** At most `max_voice_channels` (24), strongest first; a channel closes `hang_s` (20 s) after its
  signal was last seen. Every channel has a 30 s lifetime in `radiod` and is refreshed each pass, so a dead
  recorder leaves nothing behind.
* **Segments.** `out_dir/voice/<UTC day>/<band>/<UTC start>_<dial kHz>_<usb|lsb>.flac` (12 kHz, 16-bit mono;
  WAV if `flac` is false or the `flac` program fails) and a `.json` sidecar: site, receiver, band, mode, dial
  frequency, start and end (UTC), duration, sample rate, signal level and band floor. A segment ends when its
  channel closes, after 3 s without audio, or at `max_segment_s` (120 s, then the next file continues it);
  segments under `min_segment_s` (2 s) are deleted.
* **FT8.** Nine dial frequencies (160 to 10 m), 15 s UTC slots, decoded with `ham_digital_modes` (ft8_lib), one
  JSON line per decode in `out_dir/ft8/<UTC day>.jsonl`: slot, band, dial, audio frequency, SNR, DT, text.
* **Disk guard.** Once a minute: below `min_free_gb` (50 GB) free, no voice segment is started and the voice
  channels close; recording resumes on its own. Nothing is deleted (QSO audio is kept, as the retention rule says);
  moving finished days off the disk is the operator's step.

At 24 busy channels a day is about 50 GB of FLAC; the 865 GB NVMe on pi5-1 holds about two weeks.

## Configuration

`voice_corpus_recorder [--check] CONFIG.json`; every key is optional (`--check` prints the result). Keys:
`status_group`, `status_port`, `data_group`, `data_port` (radiod's, default 239.88.8.1:5006 and 239.88.8.2:5004),
`ssrc_base` (default `0xF1000000`: above the relay gateway's range, which ends at `0xEFFFFFFF`, and clear of the
relay rigs' block at `0xF0000000`; spectrum uses `base + band`, FT8 `base + 0x100 + i`, voice `base + 0x1000` up),
`out_dir`, `site`, `receiver`, `bands` (`[{"name", "low_hz", "high_hz", "sideband": "usb"|"lsb"}]`, default the US
phone sub-bands 160 to 10 m), `ft8` (`[{"band", "dial_hz"}]`), `max_voice_channels`, `threshold_db`, `hang_s`,
`max_segment_s`, `min_segment_s`, `min_free_gb`, `flac`, `poll_interval_s`. Unknown keys are refused.

## Install (a Debian or Raspberry Pi OS host with `radiod` already running)

```bash
cargo build --release
sudo install -m755 target/release/voice_corpus_recorder /usr/local/bin/
sudo apt install flac
sudo useradd --system --no-create-home --shell /usr/sbin/nologin --user-group hams-corpus
sudo install -d -o hams-corpus -g hams-corpus /srv/corpus
echo '{}' | sudo tee /etc/voice-corpus-recorder.json
sudo install -m644 packaging/voice-corpus-recorder.service /etc/systemd/system/
sudo systemctl daemon-reload && sudo systemctl enable --now voice-corpus-recorder
```

## Labelling (not built here)

The segments are whole transmissions, not callsign clips. What turns them into `ham.speech.clip` rows:

1. **First-pass transcript** with the licence-clean STT model (`/storage/agent_work/rocm/ssc3/ft_clean` on the dev
   box) over each segment, resampled to 16 kHz, with word timestamps; `daemons/shack_console/tools/stt_accuracy`
   `find_calls.mjs` / `callsign_score.mjs` pick out callsign candidates and their confidence.
2. **Cut clips** of 2 to 15 s around each candidate (the corpus limit is 15 s and 4 MiB) and write the corpus
   metadata from the sidecar: `band`, `mode`, `heard_at` (start + offset), `source_type`, `language`.
3. **Confirmation.** A model label is unconfirmed; it becomes a relay label when the same callsign appears in
   independent on-air evidence near that time and frequency: DX cluster or RBN spots, the FT8 log here (the station
   was on the air), or the station saying the call twice in the segment. Staff labels settle conflicts, as the
   corpus already supports.
4. **Upload** through `POST /api/speech_corpus/clip` with the relay API key.

Tests: unit tests for the pure parts and `tests/end_to_end.rs` against a fake `radiod` on loopback multicast.
