# Story: D-STAR GMSK modem (ham_digital_modes)

As the author of the D-STAR receiver, I want discriminator samples turned into bits for `dstar_receive`, and bits turned into the waveform an FM transmitter's data input takes. 4800 bit/s, Gaussian BT = 0.5, a 1 bit is the negative level. Tested only in loopback with added noise: never against a radio or another implementation, and nothing here transmits.

### `dstar_gmsk_modulate` [@ANCHOR: ham_digital_modes:dstar_gmsk_modulate]

The Gaussian filtered waveform for the bits, between -1 and 1; the first and last bits are held so the ends do not ramp. Empty below 2 samples per bit. **Signature:** `pub fn dstar_gmsk_modulate(bits: &[bool], sample_rate: f32) -> Vec<f32>`. Verified by `the_waveform_has_the_gaussian_shape`.

### `dstar_gmsk_demod` [@ANCHOR: ham_digital_modes:dstar_gmsk_demod]

A moving average of 0.7 bit, offset removal in blocks of 128 bits (midpoint of the two levels), and a bit clock nudged at each zero crossing. It gives bits for noise too; `dstar_receive` finds the frame sync. **Signature:** `pub fn dstar_gmsk_demod(samples: &[f32], sample_rate: f32) -> Vec<bool>`. Verified by `header_and_voice_survive_the_modem_with_noise_and_offset` and `a_receiver_clock_200_ppm_off_is_followed_and_nothing_gives_nothing`. Not done: a streaming interface, soft decisions, tolerance of a discriminator's own filtering measured on real hardware.

### `smooth` [@ANCHOR: ham_digital_modes:dstar_smooth]

Moving average of len samples around each sample, shortened at the ends. Verified by `header_and_voice_survive_the_modem_with_noise_and_offset`.

### `remove_offset` [@ANCHOR: ham_digital_modes:dstar_remove_offset]

Subtracts from each block the midpoint between its upper and lower level means. Verified by `header_and_voice_survive_the_modem_with_noise_and_offset`.
