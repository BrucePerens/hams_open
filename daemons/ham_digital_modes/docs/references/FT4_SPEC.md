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

## Receive (next step)

103 symbols x 576 samples; four Costas-style sync words give time and frequency; per-symbol
soft metrics feed the shared LDPC decoder.
