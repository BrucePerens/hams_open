<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
# Mercury session layer

Part of the Mercury-compatible modem, `ham_digital_modes::mercury` (`mercury_modem.md` is the overview).

## `hangup_ms` [@ANCHOR: mercury_session_hangup_ms]

`hangup_ms(level, queued)`: how long a hang-up takes in the mode in use. The held-back wait for what is queued is `drain_estimate_ms`
at rung `level` for `queued` bytes, at most the session's own drain deadline (`drain_budget_for`, about 149 s at the floor). Then the
guard, the DISCONNECT frame (a floor frame) and the wait for its answer. A rung or a queue that is not known counts as the slowest case,
the whole deadline. The relay's VARA host waits at least this long for DISCONNECTED before it stops the modem.

## `TxFrame` [@ANCHOR: mercury_session_tx_frame]

A frame to send: its 98 payload bytes, the CRC seed it goes under (0: plain) and the silence before it.

## `Act` [@ANCHOR: mercury_session_act]

What the session wants put on the air. The caller reports `on_tx_done` when it has been sent.

## `Host` [@ANCHOR: mercury_session_host]

What the session tells the host.

## `St` [@ANCHOR: mercury_session_state]

The session's state: idle, calling, answering a call, listening on after the ACCEPTs, connected, ending, or answering the peer's DISCONNECT.

## `Tx` [@ANCHOR: mercury_session_tx_kind]

What is on the air: a CALL, an ACCEPT, a DISCONNECT, the pattern answering a DISCONNECT, or the carousel's keydown or pattern.

## `Settings` [@ANCHOR: mercury_session_settings]

The settings the host can change that the session uses.

## `Session` [@ANCHOR: mercury_session_session]

One end of a Mercury session at the floor.

## `new` [@ANCHOR: mercury_session_new]

A session with no settings; `entropy` seeds the session ids and nonces.

## `rand` [@ANCHOR: mercury_session_rand]

The next pseudo-random number (xorshift64).

## `set` [@ANCHOR: mercury_session_set]

The host's settings.

## `seed` [@ANCHOR: mercury_session_seed]

The CRC seed frames of this session carry, 0 when there is none (the receiver tries it, and the plain check as well).

## `is_connected` [@ANCHOR: mercury_session_is_connected]

Whether a session is up.

## `is_idle` [@ANCHOR: mercury_session_is_idle]

Whether nothing is going on: no call, no session, no teardown.

## `transmitting` [@ANCHOR: mercury_session_transmitting]

Whether the transmitter is in use for the session.

## `take` [@ANCHOR: mercury_session_take]

Takes what the session wants done since the last call.

## `expect_pattern` [@ANCHOR: mercury_session_expect_pattern]

Whether a pattern can come now (the detector runs only then).

## `next_deadline` [@ANCHOR: mercury_session_next_deadline]

The earliest time the session wants `tick` called.

## `carrier` [@ANCHOR: mercury_session_carrier]

What the channel carries now (0 nothing, 1 sync, 2 preamble, 3 NAV, 4 busy), for the carousel's carrier sense.

## `send_plain` [@ANCHOR: mercury_session_send_plain]

Sends one frame with the plain check (CALL, ACCEPT, DISCONNECT), padded to 98 bytes.

## `disconnect_frame` [@ANCHOR: mercury_session_disconnect_frame]

The 8 byte DISCONNECT: type 0, subtype 4, our session id; byte 6 is the SNR (not measured: 0).

## `send_disconnect` [@ANCHOR: mercury_session_send_disconnect]

Sends the session's DISCONNECT frame.

## `ended` [@ANCHOR: mercury_session_ended]

Back to idle; the host hears it ended unless `quiet`.

## `dialed` [@ANCHOR: mercury_session_dialed]

Whether `crc` is the check of one of our callsigns; the one it is.

## `connect` [@ANCHOR: mercury_session_connect]

CONNECT: place a call to `theircall`.

## `send_call` [@ANCHOR: mercury_session_send_call]

Sends a CALL and arms the repeat one call interval later.

## `app_write` [@ANCHOR: mercury_session_app_write]

Bytes from the host's data port.

## `disconnect` [@ANCHOR: mercury_session_request_disconnect]

DISCONNECT (or ABORT): end the session, after delivering what is queued unless `abort`.

## `begin_disconnect` [@ANCHOR: mercury_session_begin_disconnect]

Starts the end of a connected session: the caller sends its DISCONNECT after a guard, the callee asks the carousel for a slot.

## `on_frame` [@ANCHOR: mercury_session_on_frame]

A frame decoded `age_ms` after it ended. `seeded` says its check held with the session's seed (else it is a plain frame).

## `on_session_frame` [@ANCHOR: mercury_session_on_session_frame]

A frame whose check held with the session seed: it completes a callee's connect, and otherwise goes to the carousel.

## `on_car_frame` [@ANCHOR: mercury_session_on_car_frame]

Gives a seeded frame to the carousel and ends the session if the carousel says the peer's application has hung up and all is delivered.
When a block fails its decode or its check the carousel delivers nothing more (`failed`), so the session ends at once, as an ABORT:
one DISCONNECT and the host is told DISCONNECTED (before, it stayed up for as long as the peer kept talking).

## `connect_callee` [@ANCHOR: mercury_session_connect_callee]

The callee hears the caller's first session frame: CONNECTED to the host and the carousel starts.

## `start_held` [@ANCHOR: mercury_session_start_held]

Gives the carousel the bytes the host wrote before the session was up.

## `on_accept` [@ANCHOR: mercury_session_on_accept]

An ACCEPT: it connects a caller whose session id and callsign checks match, and a late one for a call given up is answered by a DISCONNECT.

## `on_call` [@ANCHOR: mercury_session_on_call]

A CALL: answered (PENDING to the host, an ACCEPT a guard later) when it is for one of our callsigns and we listen; a repeat re-arms the retries.

## `on_disconnect` [@ANCHOR: mercury_session_on_disconnect]

The peer's DISCONNECT: the session is answered by an ACK pattern a guard later and then ends; our own crossed DISCONNECT counts as the answer.

## `on_pattern` [@ANCHOR: mercury_session_on_pattern]

An ACK (0) or BREAK (1) pattern was heard.

## `on_tx_done` [@ANCHOR: mercury_session_on_tx_done]

What we were sending has finished.

## `check_drained` [@ANCHOR: mercury_session_check_drained]

Ends a held-back hang-up once everything is delivered.

## `pump` [@ANCHOR: mercury_session_pump]

Takes the carousel's actions: keydowns and patterns to the air, delivered bytes and confirmations to the host, the callee's DISCONNECT slot.

## `tick` [@ANCHOR: mercury_session_tick]

Time passes: runs whatever is due.

## `tick_calling` [@ANCHOR: mercury_session_tick_calling]

The caller's timer: repeat the CALL (held while the channel is busy), or give up after the retries or 300 s.

## `tick_accepting` [@ANCHOR: mercury_session_tick_accepting]

The callee's timer: send the ACCEPT, wait out its window, then listen on as a late-connect fallback or drop the call.

## `tick_connected` [@ANCHOR: mercury_session_tick_connected]

A connected session's timer: the 240 s lost-peer watchdog, the held-back hang-up, the carousel's own time.

## `tick_disconnecting` [@ANCHOR: mercury_session_tick_disconnecting]

The end of a session's timer: the caller's DISCONNECT and its repeats, the callee's wait for a slot and for the answer.

## `pad` [@ANCHOR: mercury_session_pad]

A frame padded with zeros to the 98 bytes of a floor frame.

## `set_mfsk_only` [@ANCHOR: mercury_session_set_mfsk_only]

Whether this station transmits only MFSK (the default) or also the OFDM modes (a modem that sends and decodes them).

## `listen_mode` [@ANCHOR: mercury_session_listen_mode]

The mode the payload decoder should listen on for the peer's data (control frames come on DATAC16 as well).

## `fast_calls` [@ANCHOR: mercury_session_fast_calls]

The CALLs that go on DATAC16 before the floor: half the retries, 2 to 4 (none from a station that transmits only MFSK).

## `call_interval` [@ANCHOR: mercury_session_call_interval]

The wait after a CALL for its ACCEPT: the interval of the carrier the ACCEPT may come back on (the CALL's own when it is MFSK or one of the first two, else my bandwidth's floor): an MFSK frame plus 10.5 s (24 s on the 1 kHz floor, 37.5 s on the 500 Hz MFSK), or 8 s on DATAC16.

## `call_carrier` [@ANCHOR: mercury_session_call_carrier]

The carrier of the next CALL (`MERCURY_SPEC_SESSION.md`, the 500 Hz MFSK): DATAC16 for the fast CALLs; then at BW500 the 500 Hz MFSK and DATAC16 in turn (only the floor from a station that transmits only MFSK); wider, Mercury's default 500 Hz CALLs: the 1 kHz floor, then the 500 Hz MFSK twice, and again.

## `norm_bw` [@ANCHOR: mercury_session_norm_bw]

A bandwidth as the session uses it: 500, 2300 or 2750 Hz, anything else 2300.

## `floor_of` [@ANCHOR: mercury_session_floor_of]

The MFSK floor of a bandwidth: the 500 Hz MFSK at 500 Hz, the 1 kHz floor otherwise.

## `floor` [@ANCHOR: mercury_session_floor]

The session's floor: the 500 Hz MFSK when the session bandwidth is 500 or the ACCEPT went on it, else the 1 kHz floor. The modem sends the patterns in its geometry and decodes it.

## `disc_interval` [@ANCHOR: mercury_session_disc_interval]

The DISCONNECT's repeat interval on the mode it goes on: 32 s on the 500 Hz MFSK, 18 s otherwise.

## `ctl_mode` [@ANCHOR: mercury_session_ctl_mode]

The mode of the session's own control frames (DISCONNECT): the floor when I transmit only MFSK or the peer hears me below the control mode, else DATAC16; after the lost-peer watchdog always DATAC16, where the peer always listens.

## `send_disconnect_on` [@ANCHOR: mercury_session_send_disconnect_on]

Sends the session's DISCONNECT frame; `lost`: after the lost-peer watchdog.

## `Heard` [@ANCHOR: mercury_session_heard]

How a CALL or ACCEPT was heard: its carrier, my SNR reading of it, and whether its sender transmits only MFSK.

## `Peer` [@ANCHOR: mercury_session_peer]

What an ACCEPT says of the session: the level the caller's rounds start on, whether the callee hears the caller below the control mode, and the callee's reading of the CALL.



## CALL back-off [@ANCHOR: mercury_session_rivals] [@ANCHOR: mercury_session_rivals_heard] [@ANCHOR: mercury_session_rivals_seen] [@ANCHOR: mercury_session_rival_hold] [@ANCHOR: mercury_session_rival_spread]

A station we call may be taking another caller. The session remembers the eight latest CALL/ACCEPT exchanges it heard (`Rivals`), and holds its own CALLs for 180 s past the last proof (at most 600 s into the call) plus a spread of up to 30 s that is the same at every look (`rival_hold`, `rival_spread`), as Mercury 1.9.27 does.
