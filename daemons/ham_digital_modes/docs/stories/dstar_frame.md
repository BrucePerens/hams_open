# Story: D-STAR bit stream and frame sync (ham_digital_modes)

As the author of the D-STAR receiver, I want the demodulated bits turned into a routing header and voice frames, and the reverse for sending, so that only the GMSK modem lies between this crate and a radio's discriminator. Layout from JARL's D-STAR specification; numeric details (interleaver, scrambler, sync and end patterns) read for facts only from G4KLX's MMDVM firmware, nothing copied. Tested only in loopback: never against a radio or another implementation.

### `dstar_header_encode` [@ANCHOR: ham_digital_modes:dstar_header_encode]

The 41 byte header to 660 bits: rate 1/2 constraint length 3 convolutional code with 2 tail bits, 24 row interleaver, scrambler. **Signature:** `pub fn dstar_header_encode(header: &[u8; 41]) -> Vec<bool>`. Verified by `the_interleaver_is_a_permutation_and_the_scrambler_starts_as_published`.

### `dstar_header_decode` [@ANCHOR: ham_digital_modes:dstar_header_decode]

The reverse, with hard decision Viterbi. `None` for a wrong length or a bad FCS. **Signature:** `pub fn dstar_header_decode(bits: &[bool]) -> Option<[u8; 41]>`. Verified by `header_coding_round_trips_and_corrects_scattered_errors`.

### `DStarFrame` [@ANCHOR: ham_digital_modes:DStarFrame]

One 20 ms frame: 9 bytes of AMBE and 3 of slow data, as on air. Verified by `a_transmission_is_received_in_either_polarity`.

### `dstar_transmission_bits` [@ANCHOR: ham_digital_modes:dstar_transmission_bits]

Bit sync, frame sync, coded header, frames (data sync in the slow data of every 21st, starting with the first) and the end pattern. It builds bits only and keys nothing. **Signature:** `pub fn dstar_transmission_bits(header: &DStarHeader, frames: &[DStarFrame]) -> Result<Vec<bool>, DStarHeaderError>`. Verified by `a_transmission_is_received_in_either_polarity`.

### `DStarRxEvent` [@ANCHOR: ham_digital_modes:DStarRxEvent]

`Header`, `BadHeader`, `Frame { seq, frame }`, `End` or `Lost`. Verified by the receive tests.

### `dstar_receive` [@ANCHOR: ham_digital_modes:dstar_receive]

Searches for the frame sync (2 bit errors allowed) or, for late entry, an exact data sync; either polarity. Data syncs are checked every superframe with a slip of one bit corrected; two misses in a row give `Lost`. Callsigns in a header are unauthenticated text from the air. **Signature:** `pub fn dstar_receive(bits: &[bool]) -> Vec<DStarRxEvent>`. Verified by `a_transmission_is_received_in_either_polarity`, `late_entry_a_bit_slip_and_lost_signal` and `a_damaged_header_is_reported_and_voice_still_comes_through`. Not done: a streaming interface, soft decisions, slow data descrambling.
