# Mercury HF modem: protocol specification (clean-room, our words)

Status: part 1 (2026-11-28); parts 2 (`MERCURY_SPEC_CONNECT.md`, `MERCURY_SPEC_PATTERNS.md`) and 3 (`MERCURY_SPEC_CAROUSEL.md`, `MERCURY_SPEC_SESSION.md`) continue it. Private; the relay and console release hold applies, nothing here is published.

Basis: written from reading the source and docs of Mercury 1.9.26 (Rhizomatica, GPL-3.0; `https://github.com/Rhizomatica/mercury`) under Bruce's ruling of 2026-11-28: reading and documenting the source is allowed as long as no code is copied, so our implementation is written from this text and is not under the GPL. Where a large data table cannot be described by a rule (the LDPC graph) it is referenced as data with its source cited (see "LDPC code"). Mercury itself is only used as an oracle in offline tests (fake audio, never a transmitter).

Scope of this part: everything a station needs to send and hear the Mercury MFSK frame ("the floor mode"), the frame check, the ACK/BREAK/HAIL/NAV tone patterns, the byte layouts of the session frames, the broadcast/KISS and VARA host surface, and a map of what is still to be specified (section 11). The OFDM data modes (DATAC1/3/4/13/14/15/16/17, QAM16C2, DATAN1, QAM16N1/2) are codec2 modes (codec2 is LGPL-2.1) with Mercury additions; they are listed with their sizes here and specified bit by bit in `MERCURY_SPEC_OFDM.md`.

## 1. Layers

1. Audio: 8000 Hz, mono, signed 16 bit (Mercury's FIFO audio device uses 32 bit words; the scale is irrelevant to detection). Every mode is centred on 1500 Hz.
2. Modem: turns one fixed-size "modem frame" (bytes) into a burst: preamble, data, postamble. The frame size depends on the mode.
3. Frame check: the last two bytes of a modem frame are a CRC-16 of the rest (section 5).
4. Data link: the carousel ARQ (sessions, rounds, polls, rungs): the state machine, block layer and frame layouts at the MFSK floor are in `MERCURY_SPEC_CAROUSEL.md`.
5. Host interface: a VARA-style TCP TNC (control port N, data port N+1) and a KISS broadcast port (section 9).

## 2. Mode table (sizes only)

| Mode | Payload bytes (with the 2 CRC bytes counted in) | FEC (coded, data bits) | Air time | Notes |
|---|---|---|---|---|
| DATAC0 | 14 | 256,128 | 0.44 s | codec2 |
| DATAC1 | 510 | 8192,4096 | 4.18 s | codec2 |
| DATAC3 | 126 | 2048,1024 | 3.19 s | codec2 |
| DATAC4 | 54 | 1472,448 | 5.17 s | codec2 |
| DATAC13 | 14 | 384,128 | 2.0 s | codec2 |
| DATAC14 | 3 | 112,56 | 0.69 s | codec2 |
| DATAC15 | 30 | 768,256 | 3.74 s | Mercury, rate 1/3 |
| DATAC16 | 14 | 640,128 | 3.08 s | Mercury; the control frame size |
| DATAC17 | 1184 | 16200,9720 shortened | 5.45 s | Mercury |
| QAM16C2 | 1183 | 16200,9720 shortened | 2.85 s | |
| DATAN1, QAM16N1, QAM16N2 | 243, 179, 242 | 3072 coded | 4.15 / 2.25 / 2.25 s | 500 Hz bandwidth ladder |
| MFSK (floor) | 98 | 1600,800 | about 13.1 s | section 3 |
| MFSK500 (MFSK_N32) | 98 | 1600,800 | 26.24 s | section 3.7: 15.625 Hz spacing, 500 Hz wide; the floor of BW500 sessions and of the 500 Hz CALLs |
| MFSK2K (MFSK_W2) | 98 | 1600,800 | 6.56 s | section 3.6: 62.5 Hz spacing, 2 kHz wide; level 1 of the BW2300 and BW2750 ladders |

The rest of this document specifies the first MFSK row exactly. MFSK500 and MFSK2K differ only in the FFT size and carrier (section 3.1); section 3.6 gives MFSK2K's numbers, section 3.7 MFSK500's.

## 3. The MFSK burst

### 3.1 Geometry

- Sample rate 8000 Hz. FFT size Nfft = 256 (bin spacing 31.25 Hz). MFSK500 uses Nfft = 512 (15.625 Hz); MFSK2K uses Nfft = 128 (62.5 Hz). The rest of this section is for Nfft = 256.
- One symbol is Nfft samples plus a cyclic guard of Nfft/4 (64) samples at the front: 320 samples, 40 ms, 25 symbols per second. The guard is a copy of the last 64 samples of the symbol body.
- 50 frequency-domain slots (Nc = 50) are placed on the FFT spectrum, DC-centred: slot k (0..49) is FFT index (k - 25) mod 256, i.e. slots 0..24 are the negative frequencies -25..-1 and slots 25..49 are 0..24.
- The 32 tones use slots 9 + t, t = 0..31 (the middle 32 of the 50), i.e. FFT indices f = t - 16, from -16 to +15.
- A tone is a single non-zero bin of amplitude sqrt(50) (real, phase 0) in the frequency-domain symbol; every other slot is zero. The time symbol is the unnormalised inverse DFT x[n] = sum_f X[f] e^(+j 2 pi f n / 256).
- Carrier: the baseband symbol stream is turned into audio by taking the real part against the conjugate of a carrier phasor p[n] = e^(+j 2 pi Fc n / 8000), where n counts samples from the first sample of the burst (it does not restart per symbol) and Fc = 1500 - 0.5 * 8000/Nfft = 1484.375 Hz. Output sample = A * Re(x[n] * conj(p[n])) with A = 2200 (peak about -6.5 dBFS; never raise it without remeasuring: more clips). This mirrors the spectrum, so tone t is on the air at 1984.375 - 31.25 t Hz: tone 0 is the highest (1984.4 Hz), tone 31 the lowest (1015.6 Hz).
- Symbol joins: neighbouring symbols are cross-faded to keep the out-of-band spectrum low. Symbol s continues cyclically (the first 32 samples of its body, i.e. the samples after its end) for 32 samples faded out under a raised cosine, while the next symbol's first 32 guard samples fade in with the complementary raised cosine and the two are summed. Rise ramp r[j] = 0.5 (1 - cos(pi (j + 0.5)/32)), j = 0..31; fade-in multiplies by r[j], fade-out by r[31 - j]. The burst's very first symbol fades in (nothing before it), its very last symbol fades out over its last 32 samples. The cross-fade lies inside the guard, which the receiver discards, so it does not change what a receiver's FFT sees.

### 3.2 Burst layout

preamble (P symbols) + data (320 symbols) + postamble (P symbols), with P = 4 at M = 32. Total 328 symbols = 104 960 samples = 13.12 s.

### 3.3 Preamble and postamble

Both are one lit tone per symbol (no hopping, no data). Preamble tones, in time order: 4, 20, 12, 28 (M = 32). Postamble: each preamble tone plus M/4 = 8 (mod 32): 12, 28, 20, 4. (They differ so a receiver can tell the two apart; for M = 8 and 4 the shift is 2.) Other M, for the narrow variants not needed by us: M=16 preamble 2,10,6,14; M=8 (8 symbols) 1,5,3,7,0,6,2,4; M=4 (8 symbols) 0,2,1,3,3,1,2,0.

### 3.4 Data symbols

The 100 byte modem frame (98 payload bytes, CRC-16, section 5) becomes 800 information bits, MSB first within each byte, first byte first. LDPC encoding (section 4) gives 1600 coded bits. The interleaver (section 6) fixes which coded bit goes in which transmitted slot; slot count = 320 symbols x 5 bits = 1600, so there is no padding at M = 32.

Symbol s (0..319) carries 5 bits b0..b4 (slot order, b0 first). Form the 5 bit number v = b0*16 + b1*8 + b2*4 + b3*2 + b4. v is a Gray code of the tone index: tone index g = Gray-to-binary(v) (g = v ^ (v>>1) ^ (v>>2) ^ (v>>3) ^ (v>>4)). The tone sent is (g + 13 s) mod 32: a hop of 13 tones per symbol (13 is coprime to 32), s counted from the first data symbol. The hop spreads a narrowband interferer over all tones.

Receiver view: undo the hop, then the soft value of bit k of the symbol (k = 0 is the MSB) is computed from the 32 bin energies E[m] (m is the unhopped tone index; its Gray code is m ^ (m>>1)): llr = (max E over m whose Gray code has bit k = 0 minus max E over m with bit k = 1) / (2 * noise), clamped to +-5, positive favours 0. noise is the mean energy of the symbol's 31 weakest-of-32 bins (all bins but the largest). The demodulator reads each symbol with an FFT over the 256 samples after the guard.

### 3.5 Receiver synchronisation (informative; each implementation may differ)

Mercury searches for the preamble with a non-coherent matched filter (per-symbol energy correlation, accept threshold 0.5, over a +-94 Hz dial offset in half-bin steps), may also lock on the postamble, and refines timing drift ("rate") up to 2%. A receiver that knows the sample timing exactly (offline test) can skip all of this. The interoperability requirement is only on the transmitted waveform and on decoding what a compliant waveform carries.

Measured check (2026-11-28): a Rust implementation of exactly this section, run against the audio Mercury 1.9.26 writes for the same frame, matches it sample for sample apart from Mercury's output gain (a constant factor, 1.585 = +4 dB at its default) and rounding below one least significant bit. Mercury starts its burst 800 samples (0.1 s) after the first output sample. Mercury's own KISS frame is the 98 payload bytes; it appends the 2 CRC bytes itself.

Intentional difference: our receiver decodes at least what Mercury's does. In the offline comparison (47 checks) the only 2 differences were Mercury failing to decode its own audio with a dial offset (+30 Hz, -60 Hz) where ours decoded it. Being more robust does not affect interoperability and is kept.

### 3.6 MFSK2K (Mercury's MFSK_W2, `-m 18`, internal mode number 104)

The 2 kHz geometry of the same burst: level 1 of the BW2300 and BW2750 ladders, between the floor and the OFDM levels. It carries the floor's frame in half the airtime. Everything in sections 3.1 to 3.4 and 4 to 6 applies unchanged: the same 100 byte frame and CRC, the same LDPC code, interleaver, Gray mapping, 13 tone hop, preamble and postamble tones, 32 tones in slots 9..40 of 50, a tone amplitude of sqrt(50), A = 2200, and a 32 sample cross-fade with the same ramp. Only these differ:

- Nfft = 128 (bin spacing 62.5 Hz). Guard = Nfft/4 = 32 samples, so one symbol is 160 samples (20 ms, 50 symbols per second), and the burst of 328 symbols is 52 480 samples (6.56 s). The cross-fade stays 32 samples, so it now fills the whole guard.
- The 50 slots sit on the 128 point spectrum the same way: slot k is FFT index (k - 25) mod 128, and tone t is FFT index t - 16. The time symbol is x[n] = sum_f X[f] e^(+j 2 pi f n / 128).
- Carrier Fc = 1500 - 0.5 * 8000/128 = 1468.75 Hz. 1024 samples hold exactly 188 of its cycles, so a 1024 entry table of p[n] repeats without a phase jump. n still counts from the burst's first sample. Tone t is on the air at 2468.75 - 62.5 t Hz: tone 0 at 2468.75 Hz, tone 31 at 531.25 Hz.
- The ACK, BREAK, HAIL and NAV patterns of a session at this level are not in this geometry: patterns are always sent in the geometry of the session's floor, the 1 kHz floor or MFSK500 (section 7), never in MFSK2K's.
- Mercury sends it, like the floor, 800 samples after the first output sample.

Receiver notes (informative): Mercury searches the same +-94 Hz of dial offset, which is +-3 half-bins (31.25 Hz) here, and band-limits its input to about +-1250 Hz around the carrier. With the cross-fade filling the guard, the FFT window has no clean slack before the body, so timing must be found to within a few samples. Our receiver searches the same +-94 Hz in 15.625 Hz steps (quarter bins), finds the timing to one sample, and band-passes 400 to 2600 Hz.

Measured check (2026-11-28, `tools/mercury_oracle/diff.py --w2` against Mercury 1.9.26 `-m 18`): our burst equals Mercury's sample for sample for 5 payloads (gain 1.5849, maximum error 0.001 of a least significant bit, burst at sample 800). In cross decoding (3 payloads; clean, -6 and -10 dB, +30 and -60 Hz, a 3 s drop; audio from both), 35 of 36 cases agree (34 in an earlier run with the coarser 31.25 Hz dial grid). Every difference was at -10 dB on Mercury's audio, which Mercury decoded and ours did not. Our receiver decodes 16 of 16 at -9 dB, about half at -9.5 dB and none at -10 dB (white noise, SNR in 3 kHz). That is the floor's threshold (-12.3 dB) plus the 3 dB of half the airtime, and the same with the true timing and offset given, so the limit is the soft decision and the code, not sync. Mercury's -10 dB decodes suggest it is about 0.5 dB better right at the threshold; not explained yet (same LLRs, same 50 min-sum iterations, letting the CRC decide gains nothing).

### 3.7 MFSK500 (Mercury's MFSK_N32, `-m 12`, internal mode number 103)

The 500 Hz geometry of the same burst: level 0 (the floor) of every BW500 session, and of a wider session whose ACCEPT went on it (`MERCURY_SPEC_SESSION.md`, "The 500 Hz MFSK"). Everything in sections 3.1 to 3.4 and 4 to 6 applies unchanged, as for MFSK2K: the same 100 byte frame and CRC, LDPC code, interleaver, Gray mapping, 13 tone hop, preamble and postamble tones, 32 tones in slots 9..40 of 50, tone amplitude sqrt(50), A = 2200, and a 32 sample cross-fade with the same ramp. Only these differ:

- Nfft = 512 (bin spacing 15.625 Hz). Guard = Nfft/4 = 128 samples, so one symbol is 640 samples (80 ms, 12.5 symbols per second), and the burst of 328 symbols is 209 920 samples (26.24 s). The cross-fade stays 32 samples, a quarter of the guard.
- Slot k is FFT index (k - 25) mod 512, tone t is FFT index t - 16; x[n] = sum_f X[f] e^(+j 2 pi f n / 512).
- Carrier Fc = 1500 - 0.5 * 8000/512 = 1492.1875 Hz. 1024 samples hold exactly 191 of its cycles (the same 1024 entry table rule as the other two). n counts from the burst's first sample. Tone t is on the air at 1742.1875 - 15.625 t Hz: tone 0 at 1742.19 Hz, tone 31 at 1257.81 Hz.
- Mercury sends it, like the others, 800 samples after the first output sample.
- Patterns (section 7) in a session whose floor is MFSK500 use this geometry: 16 symbols of 640 samples, 1.28 s (a directed HAIL 1.6 s).

Receiver notes (informative): Mercury band-limits its input to +-400 Hz around the carrier (a 191 tap low-pass at baseband), decimates by 4 and reads each symbol with a 128 point FFT at 2 kHz (the same 15.625 Hz bins), and searches the same +-94 Hz of dial offset, which is +-12 half-bins (7.8125 Hz) here. Its pattern detector searches +-2.5 bins (about 39 Hz) around the offset its last MFSK frame measured. A receiver at 8 kHz with a 512 point window and a 1100 to 1900 Hz band-pass reads the same symbols.

## 4. LDPC code (rate 1/2, N = 1600, K = 800)

Systematic: coded bits 0..799 are the information bits, 800..1599 parity. It is a quasi-cyclic irregular repeat-accumulate code with circulant size 100 from Mercury v1 (author Fadi Jerji).

The graph is data, not a rule: 800 parity checks, each listing the variable indices it covers (3 to 8 of the 800 information indices followed by one or two parity indices). It is stored as `daemons/ham_digital_modes/src/mercury/data/mercury_ldpc_8_16.txt`, extracted mechanically from the table `C_8_16` of Mercury's `modem/mfsk/mfsk_ldpc_8_16.c`. Source: Mercury 1.9.26 (GPL-3.0). It is a factual parameter table of a coding scheme, needed for interoperability: not copyrightable under 17 U.S.C. 102(b), and to the extent any copyright applies, licensed AGPL-3.0-or-later (file header; `LICENSING.md`).

Structure used by encoder and decoder:
- Check row i (0..799) contains exactly one or two parity variables: 800 + i, and (for i > 0) 800 + i - 1; the others are information indices.
- Encoding (accumulator): parity[i] = parity[i-1] XOR (XOR of the information bits listed in row i), with parity[-1] = 0. This satisfies every check.
- Decoding: any LDPC decoder over the same graph. Mercury uses normalised min-sum, factor 0.75, up to a configured iteration count (we use 50), and stops when all checks hold. LLR sign convention: positive favours 0.

(Mercury also has codes of rate 1/16, 2/16, 3/16, 5/16 with the same N = 1600, data files likewise; unused in the ladder, which uses 8/16 only.)

## 5. Frame check and the session seed

The 100 byte frame ends in a 2 byte CRC-16 over the first 98, big-endian. The CRC is the "CRC-16/CCITT-like" of codec2's FreeDV: initial value 0xFFFF; for each byte: x = (crc >> 8) XOR byte; x ^= x >> 4; crc = (crc << 8) XOR (x << 12) XOR (x << 5) XOR x (16 bit arithmetic, x an 8 bit value before shifting). This is the standard CRC-CCITT (polynomial 0x1021, init 0xFFFF, no reflection, no final XOR).

Session seed: after a session is set up, both ends XOR a 16 bit seed into the transmitted CRC. A receiver in a session accepts a frame whose CRC equals (computed XOR seed), and, when configured to, also a plain one (seed 0). The seed derives from the session (`MERCURY_SPEC_PATTERNS.md`, "Session seed"); seed 0 means the plain CRC.

## 6. Interleaver

A permutation perm of 0..n-1 (n = 1600 slots) built identically on both ends from a fixed seed, integer arithmetic only: start with perm = identity; xorshift64 state s = 0x9E3779B97F4A7C15; for i from n-1 down to 1: s ^= s << 13; s ^= s >> 7; s ^= s << 17 (64 bit, wrapping shifts); j = s mod (i + 1); swap perm[i] and perm[j]. Transmitted slot t carries coded bit perm[t]. The receiver puts the LLR of slot t at coded index perm[t].

## 7. ACK, BREAK, HAIL and NAV patterns

These are short bursts of one tone per symbol with no data and no preamble: 16 symbols (0.64 s) at M = 32. The tone of symbol p is (L[p mod 8] + 13 p) mod 32 for an 8 entry list L. The envelope, carrier and cross-fade are as in section 3.1; they are sent as a burst of their own. Geometry: the session's floor's, so 31.25 Hz tones (0.64 s) normally and MFSK500's 15.625 Hz tones (section 3.7, 1.28 s) in a session whose floor is MFSK500; outside a session (HAIL) and with no session floor set, the 1 kHz floor's. Mercury switches its pattern geometry, sending and detecting, when a session seed is set (callee: as its ACCEPT goes; caller: on the ACCEPT) to that session's floor, and never switches back by itself: after an MFSK500 session its HAILs stay in MFSK500's geometry until the next session sets it. Inside a session the two agree; ours uses the session floor's geometry while a seed is set and the 1 kHz floor's otherwise (it sends no HAIL, so the difference is not visible).

Global lists at M = 32:
- ACK: 8, 14, 10, 24, 26, 2, 18, 30. Detected when at least 8 of 16 symbols have their expected tone as the peak bin (a +-2 bin dial search).
- BREAK: 12, 28, 4, 6, 20, 16, 22, 30. Threshold 8.
- HAIL ("I am Mercury" beacon): 0, 10, 2, 22, 6, 12, 14, 26. Threshold 8. A directed hail appends 4 more symbols: the 5 bit fields (hash >> (5 i)) & 31, i = 0..3, taken mod 32, of the 32 bit FNV-1a hash (offset 2166136261, prime 16777619) of the upper-cased callsign.
- NAV class k (0..11): twelve fixed lists, class k says "this keydown ends within 2000, 2574, 3313, 4264, 5487, 7062, 9089, 11698, 15055, 19376, 24937, 32094 ms" (k = 0..11). Threshold 9. The lists are in Mercury's `mfsk_nav_tones` (modem/mfsk/mfsk.c) and are carried as data in `src/mercury/data/mercury_nav_tones.txt`.
- Session-bound ACK and BREAK lists replace the global ones inside a session: derived from a 32 bit session key by a deterministic search (`MERCURY_SPEC_PATTERNS.md`: a seeded splitmix64 random choice of 8 distinct tones, rejected unless cross-matches against the other lists stay within bounds).

Narrow variants (M = 16, 8, 4) have their own lists; not needed for the 32-tone floor.

## 8. Session frame layouts (bytes)

Framer byte (byte 0 of every frame): bits 7..5 packet type, bits 4..0 extension. Types used: 3 broadcast control (RQ_CONFIG), 4 broadcast data, 6 CALL2 (connect), plus the carousel's data and control frames, which are 98 byte MFSK frames or codec2 frames with their own first-byte layout (`MERCURY_SPEC_CAROUSEL.md`, section 4).

CALL / ACCEPT (14 bytes, a DATAC16 frame; padded to 98 payload bytes on MFSK):
- CALL: byte 0 = type 6 | extension (bandwidth token 2 bits: 0 none, 1 = 500, 2 = 2300, 3 = 2750; minor revision 2 bits = 3 (2 in Mercury 1.9.25 and 1.9.26); "transmit only MFSK" bit); byte 1 = session id (7 bits), top bit 0; bytes 2-3 = CRC-16 of the called callsign (little endian); bytes 4..13 = the caller's callsign, arithmetic-coded (`MERCURY_SPEC_CONNECT.md`).
- ACCEPT: byte 1 = 0x80 | session id; bytes 2-3 CRC-16 of the caller's callsign; 4-5 CRC-16 of the callsign the caller called; 6-7 the callee's session nonce; 8 = caller's start rung (3 bits) + flag bit "callee hears the caller below control mode"; 9 = SNR the callee read the CALL at (dB + 128, 0 unknown); 10-13 zero.
- Versions: only CALL2 minor 3 or later is accepted (Mercury 1.9.27: minors 0 to 2 are refused both ways; `MERCURY_SPEC_CONNECT.md`, "Minor 3"). Mercury's compatibility groups, each connecting only within itself: 1.9.27 and later; 1.9.25 and 1.9.26; 1.9.20 to 1.9.24; 1.9.19; 1.9.18; 1.9.17 and older.

DATA, POLL, HANDOVER, STATUS and the carousel: layouts as read in the CAROUSEL-ARQ document of Mercury (summary: DATA = 1 byte frames-left/ start rung, 1 byte poll id + highest block, then per block a 4 byte descriptor and the pieces; blocks end in a CRC-32; POLL/HANDOVER/STATUS = 14 byte DATAC16 frames with type, poll id, rung, frames asked, SNR (6 bits, dB + 24), loss, window base and a 7 bit need count per block). Written out in full, with the Reed-Solomon erasure code of the carousel pieces, for the MFSK floor in `MERCURY_SPEC_CAROUSEL.md` (the OFDM rungs' frames differ only in size).

Disconnect: 8 byte header, byte 1 subtype 4, byte 3 session id, rest zero (byte 6 SNR, dB + 128).

## 9. Host interface

- VARA-style TCP: control port (default 8300 for VARA, Mercury's base port) speaks MYCALL, LISTEN, CONNECT, DISCONNECT, BUFFER, SN, BITRATE, TUNE (1 kHz tuning carrier, hard 60 s unkey timer), MONITOR; data port is base + 1, raw bytes. Our `vara_host.rs` already implements the command surface; a modem core plugs in through the `ModemCore` trait.
- Broadcast port (default 8100): KISS (FEND 0xC0, commands, escapes 0xC0 -> 0xDB 0xDC, 0xDB -> 0xDB 0xDD). Command 3 = one modem frame, sent untouched; commands 0, 1, 2 = a message that the modem frames with a 1 byte header and 2 byte length. Frames use header byte type 3 (config) / 4 (data) and a RaptorQ carousel (RFC 6330); the byte-exact layout is in the BROADCAST-WIRE-FORMAT document of Mercury.

## 10. Test method (what the oracle is used for)

All offline and never keyed: Mercury is run with its FIFO audio device (`-x fifo`), no PTT (`-P none`), inside a throwaway network namespace; its transmit audio is captured from the output FIFO, and audio to decode is written into the input FIFO. The harness in `daemons/hams_local_relay/tools/mercury_oracle/` compares tone sequences and decode results with our core.

## 11. Not yet specified

OFDM data modes bit by bit: done, see `MERCURY_SPEC_OFDM.md` (the carousel above the floor needs them: its rungs 1 to 6, link adaptation between them, inline polls, both-ways keydowns, control-deafness and SNR reporting are described in Mercury's own docs and omitted from `MERCURY_SPEC_CAROUSEL.md`, which covers a station that transmits only MFSK); the monitor frame format; the session FSM's retry timings for CALL, ACCEPT and DISCONNECT are in `MERCURY_SPEC_SESSION.md`.
