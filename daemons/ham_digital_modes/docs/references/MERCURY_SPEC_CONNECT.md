# Mercury spec addendum: callsign coder and CALL / ACCEPT frames (clean-room)

Continues `MERCURY_PROTOCOL_SPEC.md` section 8 (same basis: read Mercury 1.9.26, our words, no code copied). Verified by `daemons/hams_local_relay/tools/mercury_oracle/diff.py`: 306 callsigns code identically to Mercury's coder, Mercury answers our CALL with an ACCEPT we read, reads our ACCEPT to its CALL and reports CONNECTED.

## Callsign coder

An arithmetic coder, uniform model. Symbols 0..36 are `A`..`Z`, `0`..`9`, `-` in that order; symbol 37 is the end marker; the total frequency is 38, each symbol has frequency 1. The callsign is upper-cased first; a character outside the alphabet makes the callsign unencodable.

Encoder: low = 0, high = 2^32 - 1, pending = 0. For each symbol s (the callsign's characters, then the end marker): range = high - low + 1; high = low + range*(s+1)/38 - 1; low = low + range*s/38 (integer division). Then renormalise in a loop: if high < 2^31, emit 0 followed by `pending` ones, pending = 0; else if low >= 2^31, emit 1 followed by `pending` zeros, pending = 0, subtract 2^31 from both; else if low >= 2^30 and high < 3*2^30, pending += 1 and subtract 2^30 from both; else stop. After each emit/shift: low <<= 1, high = (high << 1) | 1. After the end marker: pending += 1; if low < 2^30 emit 0 then `pending` ones, else emit 1 then `pending` zeros. Bits are packed most significant first, last byte zero padded; the bytes are the code.

Decoder: read 32 bits into value (past the end of the data it reads up to 24 zero bits, then fails); loop: scaled = ((value - low + 1)*38 - 1) / range; symbol = floor(scaled); stop at the end marker; else output the character and narrow low/high as the encoder does, with the same renormalisation shifting value alike and reading one bit per shift. A decode that runs out of bits after emitting characters returns what it has.

## Callsign check

CRC-16 (section 5 of the main spec, plain, no seed) of the upper-cased callsign's ASCII bytes, stored little-endian.

## Frames (14 bytes; an MFSK modem frame carries them zero padded to 98 payload bytes)

Byte 0 = (6 << 5) | extension; extension bits 1..0 = bandwidth token (1 = 500, 2 = 2300, 3 = 2750 Hz), bits 3..2 = minor revision (2), bit 4 = "this station transmits only MFSK". A receiver ignores other packet types and minors below 2.

CALL: byte 1 = session (7 bits, top bit 0); bytes 2-3 = callsign check of the called station; bytes 4..13 = coded callsign of the caller (at most 10 bytes: a longer code is refused, never truncated), zero padded.

ACCEPT: byte 1 = 0x80 | session; bytes 2-3 = check of the caller; 4-5 = check of the called station; 6-7 = nonce (little-endian); byte 8 = start rung (bits 2..0, 0..7) | 8 if the callee hears the caller below the control mode (upper nibble must be 0); byte 9 = SNR the callee read the CALL at, round(dB) + 128 clamped 1..255, 0 unknown; bytes 10-13 = 0 (an ACCEPT with any of these set is dropped).

Handshake observed with Mercury (MFSK carrier): caller sends CALL (a station with `mfsk_tx_only` sends them on MFSK from the first; others send the first two on DATAC16); the called station, listening, answers on the carrier the CALL came on with the ACCEPT about one channel guard after decoding; the caller then reports CONNECTED to its host.
