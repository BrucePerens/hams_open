# Mercury spec part 2: the OFDM data modes (clean-room, our words)

Continues `MERCURY_PROTOCOL_SPEC.md` (part 1 listed these modes by size only, marked TODO-PART-2 in its scope and in section 11). Private; the relay and console release hold applies.

Basis: written from reading Mercury 1.9.26 (Rhizomatica, GPL-3.0; `https://github.com/Rhizomatica/mercury`) and the codec2 OFDM modem inside it (David Rowe and others, LGPL-2.1), under Bruce's ruling of 2026-11-28: reading and documenting the source is allowed as long as no code is copied. Nothing here is copied code and nothing links to either project; our implementation (`daemons/ham_digital_modes/src/mercury/ofdm.rs`) is written from this text. The OFDM modes are codec2's stock "DATAC" waveforms (DATAC0, 1, 3, 4, 13, 14) plus Mercury's own (DATAC15, 16, 17, QAM16C2, their wide versions, DATAN1, QAM16N1, QAM16N2); all share one modem and differ only in the parameters of section 2. Two kinds of fixed data are referenced as data files, not described by a rule: the LDPC parity tables and the transmit filter taps (sections 5 and 7). They are factual parameter tables of a coding scheme and of filters; each file's header names its source file in Mercury 1.9.26 and `tools/mercury_oracle/extract_ldpc.py` regenerates them mechanically.

Everything is 8000 Hz audio, every mode is centred on 1500 Hz, and a burst is: preamble (one frame), packet (np frames), postamble (one frame).

## 1. Vocabulary

- Symbol: one OFDM symbol time. `ts` is its body length (the part a receiver transforms), `tcp` the cyclic prefix before it. Samples: m = round(8000 ts), ncp = round(8000 tcp), sps = m + ncp.
- Frame: `ns` consecutive symbols. The first symbol of every frame is the pilot row, the other ns - 1 carry data. A frame has ns * sps samples (spf).
- Packet: np frames; one packet carries exactly one LDPC codeword plus the unique word.
- Carrier: nc data carriers, plus one unused (zero) column on each side (the "edge pilot" columns, switched off in every mode listed).

## 2. Mode parameters

| Mode | Mercury -m | carriers nc | ns | np | bits/sym | ts ms | cp ms | unique word bits | code | amp | clip1 | clip2 | filter | frame bytes | burst samples |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| DATAC1 | 0 | 27 | 5 | 38 | 2 | 16 | 6 | 16 (head) | H_4096_8192_3d | 145e3 | 2.7 | 0.8 | P900S1100 | 512 | 35200 |
| DATAC3 | 1 | 9 | 5 | 29 | 2 | 16 | 6 | 40 (head+tail) | H_1024_2048_4f | 300e3 | 2.2 | 0.8 | P400S600 | 128 | 27280 |
| DATAC0 | 2 | 9 | 5 | 4 | 2 | 16 | 6 | 32 (16 head) | H_128_256_5 | 300e3 | 2.2 | 0.85 | P400S600 | 16 | 5280 |
| DATAC4 | 3 | 4 | 5 | 47 | 2 | 16 | 6 | 32 (head+tail) | H_1024_2048_4f | 600e3 | 1.2 | 1.0 | P200S400, centred | 56 | 43120 |
| DATAC13 | 4 | 3 | 5 | 18 | 2 | 16 | 6 | 48 (head+tail) | H_256_512_4 | 750e3 | 1.2 | 1.0 | P200S400, centred | 16 | 17600 |
| DATAC14 | 5 | 4 | 5 | 4 | 2 | 18 | 5 | 32 (head+tail) | HRA_56_56 | 600e3 | 2.0 | 1.0 | P200S400, centred | 5 | 5520 |
| DATAC15 | 7 | 3 | 5 | 34 | 2 | 16 | 6 | 48 (head+tail) | H_256_768_22 | 750e3 | 1.2 | 1.0 | P200S400, centred | 32 | 31680 |
| DATAC16 | 8 | 3 | 5 | 28 | 2 | 16 | 6 | 32 (head+tail) | H_256_768_22 | 750e3 | 1.2 | 1.0 | P200S400, centred | 16 | 26400 |
| DATAC17 | 9 | 36 | 8 | 32 | 2 | 16 | 4 | 160 (head+tail) | H_16200_9720 | 145e3 | 2.7 | 0.8 | P1150S1350 | 1186 | 43520 |
| QAM16C2 | 10 | 36 | 8 | 16 | 4 | 16 | 4 | 168 (head+tail) | H_16200_9720 | 135e3 | 2.0 | 1.0 | P1150S1350 | 1185 | 23040 |
| DATAC17W | 13 | 44 | 8 | 26 | 2 | 16 | 4 | 160 (head+tail) | H_16200_9720 | 145e3 | 2.7 | 0.8 | P1400S1600 | 1172 | 35840 |
| QAM16C2W | 14 | 44 | 8 | 13 | 4 | 16 | 4 | 168 (head+tail) | H_16200_9720 | 135e3 | 2.0 | 1.0 | P1400S1600 | 1171 | 19200 |
| DATAN1 | 15 | 9 | 8 | 24 | 2 | 16 | 4 | 40 (24 head) | H_IRA_3072_2048 | 300e3 | 2.2 | 0.8 | P400S600 | 245 | 33280 |
| QAM16N1 | 16 | 9 | 8 | 12 | 4 | 16 | 4 | 40 (24 head) | H_IRA_3072_1536 | 300e3 | 2.2 | 1.0 | P400S600 | 181 | 17920 |
| QAM16N2 | 17 | 9 | 8 | 12 | 4 | 16 | 4 | 48 (24 head) | H_IRA_3072_2048 | 300e3 | 2.2 | 1.0 | P400S600 | 244 | 17920 |

"Frame bytes" is what the modem takes: payload plus the 2 byte CRC-16 (so the payload a user sees is 2 less: 510, 126, 14, 54, 14, 3, 30, 14, 1184, 1183, 1170, 1169, 243, 179, 242). "Burst samples" is preamble + packet + postamble, (np + 2) * ns * sps; the audio Mercury plays also begins with 800 samples of silence (section 8). The modes listed in `-m` are Mercury's mode indices (`mercury -l`); DATAC0, DATAC13 and DATAC14 are modes it sends and decodes only for broadcast and tests.

Derived quantities (all integer):
- bits per frame = (ns - 1) * nc * bps; bits per packet = np * that.
- symbols per packet = bits per packet / bps.
- data bits of the codeword = bits per packet - unique word bits - parity bits of the code; frame bytes = data bits / 8 (always whole; a check of any table above).
- carrier plan: rs = 1 / ts; nlower = round(1500 / rs - nc / 2) - 1, rounding half away from zero. Column c (0 .. nc + 1) is the sub-carrier at frequency (nlower + c) * rs Hz. Columns 0 and nc + 1 are never lit; the data carriers are columns 1 .. nc. For DATAC13 (ts 16 ms, rs 62.5): nlower = 22, carriers at 1437.5, 1500, 1562.5 Hz.

## 3. The OFDM symbol

For a row (a symbol) holding complex values v[c] in columns c = 0 .. nc + 1, the m body samples are
`x[n] = (1 / m) * sum over c of v[c] * exp(+j 2 pi (nlower + c) n / m)`, n = 0 .. m - 1.
The symbol sent is the last ncp samples of the body followed by the whole body (a cyclic prefix; ncp < m always). Each symbol starts its phase at n = 0 (no phase carried from the symbol before; every sub-carrier is a whole number of cycles per body, so the prefix is continuous). The result is complex baseband whose audio is the real part (section 7).

Pilot row (first symbol of every frame): v[c] = p[c] for c = 1 .. nc, v[0] = v[nc + 1] = 0, where p is the fixed ±1 sequence (indexed by column)
`-1 -1 +1 +1 -1 -1 -1 +1 -1 +1 -1 +1 +1 +1 +1 +1 +1 +1 +1 -1 -1 +1 -1 +1 -1 +1 +1 +1 +1 +1 +1 +1 +1 +1 +1 -1 +1 +1 +1 +1 +1 -1 -1 -1 -1 -1 -1 +1 -1 +1 -1 +1 -1 -1 +1 -1 +1 +1 +1 +1 -1 +1 -1 +1` (64 values, p[0] first).
Data row: v[0] = v[nc + 1] = 0 and v[1 .. nc] are the next nc constellation points of the packet's point stream. Rows are sent in time order, frame after frame; within a data row the carriers go low frequency to high.

Constellations (the bits of a symbol are numbered b0 first, b0 the most significant; the index is read as a binary number):
- 2 bits (QPSK, Gray coded): index 0 = +1, 1 = +j, 2 = -j, 3 = -1.
- 4 bits (16QAM, index = b0 b1 b2 b3): in units of 1/sqrt(5), the points (re, im) for indices 0 .. 15 are (1,0) (2,1) (2,-1) (3,0) (0,-1) (-1,-2) (1,-2) (0,-3) (0,1) (1,2) (-1,2) (0,3) (-1,0) (-2,-1) (-2,1) (-3,0). (Mean power 1, same as QPSK and the pilots.)

## 4. The packet's points and the unique word

The packet carries `symbols per packet` points. Its payload part, the codeword's points after interleaving (section 5), fills every position except the unique word's. The unique word (UW) is a fixed bit string of the mode's UW length, mapped to points exactly as codeword bits are (first bit most significant), placed at point positions
`pos[i] = floor((i + 1) * step / bps)`, i = 0 .. (UW bits / bps) - 1,
with integer division, step = nc + 1, or nc - 1 when uwsyms * (nc + 1) / bps is not below np * (ns - 1) * nc (uwsyms = UW bits / bps; none of the listed modes needs the second rule). Point positions count the packet's point stream, i.e. the data rows only (no pilot rows). The UW bits: the 24 bit word `110010101111000011110000` (the 16 bit word is its first 16 bits, `1100101011110000`); a mode's UW is the word copied into bits 0 .. len - 1 and, for "head+tail" modes, copied again so it ends at the last UW bit (a later copy overwrites an earlier one where they overlap); all other bits are 0. The UW lets a receiver confirm a frame; a receiver may ignore it (ours does, relying on the CRC).

## 5. Frame, code, interleaver

1. Frame: the payload bytes plus the CRC-16 of part 1 section 5 over the payload (init 0xFFFF, polynomial 0x1021, session seed XORed into the stored value), high byte first. Bits are taken most significant first, first byte first: "data bits" in section 2.
2. Code: an accumulator code. The full code has code length n, P parity bits and K = n - P information bits (the data file header `# name P maxrow n` gives them: for example H_256_768_22 has P = 512, n = 768, K = 256). Parity bit p (p = 0 .. P - 1) = parity bit p - 1 (0 for p = 0) XOR the information bits whose indices are listed in row p of the data file `src/mercury/data/mercury_ofdm_<code>.txt`. A mode whose data bits are fewer than K (a "shortened" use of the code: H_16200_9720 with 9480 or 9488 data bits against K = 9720, DATAC16's 128 against 256, DATAN1's 1960 against 2048) pads the information bits with 1s up to K when computing the parity and does not send the padding. The codeword that is sent is the data bits followed by the P parity bits; its length is "bits per packet - UW bits".
3. Mapping: the codeword's bits are taken bps at a time, first bit most significant, to constellation points (section 3).
4. Interleaver ("golden prime"): with n = number of codeword points, b = the smallest prime greater than floor(n / 1.62); point i goes to position (b * i) mod n of the interleaved stream. The interleaved stream is then laid into the packet around the UW (section 4).

The code files hold `# name P maxrow n`, then P lines of 0-based information indices (rows of different weight are ragged).

## 6. Preamble and postamble

Each is one frame, built like a data frame of the mode with all its ns - 1 data rows filled from a pseudo-random bit stream, unclipped and unfiltered at this stage (section 7 applies the chain to it as it does to a packet). The bit stream: s = seed; for each bit: s = (1103515245 * s + 12345) mod 32768 (64 bit arithmetic first), bit = 1 when s > 16384 else 0; the preamble starts from seed 2, the postamble from seed 3. Bits are grouped bps at a time, first bit most significant, into points as in section 3, nc points per data row, rows in order. Both begin with the pilot row, so the postamble's pilot row terminates the last packet frame's pilot interpolation.

## 7. Transmit chain

For each of preamble, packet and postamble in turn (as one stretch of complex samples each):
1. Multiply by amp. 2. Multiply by clip1, then limit the magnitude: any sample with |x| above 16384 is scaled to magnitude 16384 (the complex value keeps its phase). 3. Filter by the complex band-pass: output[n] = sum over k = 0 .. T - 1 of input[n - k] * w[k], input samples before the burst's start (or the previous stretch) being whatever the filter last saw (zero in a fresh process; the filter state carries from stretch to stretch and from burst to burst; it is not reset); w[k] = h[k] * exp(+j 2 pi fc (k - (T - 1) / 2) / 8000), h the low-pass taps below, T their count, fc the centre. 4. Multiply by clip2. 5. Limit the magnitude to 16384 again. 6. The audio sample is the real part, converted to a 16 bit integer by truncating toward zero.

The centre fc is 1500 Hz; for the "centred" modes (the narrow DATAC4, 13, 14, 15, 16) it is the mean of the frequencies of columns 0 .. nc + 1, i.e. rs * (nlower + (nc + 1) / 2), so the narrow filter sits on the carriers: 1468.75 Hz for DATAC4, 1500 Hz for DATAC13, 15 and 16, 1472.2 Hz for DATAC14.

Filter taps: the low-pass prototypes are Hamming-windowed sinc FIRs at 8000 Hz with DC gain 1: 100 taps each with cutoffs of about 200 Hz (P200S400), 500 Hz (P400S600), 1000 Hz (P900S1100) and 1250 Hz (P1150S1350), and 240 taps with 1400 Hz (P1400S1600). A receiver or other transmitter may design its own; the exact taps Mercury uses are in `src/mercury/data/mercury_ofdm_filters.txt` and our transmitter uses them so its bursts match Mercury's to the least significant bit.

## 8. What Mercury puts on the audio device

Mercury hands the int16 samples above to its output stage, which scales them by 1.5849 (+4 dB) into 32 bit words (the int16 value times 65536 times 1.5849, saturating), so the burst's peak on its audio device is about -2 dBFS. The audio begins 800 samples (0.1 s) after the first sample the output stage writes (the TX delay). A frame Mercury is asked to send by the KISS broadcast command 3 is the payload only; Mercury computes the CRC and appends it (part 1 section 9). Tests compare burst audio after dividing by 1.5849.

## 9. Receiver (informative; each implementation may differ)

The interoperability requirement is on the transmitted waveform and on decoding what a compliant waveform carries.

Mercury's receiver: finds the burst by correlating the incoming samples with the known preamble waveform (its own frame, sections 3 and 6), searching a dial offset of +-50 Hz by default, accepts the best peak above a per-mode threshold (0.08 to 0.5), then tracks timing and offset frame by frame from the pilot rows: it transforms each symbol at a sample point inside the cyclic prefix, estimates each carrier's phase and amplitude from the pilots of this frame, the next frame (the postamble's for the last frame) and the neighbouring columns, divides the data symbols by it, turns them into soft values, removes the UW, de-interleaves and runs a belief-propagation LDPC decoder; it accepts a frame when the CRC holds. It also restricts which of these modes its connection logic listens on (part 1 and the carousel part): DATAC1, 3, 4, 15, 17, QAM16C2, DATAC17W, QAM16C2W, DATAN1, QAM16N1, QAM16N2 as the "payload" plane, DATAC16 as the control plane.

Our receiver (`Tx::demodulate`): the analytic signal of the whole input; a search over dial offsets -100 .. +100 Hz in 3 Hz steps of the normalised correlation with the known preamble (by FFT, after band-limiting to the mode's band +-150 Hz), taking the best three peaks; for each, a residual offset estimate from the phase advance between consecutive pilot rows (two passes), the symbol DFT at the sample point 0.5 cyclic-prefix lengths before the body, the per-carrier channel from the pilot rows (a least squares line through up to four of them around the frame, read at each data row), division, max-log soft values weighted by the carrier's gain, the UW positions removed, de-interleaved, normalised min-sum decoding of the accumulator code (factor 0.75, up to 100 iterations), CRC check. The UW is not used.

## 10. Verification

`tools/mercury_oracle/diff.py --ofdm` runs, for each registered mode:
1. Transmit: Mercury's binary (FIFO audio device, `-P none`, private network namespace, never a radio) is given a payload by KISS command 3 and its audio is captured; our burst for the same payload must equal it (after /1.5849) within 1 least significant bit of the 16 bit sample.
2. Decode: Mercury's own modem (the library, driven by `tools/mercury_oracle/ofdm_oracle.c` on audio files) decodes our bursts and ours decodes Mercury's, clean, with white noise, a dial offset and a dropped stretch. Decode rates of the two decoders are compared at noise levels around each one's threshold.

(Results per mode are in the pull request that added the mode.)

## 11. Not covered here

HARQ soft combining of repeated frames (Mercury's, off by default); the carousel ARQ's use of these modes (part 1 section 8 and the other agent's ARQ part); the multi-frame bursts (`frames per burst` > 1: Mercury sends one frame per burst); the 700D, 2020 and other FreeDV modes the codec2 modem also has; text channel bits (none of these modes carries any); amplitude and clipper behaviour for levels other than the defaults in section 2.
