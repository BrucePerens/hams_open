# Mercury spec addendum: session-bound patterns, directed HAIL, NAV, session seed (clean-room)

Continues `MERCURY_PROTOCOL_SPEC.md` section 7 (same basis: read Mercury 1.9.26, our words). Verified by `daemons/hams_local_relay/tools/mercury_oracle/diff.py`: the session lists for 51 keys, 11 directed hails and the 12 NAV lists equal Mercury's own pattern code (63 lines, 0 differences).

## Pattern sequences

An 8 tone list L gives 16 symbols: symbol p carries tone (L[p mod 8] + 13 p) mod 32. A pattern burst is those symbols sent as in section 3.1 of the main spec (no preamble). A directed HAIL has 20 symbols: the 16 of the global HAIL list, then symbols 16..19 carry (b_i + 13 s) mod 32 where s is the symbol index and b_i the i-th (i = 0..3) group of 5 bits, low bits first, of the 32 bit FNV-1a hash (offset 2166136261, prime 16777619, bytes of the callsign upper-cased) taken mod 32.

## NAV classes

Twelve fixed 8 tone lists (data file `src/mercury/data/mercury_nav_tones.txt`; source `mfsk_nav_tones` in Mercury 1.9.26's `modem/mfsk/mfsk.c`, GPL-3.0; factual interoperability data, not copyrightable under 17 U.S.C. 102(b), and to the extent any copyright applies licensed AGPL-3.0-or-later), class k meaning the keydown that follows ends within 2000, 2574, 3313, 4264, 5487, 7062, 9089, 11698, 15055, 19376, 24937 or 32094 ms. A sender picks the smallest class that covers its keydown; a longer need uses the last class.

## Session-bound ACK and BREAK lists

Both ends derive them from the 16 bit session seed (zero extended to 32 bits as the key). Key 0 means the global lists. Otherwise: state = 0x6D6572637572793A XOR key; repeat up to 20000 times: draw 8 distinct tones by a partial Fisher-Yates over 0..31 (for i in 0..8: j = i + splitmix64(state) mod (32 - i); swap pool[i], pool[j]; tone i = pool[i]), where splitmix64 adds 0x9E3779B97F4A7C15 to the state and returns the usual mix (z = (z ^ z>>30) * 0xBF58476D1CE4E5B9; z = (z ^ z>>27) * 0x94D049BB133111EB; z ^ z>>31). Expand the candidate to 16 symbols. Accept it when, counting the most symbols two expanded sequences agree on over every time shift and every tone shift of up to +-4 (tones shifted outside 0..31 never agree): against itself (excluding the zero shift of both) at most 3; against the expanded global ACK, BREAK and HAIL lists, against the preamble tones (4,20,12,28 repeated) and the postamble tones (12,28,20,4 repeated) at most 3; against each NAV class at most 4; and for the second list also against the first at most 3. The first accepted candidate is the ACK list, the second the BREAK list. If fewer than two are found the global lists are used.

Detection: a window of 16 symbols matches when at least 8 symbols (NAV: 9) have the expected tone (allowing a whole-pattern dial offset of +-2 tones) as the strongest of the 32.

## Session seed

seed = CRC-16 (section 5) of the bytes: session id, nonce low byte, nonce high byte, the carousel piece size byte (23 when the caller's start rung is 0, the floor, else 24; `MERCURY_SPEC_CAROUSEL.md`), the upper-cased caller callsign, the byte `/`, the upper-cased callee callsign; a result of 0 becomes 0x5A5A. The callee's nonce is in the ACCEPT. Both ends set the seed when the session is set up (callee when it sends the ACCEPT, caller when it receives it) and clear it when the session ends; while set, every frame's CRC is XORed with it, and the session ACK/BREAK lists apply.
