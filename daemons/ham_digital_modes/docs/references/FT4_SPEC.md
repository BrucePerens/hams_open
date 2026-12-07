# FT4 (our own implementation)

Written 2026-12-05 from the official WSJT-X source (https://github.com/WSJTX/wsjtx, `v3.3.0-beta11`):
`lib/ft4/genft4.f90`, `ft4_params.f90`, `gen_ft4wave.f90`, `lib/waveform_kernels.f90`. Facts only,
no code copied; WSJT-X is a test oracle only (`tools/ftx_oracle`). Message, CRC and LDPC are shared
with FT8: `FTX_CODEC_SPEC.md`.

## Transmit

1. Pack the message (77 bits) and XOR it with the fixed scrambling sequence (`SCRAMBLE` in
   `src/ftx/ft4.rs`, 77 bits), then add CRC-14 and the LDPC parity: a 174-bit codeword.
2. Data symbols: 87, each from two consecutive codeword bits `(b0, b1)`: `2*b0 + b1` through the Gray
   map `0,1,3,2`.
3. Frame of 103 symbols: sync word A `0 1 3 2`, data 1-29, sync B `1 0 2 3`, data 30-58, sync C
   `2 3 1 0`, data 59-87, sync D `3 2 0 1`.
4. Audio: 12 kHz, 576 samples per symbol (20.833 baud), four tones spaced 20.833 Hz, Gaussian
   frequency pulse BT = 1.0 (same GFSK construction as FT8: modulation index 1, pulse support one
   symbol either side). The waveform is 105 symbol times long: one slot before and one after the 103
   symbols with zero deviation, with a raised-cosine ramp over the first and over the last 576
   samples. The carrier is `sin(phase)`. Transmission starts 0.5 s into a 7.5 s slot.

## Receive

Our own receiver (`src/ftx/ft4_rx.rs`), written from the frame structure above; WSJT-X's decoder
sources were not copied, and `ft4sim` (the WSJT-X simulator) is used only as a test oracle.

1. Spectrogram: for every frequency on a 5.2 Hz grid (a quarter of the 20.833 Hz tone spacing) the
   power of that frequency over each 576-sample window, hopped a quarter symbol (144 samples).
   Computed with a running complex mixer and prefix sums, so any window costs two subtractions.
2. Sync search: for every (start, frequency) the fraction of power, over the 16 sync symbols
   (four words at symbols 0, 33, 66, 99), that lies on the expected tone. Noise gives 0.25;
   candidates above 0.33 are ranked and de-duplicated (within 4 hops and 6 bins), keeping 40.
3. Refinement: the same fraction from exact tone amplitudes, over +-72 samples (24 step) and
   +-2.6 Hz (1.3 step).
4. Soft bits: the 87 data symbols' four tone amplitudes give two bits each (Gray map above):
   LLR = strongest tone with the bit set minus strongest with it clear, normalised to unit RMS
   and scaled; scales 1.5, 2.5 and 4 are tried in turn.
5. Shared decoder: sum-product LDPC with CRC-14, unscramble, unpack. When it fails and the sync fraction
   is at least 0.5, the ordered-statistics fallback of `FT8_RX_SPEC.md` is tried (discrepancy at most 0.06):
   a lone signal at -15 dB decodes in about 6 of 10 slots instead of 4 of 10. `jt9` still decodes ~97% at -16 dB
   where we decode about 15% (it has coherent multi-symbol metrics and subtraction; we have neither).

Non-coherent only (no multi-symbol coherent metrics, no signal subtraction, no a-priori decoding),
which costs a few dB against WSJT-X (reference sensitivity about -17.5 dB in 2500 Hz). Measured:
`tests/integration/ft4_decode.rs` decodes 11 of 12 of our own noisy slots at -10, -12 and -14 dB; and
WSJT-X `ft4sim` slots at -8, -12, -14 dB and -4 dB with Watterson fading (1 Hz spread, 0.5 ms).
