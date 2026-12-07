<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
# Mercury OFDM data modes

Part of the Mercury-compatible modem, `ham_digital_modes::mercury` (`mercury_modem.md` is the overview).

## Mercury OFDM data modes (`src/mercury/ofdm.rs`)

Written from `docs/references/MERCURY_SPEC_OFDM.md` (part 2 of the Mercury spec): one OFDM modem, a table of modes, accumulator LDPC codes from data files (`data/mercury_ofdm_*.txt`), a transmit chain (clipper and band-pass) and a receiver. Samples in and out, no audio device, no PTT. `tools/mercury_oracle/diff.py --ofdm NAME` compares each mode with Mercury's binary (transmit audio, within one least significant bit) and with Mercury's own modem library (`ofdm_oracle.c`) on decoding. Tests: `src/mercury/ofdm_tests.rs`.

## `Mode::geometry` [@ANCHOR: mercury_ofdm_geometry]

The sizes derived from a mode's parameters: samples per symbol and frame, bits per packet, the codeword and data bit counts, the first carrier column, and the unique word's bits and symbol positions.

## `Code::new` [@ANCHOR: mercury_ofdm_code_new]

Loads one accumulator code's parity table from its data file.

## `Code::parity` [@ANCHOR: mercury_ofdm_code_parity]

The parity bits for the information bits: each is the one before XOR the information bits its row lists.

## `Code::decode` [@ANCHOR: mercury_ofdm_code_decode]

Normalised min-sum (0.75) over the full code, up to a given number of iterations; `None` when no codeword is reached.

## `interleave_map` [@ANCHOR: mercury_ofdm_interleave_map]

The golden prime interleaver: point `i` goes to position `(b i) mod n`, `b` the prime after `floor(n / 1.62)`.

## `Tx::new` [@ANCHOR: mercury_ofdm_tx_new]

A transmitter for one mode: its code, geometry and the tuned band-pass filter (with its state).

## `Tx::packet_symbols` [@ANCHOR: mercury_ofdm_tx_packet_symbols]

A frame (payload and CRC) to the packet's constellation points: padded, coded, mapped, interleaved, with the unique word in place.

## `Tx::burst` [@ANCHOR: mercury_ofdm_tx_burst]

The audio for one frame: preamble, packet and postamble through the clipper and band-pass, as 16 bit samples. Equal to Mercury's output (before its +4 dB output gain) to within one least significant bit.

## `Tx::demodulate` [@ANCHOR: mercury_ofdm_demodulate]

Finds a burst in audio and decodes it; accepts the frame only when its CRC holds with the session seed (or plain, when allowed).

## `Tx::acquire` [@ANCHOR: mercury_ofdm_acquire]

The three best burst starts and dial offsets, by FFT correlation with the known preamble over -100 to +100 Hz.

## `Tx::pilot_rows` [@ANCHOR: mercury_ofdm_pilot_rows]

The channel at each pilot row of a burst (preamble, every packet frame, postamble), per data carrier: the row's DFT times the known pilot sign. `None` when the burst runs past the input.

## `Tx::equalised` [@ANCHOR: mercury_ofdm_equalised]

The packet's data points in transmission order, each divided by the channel `channel_at` reads from the pilot rows, with that channel's power (the point's reliability).

## `Tx::snr3k` [@ANCHOR: mercury_ofdm_snr3k]

The SNR in 3 kHz of a packet that decoded. The frame's burst is built again (clipper and transmit filter included, so their distortion counts as signal) and read through the same equaliser at the filter's delay. Each received point is compared with the one read from the rebuilt burst: signal is the channel power, noise the channel power times the distance squared. Their ratio is the SNR per carrier; times nc carriers over 3 kHz of bins one symbol rate wide, it is the SNR in 3 kHz. A fitted +1.0 dB (`SNR_CAL_DB`) takes out the pilot estimate's own noise. On white noise it reads within 1 dB from -5 to +30 dB in DATAC13, DATAC1, DATAC3, QAM16C2 and DATAC17.

## `Tx::read` [@ANCHOR: mercury_ofdm_read]

Reads the packet at a found start: residual offset from the pilot rows, channel from the pilots, soft values, de-interleave, decode, CRC.

## `analytic` [@ANCHOR: mercury_ofdm_analytic]

The analytic signal of a real buffer by FFT.

## `mode_by_name` [@ANCHOR: mercury_ofdm_mode_by_name]

Finds a registered mode by name, ignoring case.

## `code_text` [@ANCHOR: mercury_ofdm_code_text]

The data file text of a named LDPC code.

## `filter_taps` [@ANCHOR: mercury_ofdm_filter_taps]

The low-pass taps of a named transmit filter prototype, read from the data file.

## `next_prime` [@ANCHOR: mercury_ofdm_next_prime]

The smallest prime above a number (for the interleaver step).

## `twiddles` [@ANCHOR: mercury_ofdm_twiddles]

The table of `m` points on the unit circle that the symbol transform indexes.

## `qpsk_point` [@ANCHOR: mercury_ofdm_qpsk_point]

The QPSK constellation point for a 2 bit value.

## `qam_point` [@ANCHOR: mercury_ofdm_qam_point]

The 16QAM constellation point for a 4 bit value.

## `point` [@ANCHOR: mercury_ofdm_point]

The constellation point for a value of 2 or 4 bits.

## `frame_bytes` [@ANCHOR: mercury_ofdm_frame_bytes]

The bytes of a mode's frame, payload plus CRC.

## `test_payload` [@ANCHOR: mercury_ofdm_test_payload]

A fixed payload for a mode, used by tests and the digest tool.

## `fingerprint` [@ANCHOR: mercury_ofdm_fingerprint]

32 evenly spaced samples of a burst, used to pin a waveform in tests.

## `make_frame` [@ANCHOR: mercury_ofdm_make_frame]

Payload (padded) plus its CRC-16 with the session seed XORed in, as the mode's frame.

## `ofdm` [@ANCHOR: mercury_ofdm_ofdm]

Rows of values to OFDM symbols with cyclic prefixes: the pilot row first in each frame, then the data rows.

## `chain` [@ANCHOR: mercury_ofdm_chain]

The transmit chain on one stretch of complex samples: scale, clip, band-pass (with state), gain, clip.

## `known_frame` [@ANCHOR: mercury_ofdm_known_frame]

One frame of pseudo-random points from a seed, as the preamble and postamble are built.

## `known_symbols` [@ANCHOR: mercury_ofdm_known_symbols]

The ideal preamble or postamble signal.

## `clip` [@ANCHOR: mercury_ofdm_clip]

Limits the magnitude of complex samples to the peak.

## `lcg_bits` [@ANCHOR: mercury_ofdm_lcg_bits]

The 15 bit generator the preamble and postamble use.

## `row_dft` [@ANCHOR: mercury_ofdm_row_dft]

The DFT of one symbol row at the carrier columns, sampled half a prefix before the body.

## `channel_at` [@ANCHOR: mercury_ofdm_channel_at]

The channel of one carrier at a point between two pilot rows: a least squares line through the pilot rows around it (two either side at most), so a data row's equaliser averages the noise of four pilots, not two.

