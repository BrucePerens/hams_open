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
