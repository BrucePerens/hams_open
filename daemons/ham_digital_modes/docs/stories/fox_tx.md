# Classic FT8 Fox transmit functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `waveform` (fox.rs): The Fox transmit audio (48 kHz, peak 1.0) for 1 to 5 message texts, slot `n` with its lowest tone at `nfreq + 60 n` Hz; `None` for no messages, more than five, a text that cannot be packed, or a frequency whose filter band falls outside 0 Hz to 24 kHz.
  Verified by `waveform_is_one_ft8_slot_at_48k_and_peaks_at_one` in `daemons/ham_digital_modes/tests/integration/fox_encode.rs`.
  *(Reference: `src/ftx/fox.rs` -> `[@ANCHOR: ham_digital_modes:ftx_fox_waveform]`)*
- `filter` (fox.rs): Band-pass the sum to the occupied band with raised-cosine skirts of 50 Hz, zero beyond.
  Verified by `the_filter_keeps_power_out_of_the_band_outside_the_slots` in `daemons/ham_digital_modes/tests/integration/fox_encode.rs`.
  *(Reference: `src/ftx/fox.rs` -> `[@ANCHOR: ham_digital_modes:ftx_fox_filter]`)*

# Classic FT8 Hound (own implementation)

- `Hound::new` (hound.rs): A Hound `my_call` working the Fox `fox_call`.
  Verified by `call_text_is_fox_then_me_then_grid` in `daemons/ham_digital_modes/src/ftx/hound.rs`.
  *(Reference: `src/ftx/hound.rs` -> `[@ANCHOR: ftx_hound_new]`)*
- `Hound::call_text` (hound.rs): The call message ("FOXCALL MYCALL GRID") to send on a free frequency between 1000 and 4000 Hz.
  Verified by `call_text_is_fox_then_me_then_grid` in `daemons/ham_digital_modes/src/ftx/hound.rs`.
  *(Reference: `src/ftx/hound.rs` -> `[@ANCHOR: ftx_hound_call_text]`)*
- `Hound::on_decode` (hound.rs): React to one decoded message: a report from the Fox prepares "FOXCALL MYCALL R-11" on the Fox's frequency; RR73 to us after a reply completes the QSO.
  Verified by `a_report_prepares_the_reply_on_the_fox_frequency` in `daemons/ham_digital_modes/src/ftx/hound.rs`.
  *(Reference: `src/ftx/hound.rs` -> `[@ANCHOR: ftx_hound_on_decode]`)*
- `Hound::tx_frequency` (hound.rs): The transmit frequency to set as a transmission starts (call below 999 Hz moves up; a repeated reply moves 300 Hz).
  Verified by `transmit_frequency_follows_the_fox` in `daemons/ham_digital_modes/src/ftx/hound.rs`.
  *(Reference: `src/ftx/hound.rs` -> `[@ANCHOR: ftx_hound_tx_frequency]`)*

# SuperFox message (own implementation)

- `Body` (superfox_msg.rs): What the Fox sends besides its call. `Hounds`: `rr73` (calls answered RR73, at most 5), `reports` (call and report -18..+12, at most 4, 9 in all; 4 in all with free text), `free_text` (up to 26 characters). `Cq`: `grid` (4-character locator) and `free_text`.
  Verified by `messages_round_trip_through_the_symbols` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_body]`)*
- `Message` (superfox_msg.rs): A SuperFox message: `fox` (Fox call; for CQ 3 to 11 characters of `0-9A-Z/`), `body` (see `Body`), `more_cqs` (MoreCQs flag), `signature` (the 20-bit field, 0 to 1048575).
  Verified by `messages_round_trip_through_the_symbols` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_message]`)*
- `Message::to_bits` (superfox_msg.rs): The 329 payload bits of a SuperFox message (type 0, 2 or 3); `None` for more Hounds than fit, a report outside -18..+12 or a call that does not pack.
  Verified by `limits_are_enforced` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_pack_bits]`)*
- `Message::to_symbols` (superfox_msg.rs): The 50 seven-bit information symbols, CRC first, equal to WSJT-X's packer.
  Verified by `superfox_symbols_match_wsjtx_sfox_pack` in `daemons/ham_digital_modes/tests/integration/superfox_oracle.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_symbols]`)*
- `Message::from_symbols` (superfox_msg.rs): The message in 50 symbols; `None` if the CRC fails.
  Verified by `a_wrong_symbol_fails_the_crc` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_from_symbols]`)*
- `Message::lines` (superfox_msg.rs): One display line per Hound, then free text and `CQ FOXCALL`.
  Verified by `lines_show_one_line_per_hound` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_lines]`)*
- `crc21` (superfox_msg.rs): The 21-bit CRC of the 47 payload symbols (lookup3 hash, initial value 571).
  Verified by `crc21_matches_wsjtx_nhash2` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_crc21]`)*
- `hashlittle` (superfox_msg.rs): Jenkins lookup3 hash of bytes.
  Verified by `hashlittle_matches_the_published_vectors` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_hashlittle]`)*
- `pack_grid` (superfox_msg.rs): The 15-bit grid number of a CQ message (the JT65 grid mapping).
  Verified by `every_grid_round_trips` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_pack_grid]`)*
- `unpack_grid` (superfox_msg.rs): The locator of a 15-bit grid number.
  Verified by `every_grid_round_trips` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_unpack_grid]`)*
- `put` (superfox_msg.rs): Write a value into bits of the payload, most significant bit first.
  Verified by `messages_round_trip_through_the_symbols` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_sf_put]`)*
- `get` (superfox_msg.rs): Read bits of the payload as a number.
  Verified by `messages_round_trip_through_the_symbols` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_sf_get]`)*
- `put_text` (superfox_msg.rs): Write up to 26 characters of free text as two 71-bit fields, padded with dots.
  Verified by `messages_round_trip_through_the_symbols` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_sf_put_text]`)*
- `get_text` (superfox_msg.rs): Read the two free-text fields back, trailing dots and spaces removed.
  Verified by `messages_round_trip_through_the_symbols` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_sf_get_text]`)*
- `Message::symbols_from_bits` (superfox_msg.rs): The 50 symbols, CRC first, of 329 payload bits.
  Verified by `a_type_0_report_of_31_is_rr73` in `daemons/ham_digital_modes/src/ftx/superfox_msg.rs`.
  *(Reference: `src/ftx/superfox_msg.rs` -> `[@ANCHOR: ham_digital_modes:ftx_superfox_symbols_from_bits]`)*

## Internal helpers

- `normalize` (fox.rs): Scales the waveform in place so its largest magnitude is one, and leaves silence unchanged.
  Verified by `normalize_scales_the_peak_to_one_and_leaves_silence` in the module's tests.
  *(Reference: `src/ftx/fox.rs` -> `[@ANCHOR: ham_digital_modes:ftx_fox_normalize]`)*
- `is_signed_report` (hound.rs): Returns the value of a signal report word made of a sign and two digits from -50 to +49, and nothing for any other word.
  Verified by `is_signed_report_takes_a_sign_and_two_digits_in_range` in the module's tests.
  *(Reference: `src/ftx/hound.rs` -> `[@ANCHOR: ham_digital_modes:ftx_hound_is_signed_report]`)*
