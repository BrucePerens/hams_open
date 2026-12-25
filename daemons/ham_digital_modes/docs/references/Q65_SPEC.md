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

8.4 Fast-fading metric. For a signal with Doppler spread the energy of a tone spreads over neighbouring bins one baud apart. Per data
symbol take `64 x (2 + m)` bin energies (m = tone spacing in bauds), data tone 0 centred on bin 64. With `B90 = b90ts / 0.576` (b90ts =
90 % spread bandwidth in Hz times the symbol time in s; 0.576 s is the 6912-sample symbol the tables were made for), the table index is
`trunc(ln B90 / ln 1.09 - 0.499)` limited to 0..63, and Es/No is the tuned value `6 x 13/63 x 10^0.28` times `10^(0.8 ln B90 / ln 240)`.
The noise level is `mean(all energies) / (1 + EsNo / bins per symbol)`. The tap row for the index (Gaussian or Lorentzian, `src/q65/fading_tables.rs`)
holds the leftmost taps and the central tap of a symmetric weighting `h`; weight `w = h EsNo / (1 + h EsNo) / No`. A tone's log-likelihood is
`sum(w x energy)` over the bins around its centre (symmetric sum); each symbol's logs are shifted by their maximum (at least 0), clamped to
+-85, exponentiated and normalised. Checked against WSJT-X's `q65_intrinsics_fastfading` on made-up energies (`tools/q65_oracle/q65_ff_vectors`,
`tests/fixtures/q65/fast_fading.txt`). The tables are numeric facts (17 U.S.C. 102(b)), generated by `tools/q65_tables/gen_tables.py`, AGPL-3.0-or-later.

8.5 A priori (AP) decoding. The 78-bit payload is the 77 message bits plus the spare bit (the low bit of the doubled last symbol, always
0 except in Pileup mode). Known bits restrict each 6-bit message symbol: a value is forbidden if it differs from the known bits in any
masked position, and its likelihood is set to zero before belief propagation. Types (bit numbers one-based): 1 CQ: bits 1-29 (the "CQ" field
and its flag) and 75-78 (type-1 tag 001 and spare 0); 2 own call: bits 1-29 and 75-78; 3 own and his call: bits 1-58, 75-77 and 78 (unless
pileup); 4, 5, 6 own call, his call and RRR, 73 or RR73: all bits except 72-74 (the last grid bits, left free). The known values are those of
the messages `CQ K1ABC FN42`, `MY KA1ABC RRR`, `MY HIS RRR|73|RR73` packed as in section 3. A decode tries the plain likelihoods first,
then each mask. Checked against WSJT-X's `q65_ap` with `tools/q65_oracle/q65_ap_vectors` (`tests/fixtures/q65/ap_masks.txt`). Measured: at -23.5 dB
(15 s, A) 0 of 10 plain and 9 of 10 with AP.

8.6 Averaging. For N periods of a repeated transmission at the same time and frequency, the likelihood of a tone is the product over the
periods of its Rician likelihood (section 8.1), with signal and noise power estimated from the powers pooled over the periods; candidates
are found in every period and ranked by the sync strength of the averaged tone-0 powers. Measured (15 s, A, 4 periods): at -23 dB one period
decodes 0 of 6 and four periods 6 of 6; at -23.5 dB, 4 of 6.

8.7 Pileup marker. The spare 78th bit is the low bit of the doubled last message symbol (section 3). It is normally 0; Q65 Pileup sets it
to 1 as the "copied last transmission" indication, shown as `#`. The CRC and check symbols cover it like any other bit of the symbol. A
receiver that accepts it frees the last symbol's even-value prior (section 8.2); the decode reports it as `copied`. Checked both ways
against WSJT-X (`q65sim`'s twelfth argument; its decoder's `iflagdec`).

## 9. Not yet specified

Nothing for the receiver and transmitter in this document; the relay and console are not wired to Q65.
