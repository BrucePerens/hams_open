# FT8 receive (our own implementation)

Written 2026-12-05 from the FT8 frame facts in `FTX_CODEC_SPEC.md` and the QEX paper (Franke,
Somerville, Taylor, July/August 2020). WSJT-X and ft8_lib were used only as test oracles
(`tools/ftx_oracle`, `tools/ft8_lib_oracle`, `tests/integration/reference_decode.rs`); no code was copied, and
neither is built into this crate.

## Frame

79 channel symbols of 1920 samples at 12 kHz (6.25 baud), 8 tones spaced 6.25 Hz, Costas word
`3 1 4 0 6 5 2` at symbols 0, 36 and 72, 58 data symbols of three bits each (Gray map `0 1 3 2 5 6 4 7`,
first bit most significant). The first symbol nominally starts 0.5 s into a 15 s slot.

## Engine (`src/ftx/rx.rs`, shared with FT4: `FT4_SPEC.md` Receive)

1. Spectrogram on a half-tone-spacing (3.125 Hz) grid, hopped a quarter symbol (480 samples).
2. Sync search: fraction of power on the expected tone over the 21 Costas symbols (noise is 1/8);
   candidates above 0.2, strongest first, at most 150, suppressing neighbours within 4 hops and 2 bins.
3. Refinement on exact tone amplitudes, +-1/2 hop in time and +-1/2 bin in frequency.
4. Per-bit soft metrics from the eight tone amplitudes, normalised; LDPC(174,91) sum-product with
   CRC-14; scales 1.5, 2.5, 4.0 tried in turn; `unpack77`. When all three fail and the candidate's
   sync fraction is at least 0.3, an ordered-statistics decode (order 2, `ldpc::osd_decode`) is tried
   and accepted when its discrepancy is at most 0.07 of the total |LLR| and no already decoded signal
   within 8 tones is more than 6 dB stronger (those are the strong signal's own sidelobes). Measured
   on a lone signal at -20 dB, belief propagation alone decodes a quarter, with the fallback about half.
5. SNR (2500 Hz): sync-tone power over the mean other-tone power, less the noise bandwidth ratio.

`Ft8Decoder` resamples integer multiples of 12 kHz (e.g. 48 kHz) with a windowed-sinc low-pass
(4.5 kHz) before this.

## Measured

- WSJT-X `ft8sim` + `jt9` fading sweep (`tests/integration/reference_decode.rs`): we decode down to -19 dB, about half at -20 dB;
  `jt9` decodes -20 dB too (it has coherent metrics, a-priori passes and subtraction; we have none).
- Against ft8_lib on ft8sim AWGN slots, -8..-20 dB: every message ft8_lib decodes, we decode; we also
  decode one at -20 dB that it does not (`tests/integration/ft8_decode.rs`).
- Four simultaneous signals at -8..-15 dB in one slot all decode, with frequency within 2 Hz and start
  within 50 ms.

## Message types

All 77-bit types of the shared codec decode (`FTX_CODEC_SPEC.md`): standard, free text, DXpedition,
Field Day, telemetry, RTTY Roundup, nonstandard calls and EU VHF. `Ft8Decoder` keeps a table of calls
seen (`ftx::hash::Hashes`) across slots, so a hashed call resolves to `<CALL>` once that call has
been heard; until then it shows `<...>`, as in WSJT-X. Against ft8_lib on `ft8sim` slots of every
type at -10 dB we decode 18 messages, ft8_lib 10, and every ft8_lib message is among ours
(`tests/integration/ft8_decode.rs`). WSPR-in-FT8 (0.6) is not decoded.

## Not yet covered

Signal subtraction and a second pass for hidden weak signals are not implemented; hashed calls
resolve only from earlier messages, not from later ones in the same slot.
