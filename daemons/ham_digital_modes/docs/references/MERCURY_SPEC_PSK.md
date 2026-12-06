# Mercury spec part 4: the PSK frames, PSK3 and PSKC (clean-room, our words)

Continues `MERCURY_PROTOCOL_SPEC.md` (the floor), `MERCURY_SPEC_OFDM.md` (the OFDM modes) and `MERCURY_SPEC_LADDER.md` (where the modes sit). New in Mercury 1.9.27 (connect minor 3): a three-carrier differential PSK frame, **PSK3**, that takes rung 2 of the BW2300 and BW2750 ladders, and a short control frame, **PSKC**, of the same waveform family.

Basis: written from reading Mercury 1.9.27 (Rhizomatica, GPL-3.0; `https://github.com/Rhizomatica/mercury`, `modem/psk/mpsk.c`, `modem/modem_psk.c`, `modem/modem_ctl.c`), under Bruce's ruling of 2026-11-28 that reading and documenting the source is allowed as long as no code is copied. Nothing here is copied code; our implementation (`daemons/ham_digital_modes/src/mercury/psk.rs`) is written from this text. The numeric tables that cannot be re-derived (the two LDPC graphs) are data files marked as facts under 17 U.S.C. 102(b), licensed AGPL-3.0-or-later. Private; the relay and console release hold applies.

Everything is 8000 Hz audio, 16 bit, mono.

## 1. The two frames

| | PSK3 | PSKC |
|---|---|---|
| Mercury mode number | 110 (a `BITRATE 110` line) | 111 |
| Role | data frame, rung 2 of BW2300 and BW2750 | control frame (the same 14 byte message as DATAC16) |
| Carriers (centre, Hz) | 900, 1500, 2100 | 900, 1500, 2100 |
| Symbols a carrier `nsym` (index 0 is the reference) | 375 | 133 |
| Markers a carrier `nmark` | 12 | 24 |
| LDPC code | `H_IRA_2172_1080` (N = 2172, K = 1080) | `H_IRA_648_128` (N = 648, K = 128) |
| Frame bytes (payload + 2 CRC) | 135 (133 + 2) | 16 (14 + 2) |
| Level index (seed input, section 3) | 0 | 3 |
| Detection threshold `chi_min` | 20 | 12 |
| Samples | 30881 (3.86 s) | 11521 (1.44 s) |
| Time the carousel counts for it | 4300 ms | 1860 ms |

The two share everything else: 100 baud (80 samples a symbol), differential QPSK, a one-symbol raised-cosine pulse, no preamble and no postamble. The level index is the position in Mercury's table of PSK layouts (PSK3 first, PSKC fourth; the second and third, PSK6 and PSK8 with 6 and 8 narrower carriers and a root-raised-cosine pulse, exist in the source but are on no ladder and are not part of this spec). A frame is 8 lead-in symbols, `nsym` symbols, the pulse tail and one more symbol of room: samples = (8 + nsym + 1) x 80 + 81 + 80.

## 2. Small pieces

**xorshift32** (the generator behind every pseudo-random choice below): state is a non-zero 32 bit word x; one draw is x ^= x << 13; x ^= x >> 17; x ^= x << 5 (32 bit, wrapping), and the new x is the result.

**Constellation** (Gray QPSK, v = 2 b0 + b1): v = 0 -> 1, v = 1 -> +j, v = 2 -> -j, v = 3 -> -1. A random constellation point draws v = (xorshift32 result) & 3.

**Pulse**, a raised cosine with roll-off 1, one symbol long: for sample offset i = -40..40 (81 taps), x = i / 40: h(0) = 1; h = 0.5 at i = +-20; otherwise h = sin(2 pi x) / (2 pi x (1 - 4 x x)). (The receiver's matched filter is the same pulse at 16 samples a symbol: i = -8..8, x = i / 8, h = 0.5 at i = +-4, 17 taps, divided by their sum.)

**CRC and session seed**: as the other modes, `MERCURY_PROTOCOL_SPEC.md` section 5: the last two bytes of the frame are the CRC-16 of the rest, big-endian, XORed with the session seed in a session. A receiver with a seed accepts a CRC equal to computed XOR seed, and, when configured to, a plain one.

**Bits**: the frame bytes, most significant bit first, are the K information bits; the LDPC encoder (accumulator: parity[p] = parity[p-1] XOR the listed information bits of row p, `MERCURY_PROTOCOL_SPEC.md` section 4) gives N coded bits, the information bits first and the parity bits after them.

## 3. The layout of a frame (shared by transmitter and receiver)

For each carrier c (0..nc-1, nc = 3) and each symbol k (0..nsym-1):

- **Scrambling phase** ph[c][k]: a generator seeded 0x9E3779B9 XOR (level index x 131 + c x 7919 + 1) (32 bit); for k = 0, 1, ... draw once and take ph = exp(j 2 pi (draw & 15) / 16): sixteen phases.
- **Markers**: for j = 0..nmark-1, the marker symbol k = 2 + floor(((j + 0.5 + c / nc) x (nsym - 2)) / nmark); if that is nsym or more, subtract nsym - 2. A marker symbol carries no data: the differential state does not change across it.
- **Data cells**: every symbol k = 1..nsym-1 that is not a marker is a data cell, numbered 0, 1, 2, ... in the order k ascending and, within a k, c ascending (frequency first, so a fade on one carrier spreads over the code). There are exactly N/2 of them (two coded bits each): psk3 2 x 3 x (375 - 1 - 12) = 2172, pskc 2 x 3 x (133 - 1 - 24) = 648.
- **Coded bit permutation**: perm over 0..N-1, identity at first; a generator seeded 0x2545F491 XOR N; for i = N-1 down to 1: j = (draw) mod (i + 1), swap perm[i] and perm[j]. Data cell n carries coded bits cw[perm[2n]] (the high bit b0) and cw[perm[2n+1]] (b1).
- **Carrier stagger**, to lower the peak of the sum: carrier c's whole symbol stream is delayed by 0, 25 and 55 samples for c = 0, 1, 2.

## 4. Transmitter

1. Make the codeword (section 2) and the layout (section 3).
2. A generator seeded 0xC0FFEE XOR level index runs through the whole frame, all carriers in turn (it is not reset per carrier). For each carrier in order: draw once for the initial differential state d (a constellation point); then for the symbol positions i = 0..8 + nsym - 1 (the first 8 are the lead-in):
   - lead-in (i < 8): the transmitted point is a fresh draw (constellation point);
   - k = i - 8. For k = 0: draw once more, d becomes that point. For k >= 1 and not a marker: d = d x (the constellation point of the cell's two bits: v = 2 b0 + b1). Marker: d unchanged.
   - the transmitted point is x = d x conj(ph[c][k]).
3. Each point x is placed as x times the pulse, 81 samples long, starting at sample (stagger of c) + i x 80 of the frame (the pulses of neighbours overlap by their first and last sample, where the pulse is zero).
4. Each carrier's complex baseband is mixed up: sample n gets real part of (baseband[n] x exp(j 2 pi f_c n / 8000)), f_c the carrier's centre, phase 0 at sample 0. The three carriers are added.
5. **Peak reduction**, six rounds: find the peak |x|; clip every sample to plus or minus (peak / 10^(2/20)); band-pass (a 129 tap Hamming-windowed sinc band-pass, passing (first carrier - 400) to (last carrier + 400) Hz, so 500 to 2500 Hz, FIR taps h[t] = w[t] x (sin(2 pi f2 t) - sin(2 pi f1 t)) / (pi t), t = i - 64, centre tap 2 (f2 - f1), f1 and f2 in cycles a sample, w[i] = 0.54 - 0.46 cos(2 pi i / 128)); the filtered signal is read with the filter's delay (64) removed. Mercury does the filter as FFT products; the same result by direct convolution is the same frame.
6. Scale so the largest sample is 16384 and round to nearest (ties to even). The output is the whole frame; there is no leading silence added by the modem (the Mercury program sends it 800 samples after its first output sample like every mode, section 8 of the main spec).

Measured (2026-12-05, `tools/mercury_oracle/diff.py --psk all` against Mercury 1.9.27's own modem): our frames equal Mercury's to within 1 least significant bit for both levels, plain and seeded; each decoder decodes the other's audio clean, at +30 and -60 Hz dial offset and with a dropped tenth of a second; a wrong seed decodes in neither; 3 of 4 frames decode down to PSK3 0 dB (Mercury -1 dB) and PSKC -2 dB (Mercury -2 dB) of S/N in 3 kHz on white noise. `docs/stories/mercury_psk.md`.

## 5. Receiver (informative; any receiver that decodes the same frames interoperates)

Mercury's receiver, which ours follows because it is what the oracle checks against, runs a streaming search and needs no preamble.

**Front end, per carrier.** Mix the input down by the carrier centre (multiply sample n by exp(-j 2 pi f_c n / 8000)), low-pass with a 161 tap Hamming-windowed sinc normalised to unit sum (cutoff half the closest carrier spacing, at most 350 Hz: 300 Hz here; tap n = 2 fc_cut for n = 0, else sin(2 pi fc_cut n) / (pi n), n = i - 80, times 0.54 - 0.46 cos(2 pi i / 160)), decimate by 5 (an output once 161 samples are in and every 5th after), matched-filter at 1600 Hz (17 taps, section 2). The result z[carrier][m], m = 0, 1, ..., is 16 samples a symbol. For a frame that starts at input sample s0 (its symbol 0 of carrier 0 centred at s0 + 640 + 40 with the lead-in), z index m has its centre at input sample 120 + 5 m.

**Search.** After each new z index j, the newest start that fits is T = j - smax - (nsym - 1) x 16, where smax = the largest stagger / 5 = 11. Carrier c's symbol k then sits at z index T + stagger_c / 5 + 16 k. For each carrier c and k = 1..nsym-1 take the product of the symbol with the previous one, p = unit(z[i] x conj(z[i - 16])) (unit length, 0 when i < 16), and for the start T:
- A = sum over marker symbols of p x ph[c][k] x conj(ph[c][k-1]);
- B = sum over data symbols of p^4 x (ph[c][k] x conj(ph[c][k-1]))^4 (the fourth power removes the QPSK data; the sixteen scrambling phases keep the fourth power from being 1);
- chi = |A|^2 / (number of marker symbols) + |B|^2 / (number of data symbols).
T starts at 16 and moves up by one z sample at a time. Keep the best chi and its T. When the best is at or above `chi_min` and has not been beaten for 32 z samples (two symbols), it is a detection: try to decode at T, then T - 1, then T + 1, stop on the first good one. Good: next search starts at T + nsym x 16; not good: next search starts at T + 32. After a detection the best is cleared. A best that stays below `chi_min` for 32 z samples is dropped too.

**Decode at T.** For each carrier c and k = 0..nsym-1 take a = z[T + stagger_c / 5 + 16 k] x ph[c][k]. Differential products ds[c][k] = a_k x conj(a_(k-1)) (k >= 1); pw[c][k] = |a_k|^2.
1. Frequency offset: acc = sum over marker symbols of unit(ds); r = unit(conj(acc)); multiply every ds by r.
2. g = mean |ds| over all k >= 1 and carriers; divide every ds (k >= 1) and every pw (all k) by g.
3. Noise: over marker symbols whose e = pw[k] + pw[k-1] > 1e-9, s2 = mean of 2 (Im ds)^2 / e; s2 = 1 if there is none; at least 1e-4. The raw SNR reading is 10 log10(1 / s2).
4. Soft bits for each data cell: nv = s2 (pw[k] + pw[k-1]) + 1e-9; amp = sqrt(pw[k] x pw[k-1]); dv[v] = |ds - amp x constellation(v)|^2 for v = 0..3; l0 = (min(dv[2], dv[3]) - min(dv[0], dv[1])) / nv; l1 = (min(dv[1], dv[3]) - min(dv[0], dv[2])) / nv; both clipped to plus or minus 5. llr[perm[2n]] = l0, llr[perm[2n+1]] = l1 (positive favours 0).
5. LDPC decode (normalised min-sum 0.75, up to 100 iterations, all checks must hold), information bits to bytes, then the CRC check of section 2.

**SNR reading.** The raw reading is a measure of phase noise on the markers, converted to the scale of the other modes (the burst's S/N in 3 kHz) by interpolating the table of raw -> burst readings 5.9 -> -6.4, 6.6 -> -5.4, 7.3 -> -4.4, 8.0 -> -3.4, 8.7 -> -2.4, 9.5 -> -1.4, 10.4 -> -0.4, 11.2 -> 0.6, 12.1 -> 1.6, 13.0 -> 2.6, 13.9 -> 3.6, 14.8 -> 4.6, 15.7 -> 5.6, 16.6 -> 6.6 dB (outside the ends, the nearest end's offset). PSKC uses the same table.

**Sync.** A PSK decoder never reports a sync (a frame is found only once it has ended); a session's listener therefore treats a PSK round as unsensed (`MERCURY_SPEC_LADDER.md` section 12).

**Control plane.** The decoder of the control mode (DATAC16) also runs a PSKC receiver on the same audio; a frame from either is a control frame. One of each in the same step is delivered one after the other.

## 6. Limits and measurements Mercury quotes

PSK3 reads 90 % at -4.5 dB burst S/N on white noise, about 5 dB more faded (CCIR Moderate and Poor 0.2 and 0.4 dB burst). PSKC reads 90 % at -2 dB carrier S/N on white noise and +1 to +2 dB under CCIR Poor and Moderate, against the control mode's -6 and +2 / +1. The carousel's thresholds built on those are in `MERCURY_SPEC_LADDER.md` section 2.

## 7. Data files

`src/mercury/data/mercury_psk_H_IRA_2172_1080.txt` and `mercury_psk_H_IRA_648_128.txt`, in the format of the OFDM tables (`# code N_PARITY MAX_ROW_WEIGHT CODE_LENGTH`, then one line a check with the information bit indices), extracted mechanically from `modem/freedv/H_IRA_2172_1080.c` and `H_IRA_648_128.c` by `tools/mercury_oracle/extract_ldpc.py`. Provenance and licence headers as `mercury_ofdm_H_IRA_3072_1536.txt`. The codes are repeat-accumulate with information columns of weight 3 (2172) and 6 (648) placed by progressive edge growth.
