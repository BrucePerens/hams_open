# MSK144 short frame (MSK40) functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `lookup3` (short.rs): Bob Jenkins' lookup3 `hashlittle` (public domain), the hash WSJT-X uses for call pairs.
  Verified by `call_pair_hash_matches_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_lookup3]`)*
- `hash12` (short.rs): The 12-bit hash of a call pair written `CALL1 CALL2`: upper-cased, runs of blanks collapsed, padded with blanks to 37 characters, lookup3 with initial value 146, low 12 bits.
  Verified by `call_pair_hash_matches_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_hash12]`)*
- `encode32` (short.rs): The 32-bit codeword of a 16-bit message (bit `i` of `msg` is message bit `i`): 16 parity bits, then the message bits, put into transmitted order by the column order.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_encode32]`)*
- `tones_from_message` (short.rs): The 40 channel tones (0 = low tone, 1 = high tone) of a 16-bit message: the reversed sync word and the codeword, mapped to tones by the same offset-QPSK product rule as the 144-tone frame.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_tones_from_message]`)*
- `parse` (short.rs): Split `<CALL1 CALL2> report` into the call pair and the report index, or `None` if it is not a short message (the report must be one of `REPORTS`).
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_parse]`)*
- `tones` (short.rs): The 40 channel tones for `<CALL1 CALL2> report` text, or `None` if the text is not a short message.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_tones]`)*
- `modulate` (short.rs): Audio of `frames` consecutive short frames: the same continuous-phase FSK as `modulate`.
  Verified by `loopback_decodes_every_report` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_modulate]`)*
- `bp_decode` (short.rs): Sum-product decode of 32 log-likelihood ratios (positive = bit 1). Returns the 16 message bits (bit `i` of the result is message bit `i`) of the first word that satisfies every check within `max_iter` iterations.
  Verified by `loopback_decodes_every_report` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_bp_decode]`)*
- `decode_frame` (short.rs): Decode one short frame from 240 baseband samples (carrier within a few Hz of zero, the frame starting at sample 0): rotate the sync word to the real axis, matched-filter 40 soft bits, reject frames whose sync word has more than 3 wrong bits, and run belief propagation. `snr_db` sets the noise estimate for the decoder (use 0 if unknown).
  Verified by `loopback_decodes_every_report` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_decode_frame]`)*
- `text_for` (short.rs): The text of a decoded frame for the call pair `calls` we are working (`MYCALL HISCALL`): the frame must carry that pair's hash and a reply report (index 7 or more, as WSJT-X requires).
  Verified by `loopback_decodes_every_report` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_text_for]`)*
- `decode_audio` (short.rs): Find the best short frame in 12 kHz audio: for carrier offsets up to 24 Hz and for one to three consecutive frames added together, decode around the strongest sync correlations; the call pair and report found most often win, then the fewest hard errors. Returns the start sample with the frame. Our own search, not WSJT-X's.
  Verified by `loopback_survives_noise_and_a_frequency_offset` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_decode_audio]`)*
- `pulse` (short.rs): The 12-sample half-sine pulse of one short-frame bit (the matched filter and the sync word template).
  Verified by `loopback_decodes_every_report` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_pulse]`)*
- `sync_template` (short.rs): The waveform of the sync word at baseband.
  Verified by `a_weak_ping_off_frequency_is_found_in_a_second_of_noise` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_sync_template]`)*
- `sync_correlation` (short.rs): Correlation of the first 42 samples of the input with the sync template.
  Verified by `a_weak_ping_off_frequency_is_found_in_a_second_of_noise` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_sync_correlation]`)*
- `candidates` (short.rs): The start samples worth decoding: those around the strongest sync correlations.
  Verified by `a_weak_ping_off_frequency_is_found_in_a_second_of_noise` in `daemons/ham_digital_modes/tests/integration/msk40_short.rs`.
  *(Reference: `src/msk144/short.rs` -> `[@ANCHOR: ham_digital_modes:msk40_candidates]`)*

## `ShortFrame` [@ANCHOR: ham_digital_modes:msk40_short_frame_struct]

**Purpose.** One short frame found by `decode_frame` or `decode_audio`.

**Definition.** `pub struct ShortFrame` (struct) in `daemons/ham_digital_modes/src/msk144/short.rs`.

| Field | Type | Meaning |
|---|---|---|
| `hash` | `u16` | The 12-bit hash of the call pair the frame carried. |
| `report` | `usize` | Index (0 to 15) into `REPORTS` of the report the frame carried. |
| `hard_errors` | `usize` | How many of the 32 codeword bits disagreed with the hard decisions of the received signal. |
