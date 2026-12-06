<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
# Mercury carousel ARQ and link adaptation

Part of the Mercury-compatible modem, `ham_digital_modes::mercury` (`mercury_modem.md` is the overview).

## Mercury carousel ARQ (`src/mercury/arq.rs`)

The erasure-coded block layer, the control and data frame layouts and the caller-as-timing-master turn rules at the MFSK floor (the carousel part of the Mercury specification in docs/design). Tests: `src/mercury/arq_tests.rs`; side-by-side with Mercury's own carousel: the arq_diff script of the Mercury oracle tools.

## `gf` [@ANCHOR: mercury_arq_gf]

The GF(256) log and antilog tables for the field polynomial 0x11D, built once.

## `gf_mul` [@ANCHOR: mercury_arq_gf_mul]

Product of two field elements.

## `gf_inv` [@ANCHOR: mercury_arq_gf_inv]

Inverse of a non-zero field element.

## `gen_coef` [@ANCHOR: mercury_arq_gen_coef]

Coefficient of data piece `i` in piece `idx` of a block of `k` data pieces: the identity for data pieces, a Cauchy row 1/(j+y_i) for repair piece j = idx - k with y_i = 256 - k + i.

## `rs_piece` [@ANCHOR: mercury_arq_rs_piece]

Piece `idx` (data or repair) of the block whose `k` data pieces are `data`.

## `rs_decode` [@ANCHOR: mercury_arq_rs_decode]

Rebuild the `k` data pieces from `k` distinct pieces `(index, bytes)`; None when the indices repeat or are out of range.

## `crc32_step` [@ANCHOR: mercury_arq_crc32_step]

CRC-32 (IEEE, reflected) continued from `crc` (start 0xFFFFFFFF, final XOR by the caller).

## `block_check` [@ANCHOR: mercury_arq_block_check]

A block's check: CRC-32 over the session key (4 bytes, little endian), the block id, K and the application bytes.

## `round_air` [@ANCHOR: mercury_arq_round_air]

Air time of `n` frames of rung `lv` with their gaps.

## `encode_ctl` [@ANCHOR: mercury_arq_encode_ctl]

The 14 bytes of a control message (POLL, REQ or STATUS); the SNR field always says "no reading".

## `decode_ctl` [@ANCHOR: mercury_arq_decode_ctl]

A control message from 14 bytes; None for a field out of range (a corrupt frame that passed its CRC).

## `decode_data` [@ANCHOR: mercury_arq_decode_data]

A data frame: two header bytes then up to eight segments of a 4 byte header and pieces; None for an invalid segment.

## `put_seg_hdr` [@ANCHOR: mercury_arq_put_seg_hdr]

A segment header: block id (4 bits), K-1, piece count, first piece index, pad bytes.

## `resolve16` [@ANCHOR: mercury_arq_resolve16]

A block id sent modulo 16 as the full id nearest the window base.

## `new` [@ANCHOR: mercury_arq_new]

A session end ready to `start`.

## `start` [@ANCHOR: mercury_arq_start]

Begin the session (the caller arms its first keydown, the callee starts listening).

## `app_write` [@ANCHOR: mercury_arq_app_write]

The application's bytes to send; follow with `on_app_data`.

## `take_out` [@ANCHOR: mercury_arq_take_out]

The actions asked since the last call.

## `failed` [@ANCHOR: mercury_arq_failed]

Why the session can no longer be trusted (a block failed its check or did not decode), if so.

## `is_drained` [@ANCHOR: mercury_arq_is_drained]

Delivered both ways: nothing of mine open, everything the peer opened here.

## `is_idle` [@ANCHOR: mercury_arq_is_idle]

Nothing in flight either way.

## `tx_inflight` [@ANCHOR: mercury_arq_tx_inflight]

Bytes taken from the application that the peer has not confirmed.

## `expect_pattern` [@ANCHOR: mercury_arq_expect_pattern]

Whether a pattern can arrive now (the detector runs only then).

## `next_deadline` [@ANCHOR: mercury_arq_next_deadline]

The earliest armed deadline, if any.

## `peer_ending` [@ANCHOR: mercury_arq_peer_ending]

The caller has heard the callee say its application hung up (M_END).

## `overruns` [@ANCHOR: mercury_arq_overruns]

Keydowns of the caller's longer than the slot check allowed (always 0).

## `wish_end` [@ANCHOR: mercury_arq_wish_end]

The session's application has hung up: the caller's next ack says so, the callee's polls say so.

## `request_end` [@ANCHOR: mercury_arq_request_end]

The callee: its next slot carries the session's DISCONNECT.

## `state_line` [@ANCHOR: mercury_arq_state_line]

One line of state for the side-by-side harness (the same fields, in the same order, as the oracle driver prints).

## `arm` [@ANCHOR: mercury_arq_arm]

Arm timer `t` for time `at` (0 is stored as 1: 0 means disarmed).

## `peer_keyed` [@ANCHOR: mercury_arq_peer_keyed]

What says the peer is on the air, noting the carrier time when it does.

## `has_data` [@ANCHOR: mercury_arq_has_data]

Blocks open or application bytes waiting.

## `unopened` [@ANCHOR: mercury_arq_unopened]

Application bytes not yet cut into a block.

## `keydown_cap` [@ANCHOR: mercury_arq_keydown_cap]

Frames a keydown on the floor holds under this station's cap.

## `peer_keydown_cap` [@ANCHOR: mercury_arq_peer_keydown_cap]

The most frames a keydown of the peer may hold on the floor (the protocol cap, whatever this station holds itself to).

## `pieces_per_frame` [@ANCHOR: mercury_arq_pieces_per_frame]

Pieces one floor frame carries: four.

## `s_ctl_ms` [@ANCHOR: mercury_arq_s_ctl_ms]

The longest control keydown of the callee, with lead and tail.

## `s_ctl_for` [@ANCHOR: mercury_arq_s_ctl_for]

The callee's control keydown when its answer goes on the floor.

## `s_round_ms` [@ANCHOR: mercury_arq_s_round_ms]

The callee's keydown for a round of `n` frames of rung `lv`, with lead and tail.

## `r_cap_ms` [@ANCHOR: mercury_arq_r_cap_ms]

The longest S keydown of any rung's full round (a pattern's answer when no round was heard).

## `r_floor_ms` [@ANCHOR: mercury_arq_r_floor_ms]

The callee's longest floor round, with lead and tail.

## `slot_period` [@ANCHOR: mercury_arq_slot_period]

The period of an anchor's continuation slots: the round, room for the decode and the answer, guarded.

## `turn_quantum` [@ANCHOR: mercury_arq_turn_quantum]

How long a driver with data of its own holds the turn: 30 s, or two full rounds if longer.

## `turn_cap` [@ANCHOR: mercury_arq_turn_cap]

The latest a turn ends: the quantum plus 15 s.

## `keydown` [@ANCHOR: mercury_arq_keydown]

Hand the frames to the host and mark the transmitter busy; the caller's keydown is checked against the length it was cleared for.

## `block_k_for` [@ANCHOR: mercury_arq_block_k_for]

Pieces in a block cut for the floor: about a minute of air, at least 8, at most 96.

## `open_block` [@ANCHOR: mercury_arq_open_block]

Cut the next block from the application's bytes: its data and the 4 byte check, in pieces.

## `apply_need` [@ANCHOR: mercury_arq_apply_need]

A poll's view of my blocks: retire the delivered ones, set what the rest still need.

## `build_round` [@ANCHOR: mercury_arq_build_round]

Build a floor round of at most `n` frames answering `poll_id`; empty when there is nothing to send.

## `round_n` [@ANCHOR: mercury_arq_round_n]

The frames a round takes: what the receiver asked for, capped.

## `send_round` [@ANCHOR: mercury_arq_send_round]

Key my round as the peer last directed, answering `id`; a status when there is nothing to send. False then.

## `put_ctl` [@ANCHOR: mercury_arq_put_ctl]

A floor control frame: the mark, the 14 bytes, zero fill.

## `my_backlog` [@ANCHOR: mercury_arq_my_backlog]

The backlog hint: how much I still hold, in classes.

## `send_status` [@ANCHOR: mercury_arq_send_status]

A STATUS control frame: the poll answered and the sender's hints, when it has no round to send.

## `send_req` [@ANCHOR: mercury_arq_send_req]

M, no answer to my round: ask where the peer stands, naming the round.

## `tx_on_pattern` [@ANCHOR: mercury_arq_tx_on_pattern]

My floor round came back answered by a pattern. False if no round of mine was out.

## `level_earned` [@ANCHOR: mercury_arq_level_earned]

Frames to ask for after the rung's record: one more than it delivered recently (twice that once proven).

## `peer_outstanding` [@ANCHOR: mercury_arq_peer_outstanding]

The peer's blocks not yet delivered, from my base to the highest it has opened; -1 when unknown.

## `poll_size` [@ANCHOR: mercury_arq_poll_size]

How many floor frames to ask for next: what the rung has earned, what fits the rest of the turn, what is still needed.

## `decode_block` [@ANCHOR: mercury_arq_decode_block]

Rebuild a block whose pieces are in, and check it; a failure ends the session's trust.

## `deliver_in_order` [@ANCHOR: mercury_arq_deliver_in_order]

Hand data to the application in order, sliding the window; the block at the base streams as far as its data pieces run.

## `peer_direction_done` [@ANCHOR: mercury_arq_peer_direction_done]

Everything the peer opened has been delivered and it has nothing unopened.

## `take_pieces` [@ANCHOR: mercury_arq_take_pieces]

Take the pieces of one data frame into the receive window.

## `fill_poll` [@ANCHOR: mercury_arq_fill_poll]

A poll's content: my receive window, and my own hints.

## `rx_score` [@ANCHOR: mercury_arq_rx_score]

Score a round of the peer's as `frames` frames of which `round_seen` came.

## `s_round_fit` [@ANCHOR: mercury_arq_s_round_fit]

S: the most frames the caller's round can have held, from the end of my keydown to the round's end as its frames said.

## `m_round_fit` [@ANCHOR: mercury_arq_m_round_fit]

M: the same bound on the callee's round, which answers my last poll.

## `rx_round_size` [@ANCHOR: mercury_arq_rx_round_size]

A round's size: what its frames said, or what I asked for, bounded by what fits.

## `rx_measure` [@ANCHOR: mercury_arq_rx_measure]

Score the round just heard at its size.

## `rx_next` [@ANCHOR: mercury_arq_rx_next]

What to ask the sender next.

## `rx_frame` [@ANCHOR: mercury_arq_rx_frame]

A frame of the peer's round: its pieces, counted toward the round.

## `mslot_lo` [@ANCHOR: mercury_arq_mslot_lo]

When the callee's slot `i` of a logged keydown opens.

## `mslot_hi` [@ANCHOR: mercury_arq_mslot_hi]

The latest the callee's slot `i` of a logged keydown may end.

## `m_log_add` [@ANCHOR: mercury_arq_m_log_add]

Log a keydown of mine that ended at `e`, with the slots it opens for the callee.

## `m_free_from` [@ANCHOR: mercury_arq_m_free_from]

The earliest time from `s` at which I may key for `len` ms: clear, with a guard either side, of every slot the callee could use.

## `m_close_from` [@ANCHOR: mercury_arq_m_close_from]

Mark a slot used, and abandon the slots of every older keydown.

## `m_close_slot` [@ANCHOR: mercury_arq_m_close_slot]

The callee keys once per slot: a keydown of its heard ending at `te` closes the slot it went in (its frames name keydown and slot).

## `m_close_spent` [@ANCHOR: mercury_arq_m_close_spent]

A status saying the callee has nothing: it sent no round on that anchor, so none of the poll's continuation slots will be used.

## `m_watch` [@ANCHOR: mercury_arq_m_watch]

Watch the air through the callee's answer slot: a slot with nothing on the air frees its continuation slots.

## `defer_if_busy` [@ANCHOR: mercury_arq_defer_if_busy]

Listen before talk: true (timer `t` re-armed) when I must wait for the peer to be off the air for a guard.

## `send_poll` [@ANCHOR: mercury_arq_send_poll]

A poll (or the final ack-only poll when `n` is 0), as one control frame.

## `send_pattern` [@ANCHOR: mercury_arq_send_pattern]

A round answered with a pattern: another of the same size comes next.

## `asked_n` [@ANCHOR: mercury_arq_asked_n]

The frames last asked for (the size stays, negated, after an ack-only poll).

## `m_enter` [@ANCHOR: mercury_arq_m_enter]

Enter a phase (idle, send, receive) and stamp its start.

## `m_plan` [@ANCHOR: mercury_arq_m_plan]

Plan the next keydown of the caller.

## `kind_len` [@ANCHOR: mercury_arq_kind_len]

The air time a keydown of this kind takes, with lead and tail.

## `m_note` [@ANCHOR: mercury_arq_m_note]

Record what the keydown about to go opens for the callee: kind, longest answer, lateness, continuations.

## `m_key_plan` [@ANCHOR: mercury_arq_m_key_plan]

Key the planned keydown: note what the callee may answer, then send.

## `m_try` [@ANCHOR: mercury_arq_m_try]

Key the planned keydown now if no slot of the callee's is in the way; else arm the time it is clear.

## `m_start_recv` [@ANCHOR: mercury_arq_m_start_recv]

Begin polling the callee for its round.

## `m_decide_idle` [@ANCHOR: mercury_arq_m_decide_idle]

Nothing in flight: round of my own, the callee's data, or the idle ask.

## `m_decide_send` [@ANCHOR: mercury_arq_m_decide_send]

After my round: continue, ask, hand over the turn, or go idle.

## `m_decide_recv` [@ANCHOR: mercury_arq_m_decide_recv]

After the callee's round or answer: score it, take the turn if due, else ask next.

## `m_decide` [@ANCHOR: mercury_arq_m_decide]

Decide by phase, then key if allowed.

## `m_timer` [@ANCHOR: mercury_arq_m_timer]

The caller's timer fired: key a planned keydown, make the idle ask, or decide.

## `m_heard_end` [@ANCHOR: mercury_arq_m_heard_end]

The callee's keydown ended at `te`: decide then (or key, if planned).

## `m_on_data` [@ANCHOR: mercury_arq_m_on_data]

A data frame from the callee: take it and learn when its keydown ends.

## `m_on_ctl` [@ANCHOR: mercury_arq_m_on_ctl]

A control frame from the callee: its poll, or its status.

## `s_anchor` [@ANCHOR: mercury_arq_s_anchor]

Anchor my next slots to the end of a keydown of the caller's that I decoded.

## `s_heard_m` [@ANCHOR: mercury_arq_s_heard_m]

Something of the caller's decoded: restart the callee's fallback timer.

## `s_answer` [@ANCHOR: mercury_arq_s_answer]

Answer the caller's round (or its REQ about one) as the receiver: a poll, a pattern, or the final ack.

## `s_slot` [@ANCHOR: mercury_arq_s_slot]

A slot of mine opens.

## `s_on_data` [@ANCHOR: mercury_arq_s_on_data]

A data frame from the caller: take it, count it toward the round and anchor on its end.

## `s_on_ctl` [@ANCHOR: mercury_arq_s_on_ctl]

A control frame from the caller: its poll (anchor for my round or the final ack) or its REQ.

## `on_frame` [@ANCHOR: mercury_arq_on_frame]

A frame decoded `age_ms` after it ended (control frames carry the mark). True: the caller heard the callee's M_END.

## `peer_ended` [@ANCHOR: mercury_arq_peer_ended]

The caller holds all the callee has and the callee's poll says its application hung up.

## `on_tx_done` [@ANCHOR: mercury_arq_on_tx_done]

My keydown or pattern has ended.

## `pattern_in_time` [@ANCHOR: mercury_arq_pattern_in_time]

A pattern is taken only when it could be the answer: no sooner than its sender could key, within the slot my keydown opened.

## `on_pattern` [@ANCHOR: mercury_arq_on_pattern]

An ACK or BREAK pattern was heard.

## `on_app_data` [@ANCHOR: mercury_arq_on_app_data]

The application queued bytes (after `app_write`).

## `on_time` [@ANCHOR: mercury_arq_on_time]

Fire every timer that is due, earliest first.

## `drain_budget_ms` [@ANCHOR: mercury_arq_drain_budget_ms]

How long delivering what is left may take: three exchanges at the floor.

## `drain_budget_for` [@ANCHOR: mercury_arq_drain_budget_for]

The same estimate as a function of the floor's air time alone (it depends on nothing else), so the session layer and the relay's host
can bound a hang-up with it: about 149 s at the 13.5 s floor.

## `level_of_bitrate_code` [@ANCHOR: mercury_arq_level_of_bitrate_code]

The level of a `BITRATE (code)` line: Mercury's mode code (100 the floor, 104 MFSK_W2, 4 DATAC4, 3 DATAC3, 1 DATAC1, 17 DATAC17, 25 QAM16C2, and the 500/2750 Hz ladders' codes), or 0 for the floor as the native modem reports it; the hang-up wait (`vara_stream.rs`) reads the level in use from it.

## `exchange_ms`, `round_bytes`, `drain_estimate_ms` [@ANCHOR: mercury_arq_exchange_ms] [@ANCHOR: mercury_arq_round_bytes] [@ANCHOR: mercury_arq_drain_estimate_ms]

`exchange_ms(floor_air, lv)` is one exchange at rung `lv`: the callee's longest round of that rung, its control answer on the floor, the
turn gaps and the decode. `round_bytes(floor_air, lv)` is what one full round of the rung carries (its frames times the whole pieces a
frame's payload holds after the headers, 23 byte pieces at the floor and 24 above it: 184 bytes at the floor, about 10.5 kB at rung 6). `drain_estimate_ms(floor_air, lv, queued)` is
the time to deliver `queued` bytes at that rung: the keydown that may be on the air, then one exchange per round the bytes need.

## `free_at` [@ANCHOR: mercury_arq_free_at]

The caller: the earliest time from `now` at which a keydown of `len` ms misses every slot of the callee's.

## `log_disconnect` [@ANCHOR: mercury_arq_log_disconnect]

The caller's DISCONNECT ended at `end`; the callee answers `tg` ms later at the longest control frame.

## `Kd` [@ANCHOR: mercury_arq_kd]

The kind of keydown the caller plans or last keyed: none, a poll for the callee's round, a round of its own, an ACK or a BREAK pattern, a REQ asking where the callee stands, or the final ack-only poll (done). The numbering (0 to 6) is the one the state line prints.

## `Phase` [@ANCHOR: mercury_arq_phase]

The caller's turn: idle (nothing in flight), send (it holds the turn with data of its own) or recv (it polls the callee for its round). The state line prints 0, 1, 2.

## `MState` [@ANCHOR: mercury_arq_mstate]

What the caller's timer is for: wait (the callee's answer slot is open or it is deciding), plan (a keydown is planned and waits for a slot to be free) or idle (the next idle ask).

## `Anc` [@ANCHOR: mercury_arq_anc]

The kind of caller keydown a callee slot is anchored to: a poll asking for a round, the final ack, the caller's own round, a REQ, or a pattern that answered the callee's round.

## `Held` [@ANCHOR: mercury_arq_held]

Why a planned keydown is waiting: not held, held clear of the callee's slots, held for a carrier on the air, or the same after it has been said once.

## `Typ` [@ANCHOR: mercury_arq_typ]

The type of a decoded message: a data frame, a poll, a REQ or a STATUS (the poll with "ending" is a poll whose `ending` flag is set).

## `EndReq` [@ANCHOR: mercury_arq_endreq]

Why the session's end was asked for on the callee: nothing, the application hung up (its polls say so), or its next slot must carry the DISCONNECT.

## `Frame` [@ANCHOR: mercury_arq_frame]

One frame of a keydown: the 98 bytes handed to the MFSK modulator and the silence in ms before it (zero for the first).

## `Out` [@ANCHOR: mercury_arq_out]

What the core asks of its host: key the radio with a list of frames (Keydown), key a pattern (Pattern: 0 ACK, 1 BREAK), hand bytes to the application (Deliver), say how many of our bytes the peer has now confirmed (Confirmed), or send the session's DISCONNECT in this slot (End).

## `Seg` [@ANCHOR: mercury_arq_seg]

One segment of a data frame: the block id (low 4 bits), the block's K, how many pieces follow, the index of the first, the pad bytes of the block's last piece, and the pieces' bytes.

## `Msg` [@ANCHOR: mercury_arq_msg]

A decoded data frame or control message: type, poll id, frames left, unopened and hi hints, segments, the poll fields (level, n, loss16, base, needs, gap, has_data), the handover fields (h_level, h_n, h_id), the flags (control-deaf, slot, pattern anchor, the backlog hint, ending).

## `SBlock` [@ANCHOR: mercury_arq_sblock]

A block the sender has open: id, K, length with the check, the next piece index, how many pieces the receiver still needs, the application's length, the data piece to repeat first (resend), pieces sent, pieces in the last round, whether a BREAK stopped it, and the K data pieces.

## `RBlock` [@ANCHOR: mercury_arq_rblock]

A block the receiver is collecting: known, done, id, K, length, pieces held (have), bytes already delivered, which of the 256 piece indices have arrived, and their bytes.

## `MLog` [@ANCHOR: mercury_arq_mlog]

One keydown of the caller's remembered while the callee may still answer it: when it ended, the longest answer, the callee's lateness, the period and count of continuation slots, the response guard, which slots were heard used, its keydown id and whether it was a pattern.

## `Anchor` [@ANCHOR: mercury_arq_anchor]

The callee's anchor on the caller's last keydown: on, its id, the kind, when it ended as the callee learned it, the slot period and count, the next slot, whether a round was sent on it, the lateness allowance and whether the callee has already waited for its application.

## `Gf` [@ANCHOR: mercury_arq_gf_tables]

The GF(256) exp and log tables.

## `Config` [@ANCHOR: mercury_arq_config]

Settings of one session end: master (the caller), the floor frame's air time in ms (13500 or 27000), the session's block key (its CRC seed), and the longest keydown this station keys (0 for the protocol's 30 s).

## `Carousel` [@ANCHOR: mercury_arq_carousel]

One end of a carousel session at the MFSK floor: its timers, the caller's keydown log, the callee's anchor, the open send blocks and the receive window, and the counters that size the next poll. Driven by `on_frame`, `on_pattern`, `on_tx_done`, `on_app_data` and `on_time`; its actions come out of `take_out`.

## `main` [@ANCHOR: mercury_arq_tool_main]

Reads commands on stdin and prints the actions, deadline and state after each.

### Link adaptation over the seven levels (`docs/references/MERCURY_SPEC_LADDER.md`)

## `Mode` [@ANCHOR: mercury_arq_mode]

A modem mode the carousel sends or receives on.

## `name` [@ANCHOR: mercury_arq_mode_name]

The mode's name as Mercury and `mercury_ofdm` spell it.

## `from_name` [@ANCHOR: mercury_arq_mode_from_name]

The mode of a name.

## `air_ms` [@ANCHOR: mercury_arq_mode_air_ms]

Air time of one frame, ms.

## `payload` [@ANCHOR: mercury_arq_mode_payload]

Payload bytes of one frame (without the modem's CRC).

## `is_mfsk` [@ANCHOR: mercury_arq_mode_is_mfsk]

An MFSK mode (the floors and the 2 kHz MFSK).

## `min_db` [@ANCHOR: mercury_arq_mode_min_db]

The SNR the mode needs, dB (the floor: none).

## `bitrate_code` [@ANCHOR: mercury_arq_mode_bitrate_code]

The code of a `BITRATE (code) n BPS` line for this mode.

## `ladder_for` [@ANCHOR: mercury_arq_ladder_for]

The session's ladder for a bandwidth and whether the session's floor is the 500 Hz MFSK.

## `level_of_mode` [@ANCHOR: mercury_arq_level_of_mode]

The level a mode is on (either floor is 0); None for a mode on no ladder.

## `start_level` [@ANCHOR: mercury_arq_start_level]

The level a session starts on at a reading of `snr_db` (not capped to the session's top).

## `piece_for_start` [@ANCHOR: mercury_arq_piece_for_start]

The piece size of a session whose caller's rounds start on `caller_start_level`.

## `snr_code` [@ANCHOR: mercury_arq_snr_code]

An SNR as the 6 bit code of a control message (63: none).

## `snr_of_code` [@ANCHOR: mercury_arq_snr_of_code]

The dB of a code (NaN for none).

## `Rung` [@ANCHOR: mercury_arq_rung_stats]

What the receiver has measured of one level.

## `mode_keydown_cap` [@ANCHOR: mercury_arq_mode_keydown_cap]

Frames a keydown of at most `max_ms` holds on a mode: whole frames, at most 3 on DATAC15 and DATAC4, 1 to 15.

## `mode_gap` [@ANCHOR: mercury_arq_mode_gap]

The silence between the frames of a round on a mode.

## `mode_round_air` [@ANCHOR: mercury_arq_mode_round_air]

Air time of `n` frames of a mode with their gaps.

## `floor_ladder_mode` [@ANCHOR: mercury_arq_floor_ladder_mode]

The BW2300 ladder's mode of a level, with the floor of `floor_air` ms (13500, or 27000 for the 500 Hz MFSK).

## `floor_only` [@ANCHOR: mercury_arq_config_floor_only]

A station that transmits only MFSK, at a floor of `floor_air_ms` (13500, or 27000 for the 500 Hz MFSK): every frame is a floor frame and the level never leaves 0.

## `seed_snr` [@ANCHOR: mercury_arq_seed_snr]

The connect's readings: mine of the peer's CALL or ACCEPT, and (the caller) the callee's of my CALL.

## `piece` [@ANCHOR: mercury_arq_piece]

The session's piece size.

## `tx_mode` [@ANCHOR: mercury_arq_tx_mode]

The mode my last round went on, if any.

## `rx_mode` [@ANCHOR: mercury_arq_rx_mode]

The mode the peer's data last came on, if any.

## `peer_ctl_deaf` [@ANCHOR: mercury_arq_peer_ctl_deaf]

My control frames go on the floor (the peer hears me below the control mode).

## `lmode` [@ANCHOR: mercury_arq_lmode]

The session's mode of a level.

## `level_air` [@ANCHOR: mercury_arq_level_air]

Air time of one frame of a level.

## `burst_gap` [@ANCHOR: mercury_arq_burst_gap]

Silence between the frames of a round of a level.

## `capped` [@ANCHOR: mercury_arq_capped]

This station holds its keydowns shorter than the protocol's 30 s.

## `behind_ctl_n` [@ANCHOR: mercury_arq_behind_ctl_n]

The frames of mine that fit behind my control frame in one keydown under my cap (uncapped: `n`).

## `ctl_air_max` [@ANCHOR: mercury_arq_ctl_air_max]

The longest control frame the peer may answer with.

## `d_of_mode` [@ANCHOR: mercury_arq_d_of_mode]

The latest a frame of a mode decodes after its end and still anchors an answer.

## `cap_level` [@ANCHOR: mercury_arq_cap_level]

A level no higher than the session's top.

## `cap_tx` [@ANCHOR: mercury_arq_cap_tx]

The level my rounds may go on: the floor while I transmit only MFSK.

## `my_snr` [@ANCHOR: mercury_arq_my_snr]

My reading of the peer for my control frames (NaN before the first).

## `peer_hears_me_db` [@ANCHOR: mercury_arq_peer_hears_me_db]

How the peer hears me now: its last report, moved by as much as my reading has moved since (NaN when unknown).

## `ctl_on_floor` [@ANCHOR: mercury_arq_ctl_on_floor]

My control goes on the floor (the peer hears me below the control mode).

## `peer_ctl_on_floor` [@ANCHOR: mercury_arq_peer_ctl_on_floor]

The peer's control comes on the floor (I hear it below the control mode).

## `take_peer_snr` [@ANCHOR: mercury_arq_take_peer_snr]

A control message's SNR report: how the peer hears me, and the level that starts my rounds.

## `note_peer_ctl_deaf` [@ANCHOR: mercury_arq_note_peer_ctl_deaf]

The control-deaf bit of a frame of the peer's: does it hear my control mode.

## `take_reading` [@ANCHOR: mercury_arq_take_reading]

A frame's SNR reading `r` (0: none) at `now`: the smoothed estimate, and my deafness to the control mode.

## `peer_data_heard` [@ANCHOR: mercury_arq_peer_data_heard]

A data frame of the peer's heard: the first after a long while snaps the estimate up to its own reading.

## `peer_heard` [@ANCHOR: mercury_arq_peer_heard]

Anything of the peer heard: ends a dark run (this round's ask-again bit stays).

## `ctl_deaf_on_asks` [@ANCHOR: mercury_arq_ctl_deaf_on_asks]

M: two asks unanswered while the peer is heard: its control does not reach me, so it goes on MFSK for a while.

## `ctl_deaf_on_floor_silence` [@ANCHOR: mercury_arq_ctl_deaf_on_floor_silence]

M: two floor rounds unanswered while the peer is heard: the same.

## `ctl_loss_expired` [@ANCHOR: mercury_arq_ctl_loss_expired]

The control-loss hold is over: back to what my reading says.

## `level_rate` [@ANCHOR: mercury_arq_level_rate]

Raw piece bytes per ms of air of a level.

## `level_marginal` [@ANCHOR: mercury_arq_level_marginal]

My reading is within the gate margin above the level's threshold (or below it).

## `level_delivery` [@ANCHOR: mercury_arq_level_delivery]

The fraction of frames a level delivers, optimistic where the SNR has room to spare.

## `level_dark` [@ANCHOR: mercury_arq_level_dark]

Two dark rounds in a row (nothing of the peer at all).

## `level_dead` [@ANCHOR: mercury_arq_level_dead]

A level has lost a run of frames, none delivered, too long to be chance.

## `measure_level` [@ANCHOR: mercury_arq_measure_level]

Score a round on a level: `frames` frames, a fraction `loss` lost.

## `level_gated` [@ANCHOR: mercury_arq_level_gated]

The SNR says the level cannot work, and it has not delivered well itself.

## `level_allowed` [@ANCHOR: mercury_arq_level_allowed]

May the level be chosen: not dead, not gated, and not above a dead one unless it has delivered itself.

## `reprobe_due` [@ANCHOR: mercury_arq_reprobe_due]

A dead or locked-out level comes back for a probe after its backoff (never a gated one).

## `round_overhead` [@ANCHOR: mercury_arq_round_overhead]

The fixed cost of a round besides its frames.

## `air_fraction` [@ANCHOR: mercury_arq_air_fraction]

The share of a round of `frames` frames that is the frames' air.

## `level_goodput` [@ANCHOR: mercury_arq_level_goodput]

What a measured level delivers per ms, in the rounds it has earned.

## `level_potential` [@ANCHOR: mercury_arq_level_potential]

The most a level could deliver: no loss, full rounds.

## `probe_every` [@ANCHOR: mercury_arq_probe_every]

Polls before a measured level above the best is probed again.

## `low_reading` [@ANCHOR: mercury_arq_low_reading]

The lower of my two latest readings, for falls.

## `fall_level` [@ANCHOR: mercury_arq_fall_level]

Where a fall back goes no higher than: the SNR's start level, lower if the latest reading says so.

## `choose_level` [@ANCHOR: mercury_arq_choose_level]

The level to ask the peer's next round on.

## `deaf_rung` [@ANCHOR: mercury_arq_deaf_rung]

The level a poll of mine may name while I hear the peer's control only on MFSK: the floor, or a one-frame probe.

## `short_rung` [@ANCHOR: mercury_arq_short_rung]

The level at or below `lv` whose round carrying `bytes` is shortest; `n` shrinks to that round's frames.

## `peer_next_guess` [@ANCHOR: mercury_arq_peer_next_guess]

The peer's next message before it says: as long as its last one, or a short one.

## `peer_backlog_bytes` [@ANCHOR: mercury_arq_peer_backlog_bytes]

The peer's backlog as it last said, in bytes: 0 when unknown or large.

## `m_peer_expect` [@ANCHOR: mercury_arq_m_peer_expect]

What the caller expects the callee to send, for the level of a poll.

## `s_peer_expect` [@ANCHOR: mercury_arq_s_peer_expect]

What the callee expects of the caller's next round: what is still missing, else its hinted backlog.

## `s_idle_rung` [@ANCHOR: mercury_arq_s_idle_rung]

The callee's ack names the shortest level for the caller's next (likely short) message.

## `both_ok` [@ANCHOR: mercury_arq_both_ok]

Both directions in one exchange: above the floor, control getting through both ways, little loss, and room under my cap.

## `inline_ok` [@ANCHOR: mercury_arq_inline_ok]

A level whose first frame holds an inline poll and still a piece.

## `inline_poll` [@ANCHOR: mercury_arq_inline_poll]

My next poll with a round rides inside the round: on a level that holds it, that my last round got an answer on.

## `bind_rx` [@ANCHOR: mercury_arq_bind_rx]

Listen for the peer's data on a level.

## `floor_poll_every` [@ANCHOR: mercury_arq_floor_poll_every]

Below the floor's exit with nothing to send, a real poll only every 12 floor rounds; else every 4.

## `rx_round_declared` [@ANCHOR: mercury_arq_rx_round_declared]

The caller carried this round with its poll, which said its size.

## `send_poll_ex` [@ANCHOR: mercury_arq_send_poll_ex]

A poll for `n` frames of level `lv` (the final ack when `n` is 0) answering keydown `id`; with `with_round`, my own round goes in the same keydown (inline in its first frame, or after the control frame). Returns the frames of my round.

## `my_ctl_air` [@ANCHOR: mercury_arq_my_ctl_air]

Air of my control frame: DATAC16, or a floor frame to a peer that hears me below it.

## `my_ctl_d` [@ANCHOR: mercury_arq_my_ctl_d]

The lateness allowance of the callee's answer to my control: MFSK's when my control goes on the floor.

## `poll_k` [@ANCHOR: mercury_arq_poll_k]

A poll's continuation slots: two for a floor poll asking for more than one frame, else none.

## `ack_can_carry` [@ANCHOR: mercury_arq_ack_can_carry]

My ack could carry data of mine that came: both ways in one exchange.

## `offer_both` [@ANCHOR: mercury_arq_offer_both]

My round, offering the callee its turn in the same exchange (clean link, inline poll, the peer sends).

## `fall_back_unconfirmed` [@ANCHOR: mercury_arq_fall_back_unconfirmed]

My last round went on a level the callee had not had my rounds on, and nothing came back: go to the last one it had, once.

## `s_settle_probe` [@ANCHOR: mercury_arq_s_settle_probe]

A silence on an untried level, held at the fallback, settled by what the caller sent next.

## `s_answer_both` [@ANCHOR: mercury_arq_s_answer_both]

Answer the caller both ways: my poll for its round, then my own round, in one keydown.

## `s_watch` [@ANCHOR: mercury_arq_s_watch]

The callee's probe watch fired: no round came on the level my poll asked for.



## `s_probe_want` [@ANCHOR: mercury_arq_s_probe_want] [@ANCHOR: mercury_arq_no_marginal_probe]

What the callee takes the peer's next message to be (what it said, or with nothing said as long as its last one); `no_marginal_probe` uses it to keep the callee off a level whose round would be marginal at the peer's reported SNR.

## Mercury 1.9.27 modes and control [@ANCHOR: mercury_arq_mode_is_psk] [@ANCHOR: mercury_arq_mode_is_control] [@ANCHOR: mercury_arq_ctl_mode] [@ANCHOR: mercury_arq_best_level] [@ANCHOR: mercury_arq_fill_room] [@ANCHOR: mercury_arq_unsensed_round_ms]

PSK3 sits at rung 2 and PSKC is the short control frame. `is_psk` and `is_control` name the two groups; `ctl_mode` picks PSKC for control frames once the peer hears me at 3 dB or more, DATAC16 otherwise. `best_level` is the measured level that delivers most a second, with its goodput. `fill_room` fills a data frame's room past its segments with place-fixed pseudo-random bytes (zeros would clip and read low on the peer's SNR estimate). `unsensed_round_ms` is how long a PSK round or control frame may be on the air without the decoder reporting sync, which the carrier-sense wait must cover.
