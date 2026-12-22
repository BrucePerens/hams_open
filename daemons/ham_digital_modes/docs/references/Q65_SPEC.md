# Q65 protocol specification (for our own implementation)

Status: written 2026-12-21 from the primary sources. This is a clean-room description: it states facts about the protocol (numbers,
tables, bit layouts, algorithms). No WSJT-X code is copied; WSJT-X is GPL-3.0 and is used only as a test oracle (`tools/q65_oracle/`).
This version covers what a transmitter needs (sections 1 to 6) and lists what the receiver needs and is not yet written (section 7).

Primary sources (official repository https://github.com/WSJTX/wsjtx, master at commit 967c85a):

- `lib/qra/q65/genq65.f90` (message to tones), `lib/qra/q65/q65.c` (`q65_encode`, CRC), `lib/qra/q65/qracodes.c` (`qra_encode`)
- `lib/qra/q65/qra15_65_64_irr_e23.c` (the code's tables), `lib/qra/q65/q65sim.f90` (the simulator's keying and timing)
- `lib/genwave.f90` (the transmit waveform), `lib/q65_decode.f90` (periods, sub-modes), `lib/77bit/packjt77.f90` (the 77-bit message)

## 1. What Q65 is

A timed weak-signal mode for 6 m, EME and HF, from the QRA64 line: 65-tone frequency-shift keying, one tone per six-bit symbol, with a
Q-ary repeat-accumulate code over GF(64). One transmission carries one 77-bit message (the same message as FT8 and FT4, so
`ftx::message::pack77` packs it) in 85 channel symbols.

## 2. Timing and tone spacing

- Sequence length (T/R period) 15, 30, 60, 120 or 300 seconds. Samples per symbol at 12 000 Hz: 1800, 3600, 7200, 16000, 41472.
  The symbol rate (baud) is 12000 / samples per symbol (6.667 Bd for 15 s).
- Sub-mode A to E: tone spacing is baud x 1, 2, 4, 8, 16. The tone numbered `t` is at `f0 + t x baud x multiplier` (f0 is tone 0, the sync tone).
- A transmission is 85 symbols. Audio starts 0.5 s into a 15 or 30 s period, 1.0 s into a longer one (the simulator's offset).

## 3. The message and its symbols

1. The 77 bits are the FT8 message bits (`pack77`), most significant bit first.
2. If the 15-bit grid field (zero-based bits 59 to 73) equals 32373 it is set to 32403 (the value of RR73) before use.
3. The bits are read as 12 symbols of 6 bits and one of 5 bits; the 5-bit value is doubled (shifted left one) to make the 13th six-bit symbol.

## 4. The code

- 13 message symbols `m[0..13]`. Two CRC symbols are appended: `info[13]`, `info[14]`.
- CRC-12: shift register `sr = 0`; for each message symbol take its 6 bits from the least significant bit up; for each bit, if
  `(bit xor sr) & 1` then `sr = (sr >> 1) xor 0xF01` else `sr = sr >> 1`. `info[13] = sr & 0x3F`, `info[14] = sr >> 6`.
- Field GF(64): elements are 6-bit values, addition is xor, multiplication by powers of the generator alpha = 2 with primitive
  polynomial x^6 + x + 1 (0x43). `exp[i] = alpha^i`, `exp[6] = 3`.
- The 50 check symbols come from a running accumulator `chk = 0`. For `k` in 0 to 49: `t = info[input[k]]`; if `t != 0` then
  `chk = chk xor exp[(log(t) + weight[k]) mod 63]`; `check[k] = chk`.
- `input[k]` and `weight[k]` (the weight as a power of alpha) are the code's definition (a table of facts of the code, 17 USC 102(b)); they
  are in `src/q65/mod.rs` as `CHECK_INPUT` and `CHECK_WEIGHT_LOG` and checked against the oracle.
- The code word is 65 symbols: the 15 information symbols, then the 50 check symbols. The two CRC symbols are not sent: the 63 sent
  symbols are the 13 message symbols followed by the 50 check symbols.

## 5. Channel symbols

85 symbols. The sync symbol is tone 0 at positions (1-based) 1, 9, 12, 13, 15, 22, 23, 26, 27, 33, 35, 38, 46, 50, 55, 60, 62, 66, 69,
74, 76, 85 (22 places). The 63 sent code symbols fill the other places in order; code symbol `s` is sent as tone `s + 1`.

## 6. Waveform

Constant-amplitude continuous-phase FSK: for each symbol, `freq = f0 + tone x baud x multiplier`, `dphi = 2 pi freq / 12000`; each sample is
`sin(phi)` and `phi` advances by `dphi` after it, carrying across symbols. WSJT-X's modulator also ramps the amplitude at the start and end;
the ramp is not part of the channel definition.

## 7. Receiver

Written from the protocol's structure (our own design; no WSJT-X receiver code is read into ours).

7.1 Tone powers. For a hypothesis (start sample, f0) the power of tone `t` in symbol `j` is the squared magnitude of the DFT of the
symbol's `nsps` samples at `f0 + t x baud x multiplier`. Tone spacing is a whole multiple of the baud, so the tones are orthogonal.

7.2 Synchronisation. Data symbols never use tone 0, so tone-0 power at the 63 data places is the noise level and at the 22 sync places is
noise plus signal. Sync strength is (mean sync power / mean data power) - 1. The search scans a quarter-symbol time grid and half-baud
frequency bins of a zero-padded spectrogram, keeps local maxima, and refines each (time to 1/16 symbol, frequency to 1/8 baud) by direct DFT.

## 8. Decoder

8.1 Likelihoods. A tone of unknown phase in white noise has the Rician likelihood: proportional to I0(2 sqrt(S) r / N) for DFT
magnitude r, signal power S and noise power N per tone. S and N come from the powers themselves: mean sync-tone power = N + S, mean over
all tones = N + S/65.

8.2 Belief propagation. The code (section 4) is a chain of 50 three-variable checks: `c[k] xor c[k-1] xor weight[k] * info[input[k]] = 0`,
with `c[-1] = 0`. Messages are 64-value distributions; a check's output is the xor-convolution of the other two inputs (a Walsh-Hadamard
transform makes it a product), the weight permutes the values of the information symbol's distribution. The 13th message symbol's low bit
is zero (sent doubled), which is a prior; the two CRC symbols have no channel evidence. After each round the most likely symbols are tested:
CRC matches, last message symbol even, and re-encoding the message gives the most likely check symbols.

8.3 Acceptance. A decode is kept only if the code word's tones carry at least 1.5 times the mean tone power (flat evidence otherwise ties
at value 0, the all-zero code word). Measured with this decoder: sub-mode A, 15 s period, threshold about -21.5 dB in 2500 Hz (12 of 12
at -20, 4 of 12 at -22, none at -24); published figure about -22 dB.

## 9. Not yet specified

Fast-fading metric (Doppler spread), AP decoding, averaging over periods, the Pileup marker (`#`).
