# Mercury spec addendum: callsign coder and CALL / ACCEPT frames (clean-room)

Continues `MERCURY_PROTOCOL_SPEC.md` section 8 (same basis: read Mercury 1.9.26, updated for 1.9.27, our words, no code copied). Verified by `daemons/hams_local_relay/tools/mercury_oracle/diff.py`: 306 callsigns code identically to Mercury's coder, Mercury answers our CALL with an ACCEPT we read, reads our ACCEPT to its CALL and reports CONNECTED.

## Callsign coder

An arithmetic coder, uniform model. Symbols 0..36 are `A`..`Z`, `0`..`9`, `-` in that order; symbol 37 is the end marker; the total frequency is 38, each symbol has frequency 1. The callsign is upper-cased first; a character outside the alphabet makes the callsign unencodable.

Encoder: low = 0, high = 2^32 - 1, pending = 0. For each symbol s (the callsign's characters, then the end marker): range = high - low + 1; high = low + range*(s+1)/38 - 1; low = low + range*s/38 (integer division). Then renormalise in a loop: if high < 2^31, emit 0 followed by `pending` ones, pending = 0; else if low >= 2^31, emit 1 followed by `pending` zeros, pending = 0, subtract 2^31 from both; else if low >= 2^30 and high < 3*2^30, pending += 1 and subtract 2^30 from both; else stop. After each emit/shift: low <<= 1, high = (high << 1) | 1. After the end marker: pending += 1; if low < 2^30 emit 0 then `pending` ones, else emit 1 then `pending` zeros. Bits are packed most significant first, last byte zero padded; the bytes are the code.

Decoder: read 32 bits into value (past the end of the data it reads up to 24 zero bits, then fails); loop: scaled = ((value - low + 1)*38 - 1) / range; symbol = floor(scaled); stop at the end marker; else output the character and narrow low/high as the encoder does, with the same renormalisation shifting value alike and reading one bit per shift. A decode that runs out of bits after emitting characters returns what it has.

## Callsign check

CRC-16 (section 5 of the main spec, plain, no seed) of the upper-cased callsign's ASCII bytes, stored little-endian.

## Frames (14 bytes; an MFSK modem frame carries them zero padded to 98 payload bytes)

Byte 0 = (6 << 5) | extension; extension bits 1..0 = bandwidth token (1 = 500, 2 = 2300, 3 = 2750 Hz), bits 3..2 = minor revision (**3** from Mercury 1.9.27; 2 in 1.9.25 and 1.9.26), bit 4 = "this station transmits only MFSK". A receiver ignores other packet types and, from 1.9.27, minors below 3 (see "Minor 3" below).

CALL: byte 1 = session (7 bits, top bit 0; the low bit is the encryption offer, see below: a station without encryption sends an even id, and its ids are 2..126); bytes 2-3 = callsign check of the called station; bytes 4..13 = coded callsign of the caller (at most 10 bytes: a longer code is refused, never truncated), zero padded.

ACCEPT: byte 1 = 0x80 | session; bytes 2-3 = check of the caller; 4-5 = check of the called station; 6-7 = nonce (little-endian); byte 8 = start rung (bits 2..0, 0..7) | 8 if the callee hears the caller below the control mode | 16 if the callee takes the encryption the CALL offered (1.9.27; bits 7..5 must be 0); byte 9 = SNR the callee read the CALL at, round(dB) + 128 clamped 1..255, 0 unknown; bytes 10-13 = 0 (an ACCEPT with any of these set is dropped).

Handshake observed with Mercury (MFSK carrier): caller sends CALL (a station with `mfsk_tx_only` sends them on MFSK from the first; others send the first two on DATAC16); the called station, listening, answers on the carrier the CALL came on with the ACCEPT about one channel guard after decoding; the caller then reports CONNECTED to its host.

## Minor 3 (Mercury 1.9.27)

Read from Mercury 1.9.27 (`datalink_arq/arq_protocol.[ch]`, `arq_fsm.c`, `arq.c`), our words.

- **The minor is 3 and the lowest minor accepted is 3.** The 2 bit field is full: 3 is its last value, so the next incompatible change needs another mechanism. A CALL or ACCEPT of minor 0..2 (Mercury 1.9.20 to 1.9.26) is dropped: a CALL addressed to us is logged ("from a station of protocol minor N ... the versions do not connect") and not answered; an ACCEPT is ignored. There is no downgrade: minor 3 moved rung 2 of the BW2300 and BW2750 ladders from DATAC4 to PSK3 and added a control frame (PSKC) a minor 2 station cannot decode, and the wire names a level, not a mode (`MERCURY_SPEC_LADDER.md` section 12), so a pair of different minors would lose every round on that rung. Mercury says so itself: 1.9.27 connects to 1.9.27 only.
- **A minor-2 ACCEPT to our CALL ends the call.** If the ACCEPT passes the session id and called-station checks of our CALL but carries a minor below 3, the call is over: the host is told DISCONNECTED and no more CALLs go (the callee would otherwise keep answering every CALL, and a scanning gateway that answers holds its scanner on the channel).
- **Encryption bits.** The caller decides once per CONNECT whether to offer encryption and sets the low bit of the session id accordingly (the id is the same on every frame of the session); the callee answers in ACCEPT byte 8 bit 4. Encryption is optional and off by default in Mercury; a station that does not implement it sends both bits 0 (an even session id and bit 4 clear), does not refuse a CALL for carrying an offer (it ACCEPTs with bit 4 clear, which declines it), and ignores an ACCEPT with bit 4 set whose session id carries no offer (it cannot answer a CALL that offered nothing). We do not implement it. An ACCEPT with bits 7..5 or bits 10-13 set is not an ACCEPT.
- **Session ids** we choose are even, in 2..126.

## CALL held for a busy callee (Mercury 1.9.27)

Not on the wire. A station remembers the CALL and ACCEPT exchanges between other stations that it decodes, so a CALL of its own to one of them waits.

- **Memory.** Eight rows. One row per (kind, called CRC, caller CRC): an ACCEPT row (called station -> caller) or a CALL row (to the called station from the caller; the caller CRC is 0 when the CALL's coded callsign could not be read, e.g. another protocol version). Each row keeps the time of its first CALL of a run (a new run starts after 180 000 ms of silence from it) and of its latest frame; a new row replaces the oldest. A CALL or ACCEPT that is not for us but passes its checks is recorded whatever our state; frames of another protocol version count when the called CRC can be read (bytes 2-3).
- **The news about a station X** (its callsign CRC) is the latest of: X's own exchange (an ACCEPT row where X is called or the caller, or a CALL row where X is the caller): its latest frame time, "own"; a third station's CALL to X: the time of the first CALL of the run, not extended by its repeats (a station that calls and is never answered says the callee is idle, not busy).
- **The hold.** Our CALL to X (any CALL of the call, the first included) waits until the news time + 180 000 ms (the hold), but not longer than 600 000 ms after the CONNECT began, plus a spread of 0..30 000 ms: spread = x mod 30001, x = a 64 bit mix of (the start time of the call state, our callsign's CRC-16 << 40, 0x9E3779B97F4A7C15) with a splitmix64 finalisation (x ^= x >> 30; x *= 0xBF58476D1CE4E5B9; x ^= x >> 27; x *= 0x94D049BB133111EB; x ^= x >> 31). While held no CALL is keyed and no retry is used up; a new frame of X's exchange renews the hold. The call's own time limit (`call_max_s`, default 300 s) runs on and ends the call as it did; with it 0 the 600 000 ms ceiling still ends the hold. No frame of ours renews the hold.
- Why: a caller that hears nothing escalates to the floor MFSK and keys 13.5 and 27 s CALLs over a session between X and another station (Mercury's field case: three minutes).
- **Callee linger** (Mercury 1.9.27, `ARQ_TD_LINGER`): not implemented by us. A callee whose DISCONNECT was never answered keeps its session seed for 60 s and re-sends the DISCONNECT, at most twice, in the slots of the caller's polls.
