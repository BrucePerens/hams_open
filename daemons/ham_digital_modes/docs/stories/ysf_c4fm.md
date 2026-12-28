# Story: the System Fusion C4FM modem (ham_digital_modes)

As the relay, I want to turn System Fusion frames into an FM baseband and back, so that a radio's discriminator audio can be decoded and a reflector's frames can be put on the air. Tested only against itself with added noise; never against a real radio.

### `ysf_c4fm_modulate` [@ANCHOR: ham_digital_modes:ysf_c4fm_modulate]

Frames to deviation in hertz (±900, ±2700) with root raised cosine pulses. Keys nothing. Verified by `the_pulse_has_the_stated_deviation_and_no_intersymbol_interference`.

### `ysf_c4fm_demodulate` [@ANCHOR: ham_digital_modes:ysf_c4fm_demodulate]

Discriminator samples to 120-byte frames, found by their sync word. Verified by `frames_come_back_bit_exact_through_gain_offset_and_noise_at_several_rates`.

### `YsfDemodFrame` [@ANCHOR: ham_digital_modes:YsfDemodFrame]

Start sample, sync correlation and the frame bytes. Verified by `frames_come_back_bit_exact_through_gain_offset_and_noise_at_several_rates`.

### `rrc` [@ANCHOR: ham_digital_modes:ysf_c4fm_rrc]

The root raised cosine pulse from its textbook formula. Verified by `the_pulse_has_the_stated_deviation_and_no_intersymbol_interference`.

### `matched_filter` [@ANCHOR: ham_digital_modes:ysf_c4fm_matched_filter]

The receive filter, the same pulse at unit gain. Verified by `the_pulse_has_the_stated_deviation_and_no_intersymbol_interference`.

### `at` [@ANCHOR: ham_digital_modes:ysf_c4fm_at]

A sample between samples, by linear interpolation. Verified by `frames_come_back_bit_exact_through_gain_offset_and_noise_at_several_rates`.

### `fit` [@ANCHOR: ham_digital_modes:ysf_c4fm_fit]

Gain, offset and correlation of the sync symbols at one position. Verified by `frames_come_back_bit_exact_through_gain_offset_and_noise_at_several_rates`.

*(Reference: `src/ysf_c4fm.rs`)*
