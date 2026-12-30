# ham_quac

QUAC (HAM-0029): the opening exchange and MAC-only data packets, connections that follow a change of address (section 7.6), and a simulated half-duplex band that measures bytes, turnarounds and airtime. See `docs/stories/ham_quac.md` for what each part guarantees and `ham_rfc/rfcs/HAM-0029-quac-transport.md` (hams_com) for the protocol. Nothing here encrypts anything, and no code here touches a radio.

Text sessions (section 17, the text channel that does what SSH is mostly used for) are in `src/session.rs`, carried directly on QUAC streams. The library starts no process: a server gives it a `SessionHost` and grants each callsign what it may start, which by default is nothing. `examples/support/pty_host.rs` is a host that runs programs on a pseudo-terminal and kills every process when the session or connection goes; `cargo run --offline --example text_session` runs a shell through it on the simulated band. There is no password login, and everything in a session is public.

Files (section 18) are copied like `scp`: `GET`, `PUT`, `DELETE` and listing with continuation, a SHA-256 check and permissions by callsign (nothing by default). `cargo run --bin quac_cp` shows the usage; `quac_cp` is the only part that opens a UDP socket, and that binding has not been run against a live link.

Lost packets are recovered as section 7 says. A driver calls `carrier` when it hears a transmission, hands in the packets, and calls `poll` when the transmission has ended and at `deadline`. `cargo test --offline` runs everything.

## Data structures

### `Dir` [@ANCHOR: ham_quac_band_dir]

`src/band.rs`. Which end of a simulated exchange transmitted a packet. `Up` is client to server and `Down` is server to client. The band simulator records it in each `Tx` so that tests and measurements can count the air time used in each direction.

### `Tx` [@ANCHOR: ham_quac_band_tx]

`src/band.rs`. One transmitted packet in the simulated band's log. `dir` says which end sent it, `len` is its length in bytes, and `hello` is true for a hello packet (first byte `0xC0` to `0xC7`) and false for a data packet. Nothing of the packet's content is kept.

### `Band` [@ANCHOR: ham_quac_band_record]

`src/band.rs`. The record of one exchange over the simulated band. `log` holds every packet in the order it was sent. `request_in_hello` is the number of request bytes that the client's hello carried, kept so a measurement can tell how much of the request travelled before the connection was open.

### `Options` [@ANCHOR: ham_quac_cp_options]

`src/bin/quac_cp.rs`. The parsed command line of `quac_cp`. `one` maps each single-valued option name (without the dashes) to its value, `allow` collects every `--allow CALL:/PREFIX/:ro|rw` grant in order, and `rest` holds the positional words: the command (`serve`, or a transfer command), then its source and target.

### `Udp` [@ANCHOR: ham_quac_cp_udp]

`src/bin/quac_cp.rs`. The client's port onto the network. `socket` is the bound UDP socket, `server` is the address packets are sent to and accepted from, and `started` is the instant the program's monotonic clock counts from, which gives the protocol state machine its millisecond times.

### `CacheKey` [@ANCHOR: ham_quac_cache_key]

`src/cache.rs`. The key of the certificate cache: the callsign found inside the certificate, and the short fingerprint (first 8 bytes of the SHA-256) of the end certificate. Both are needed, so one station with several certificates has several entries and a fingerprint alone never selects another station's chain.

### `Entry` [@ANCHOR: ham_quac_cache_entry]

`src/cache.rs`. One cached certificate chain. `chain` is the DER certificates, end certificate first, as they were received; `used` is the value of the cache's use counter when the entry was last stored or looked up, so the entry with the smallest value is the least recently used and is evicted first.

### `CertCache` [@ANCHOR: ham_quac_cert_cache]

`src/cache.rs`. Chains of the stations heard, so later hellos can send only a fingerprint. `cap` is the most entries held, `tick` is a counter raised at each use that orders entries by recency, and `map` holds the entries by callsign and fingerprint. When full, the least recently used entry is evicted.

### `KeyShare` [@ANCHOR: ham_quac_key_share]

`src/crypto.rs`. A one-time ECDH key pair for one hello. `secret` is the private P-256 key, which never leaves the structure, and `public` is the matching point in compressed form (33 bytes) as it is sent to the other station. A new pair is made for every handshake and is not stored.

### `Message` [@ANCHOR: ham_quac_files_message]

`src/files.rs`. A file-profile request or response taken apart without copying. `line` is the first line (the method and path, or the status), `headers` is the list of name and value pairs in the order received, and `body` is every byte after the empty line. All three borrow from the received buffer.

### `FileGrant` [@ANCHOR: ham_quac_file_grant]

`src/files.rs`. What one callsign may reach in the served directory. `prefix` is a directory path that begins and ends with `/`, such as `/` or `/in/`, and covers everything under it. Reading is always allowed by a grant; `write` also allows `PUT` and `DELETE` under the prefix.

### `Upload` [@ANCHOR: ham_quac_files_upload]

`src/files.rs`. One upload stream while it arrives. `head` buffers the bytes received until the request's first line and headers are complete, and `target` is set once they have been accepted, after which bytes go to the partial file. A stream with no target is still reading its head or was refused.

### `Target` [@ANCHOR: ham_quac_files_upload_target]

`src/files.rs`. Where an accepted upload is being written. `path` is the requested path, `hash` the SHA-256 the client declared for the whole file, `size` its declared length, `at` the number of bytes written so far, `partial` the temporary file receiving them, and `replaces` the hash of the existing version the client said it replaces, if it gave one.

### `FileService` [@ANCHOR: ham_quac_file_service]

`src/files.rs`. One served directory and who may use it. `root` is the directory on disk that request paths are resolved under, `max_size` is the largest file in bytes taken or given, and `grants` maps each callsign to its list of `FileGrant`s. A callsign with no grant can reach nothing.

### `Handler` [@ANCHOR: ham_quac_handler]

`src/peer.rs`. The function that answers a request on a server: it is given the bytes of the request and returns the bytes of the response. It is boxed and may keep its own state between calls (`FnMut`). It does not learn who is asking; a handler that needs the callsign is registered in the caller-aware form.

### `CallerHandler` [@ANCHOR: ham_quac_caller_handler]

`src/peer.rs`. The internal form of the request handler. It is given the verified callsign of the client and the bytes of the request and returns the bytes of the response. A plain `Handler` is wrapped into this type, ignoring the callsign, so the server calls one shape only.

### `Identity` [@ANCHOR: ham_quac_identity]

`src/peer.rs`. A station's own identity. `callsign` is upper case, `chain` is the end certificate followed by the certificates above it that the other end cannot be assumed to hold (DER), and `key` is the private signing key of the end certificate, used to sign hellos.

### `Seen` [@ANCHOR: ham_quac_seen_hello]

`src/peer.rs`. What the server keeps for a hello it has answered, so a repeat gets the same answer. `addr` is where it came from, `conn` the identifier of the connection it made, `at` when it was answered (the replay window is measured from it), `flight` the packets of the answer, and `resent` how many times they have been sent again.

### `ServerConn` [@ANCHOR: ham_quac_server_conn]

`src/peer.rs`. The server's state of one connection. `flow` is its data transfer state; `born` is its order of creation, used to drop the oldest when one address has too many; `confirmed` says a data packet proved the client; `ticket` is the resumption ticket that made it, if resumed; `caller` is the verified callsign and certificate status; `sessions` and `uploads` map stream numbers to open text sessions and file uploads.

### `TicketRec` [@ANCHOR: ham_quac_ticket_record]

`src/peer.rs`. What the server keeps for one resumption ticket. `rs` is the resumption secret, `callsign` and `fp` name the client and its certificate, `client` and `server` are the chain statuses rechecked against revocation and expiry, `end` is when the ticket expires, `last_time` the newest hello time accepted (replay protection), `addr`, `flight` and `resent` repeat the last answer, and `confirmed` says the resumed client has proved itself.

### `Server` [@ANCHOR: ham_quac_server]

`src/peer.rs`. A server of one station. `id` and `trust` are its identity and roots; `names` the server names it answers to; `handler` answers requests; `has_clock` and `started` govern time checks; `seen`, `parts` and `conns` hold answered hellos, partly received hellos and open connections; `made` numbers connections; `cache` holds peers' chains; `tickets`, `per_client`, `ticket_minutes` and `max_tickets` hold resumption state and its limits; `link_bps` sets timers; `grants`, `host` and `files` control text sessions and the file service. With no grant and no file service nothing but requests is served.

### `Event` [@ANCHOR: ham_quac_client_event]

`src/peer.rs`. What the client should do after handing a received packet to a pending hello. `Nothing`: the packet was dropped or is part of an incomplete hello, so keep waiting. `Resend`: send these packets (a larger hello, or a full hello after "ticket unknown"). `Established`: the server hello checked and the connection is open. `Refused`: the server refused, with its reason.

### `Sent` [@ANCHOR: ham_quac_sent_hello]

`src/peer.rs`. One hello the client has sent and may still receive the answer to. `id` is its connection identifier, `bytes` the hello itself (signed over, so the answer can be checked), `parts` the reassembly of the answer, `req_len` the request bytes it carried, `resumed` whether it was a resumed hello, and `packets` the packets as sent, for retransmission.

### `ResumeUse` [@ANCHOR: ham_quac_resume_use]

`src/peer.rs`. What a resumed hello was built from, kept until its answer is checked. `rs` is the resumption secret of the ticket used, `server_callsign` the station the ticket came from, and `server_status` that station's certificate chain status, carried into the new connection so it can still be judged against revocation.

### `ClientTicket` [@ANCHOR: ham_quac_client_ticket]

`src/peer.rs`. What the client keeps for one resumption ticket. `id` is the ticket identifier the server chose, `rs` the resumption secret, `server_callsign` and `server_status` the station and certificate status from the full handshake, `end` when the ticket expires, and `last_time` the time put in the last resumed hello, so times keep increasing.

### `Pending` [@ANCHOR: ham_quac_pending_hello]

`src/peer.rs`. A request whose hello is not yet answered. `key` is the ECDH pair, `time`, `server`, `request`, `server_fp` and `own_fp_form` are what the hello was built from, so it can be rebuilt; `sent` keeps every hello sent for this request so an answer to any is taken; `resume` is set for a resumed hello; `bps`, `deadline` and `resends` drive retransmission.

### `ClientConn` [@ANCHOR: ham_quac_client_conn]

`src/peer.rs`. The client side of an open connection. `flow` is its data transfer state, `server_callsign` the verified callsign of the server, `result` the server hello's result byte, `next_stream` the next stream number to use, `responses` completed responses by stream, `server` the server name, `rs`, `server_status` and `issued` what is needed to keep a ticket, `resumed` whether it was opened by a resumed hello, and `sessions` the open text sessions.

### `Client` [@ANCHOR: ham_quac_client]

`src/peer.rs`. A client of one station. `id` and `trust` are its identity and roots; `has_clock` says whether hellos carry a real time (zero otherwise); `cache` holds server chains; `servers` maps a server name to the callsign and fingerprint that answered; `holds_mine` lists servers that already have this client's certificate; `tickets` holds a resumption ticket per server; `link_bps` is the link speed that sets timers and flight sizes.

### `Addr` [@ANCHOR: ham_quac_addr]

`src/recovery.rs`. The address of the other end as an opaque 64-bit number. The protocol state machine never interprets it: the driver maps a real address and port to it and back, so the same code runs over UDP, a simulated band or any other carrier. Two different peers must map to different values.

### `Path` [@ANCHOR: ham_quac_path]

`src/recovery.rs`. Where this end sends packets and whether that address is proven. `addr` is the current address; `challenge` is data sent that it has not yet echoed; `received` and `sent` count bytes, which limit what is sent to an unproven address; `exempt` counts packets sent beyond that limit; `answer` is the other end's challenge, to be echoed in the next packet.

### `Inbound` [@ANCHOR: ham_quac_inbound_stream]

`src/recovery.rs`. The received bytes of one stream. `parts` holds pieces by their offset until they join up, `end` is the total length once the final piece has been seen, and `taken` is the number of bytes already handed on from a stream that is consumed while it arrives, such as a session or an upload.

### `Received` [@ANCHOR: ham_quac_received]

`src/recovery.rs`. What one accepted data packet brought. `streams` lists streams that are now complete with their bytes; `live` lists newly arrived in-order bytes of session and upload streams and whether that ends the stream; `ticket` is a resumption ticket identifier and lifetime in minutes; `turn` is the value of a `TURN` frame if the packet ended the other end's flight.

### `Flow` [@ANCHOR: ham_quac_flow]

`src/recovery.rs`. One end of a connection's data. `chan`, `path` and `bps` are keys, address and link speed; `server` the role; `queue`, `unacked` and `presumed_lost` are frames waiting, in flight and judged lost; `acks_sent` and `ack_floor` trim acknowledgement ranges; `window` is packets per flight; `recv`, `done`, `live`, `uploads` and `written` track streams; `callsign`, `session` and `identified` drive station identification; `pinged`, `awaiting`, `partial`, `asked`, `stir`, `heard`, `deadline`, `failures`, `last_heard` and `dead` drive turn-taking, retransmission and timeout.

### `Kind` [@ANCHOR: ham_quac_session_kind]

`src/session.rs`. What a text session is asked to start. `Shell` is the login shell of the account the server gives the caller's callsign. `Exec` is a command whose name and arguments are in `Open::args`. `Program` names a program the server registered. Each is checked against the caller's grants before anything runs.

### `Open` [@ANCHOR: ham_quac_session_open]

`src/session.rs`. The request that opens a text session. `kind` says what to start and `args` its arguments; `term` is the terminal type, such as `vt100`, or empty; `cols` and `rows` are the terminal size; `character` asks for character mode instead of line mode; `terminal` asks for a terminal, without which error output is sent separately.

### `Grant` [@ANCHOR: ham_quac_session_grant]

`src/session.rs`. One thing a callsign may start in a text session: `Shell` allows the login shell, `Exec` allows any command, and `Program(name)` allows that one registered program. Grants are held per callsign by the server, and a callsign with no grant may start nothing.

### `Refusal` [@ANCHOR: ham_quac_session_refusal]

`src/session.rs`. Why a session was not started; the number is what goes on the wire. `NotAuthorized` (1): this callsign may not start that. `Failed` (2): it could not be started. `Busy` (3): the connection already has too many sessions. The refusal travels with a short text.

### `Exit` [@ANCHOR: ham_quac_session_exit]

`src/session.rs`. How a session's program ended. `Status(n)` is its normal exit status and `Signal(n)` the number of the signal that ended it. It is sent once, after all the program's output, and the client reports it as a session event.

### `Output` [@ANCHOR: ham_quac_session_output]

`src/session.rs`. What a running program has to say when the server polls it. `Text` is standard output, or everything a terminal shows; `Error` is error output when there is no terminal; `Exit` reports that the program has ended and all of its output has been taken.

### `Started` [@ANCHOR: ham_quac_session_started]

`src/session.rs`. The server host's decision on an open request: on success the running program, as a boxed `Program` the session reads and writes; on failure a `Refusal` code and a text for the caller. It is how a `SessionHost` hands the result back to the session stream.

### `SessionEvent` [@ANCHOR: ham_quac_session_event]

`src/session.rs`. What a client learns about its session. `Accepted` (with `character` and `terminal` granted), `Refused` with code and text, `Output` and `Error` text, `Exit` with how the program ended, `Identified` carrying the other station's identification, and `Closed` when the other end closed the stream.

### `Records` [@ANCHOR: ham_quac_session_records]

`src/session.rs`. The bytes received on a session stream that have not yet been cut into records. The single field is the buffer: stream data is appended as it arrives, and each complete record is removed from the front, leaving any partial record for the next packet.

### `ServerSession` [@ANCHOR: ham_quac_server_session]

`src/session.rs`. The server's side of one session stream. `records` cuts incoming bytes into records; `prefix` records that the stream's opening bytes were consumed; `program` is the running program, if started; `partial` holds the first bytes of an unfinished UTF-8 character for output and error output so text is not split; `closed` marks the stream finished.

### `ClientSession` [@ANCHOR: ham_quac_client_session]

`src/session.rs`. The client's side of one session stream. `records` cuts the received bytes into records, `events` collects the `SessionEvent`s decoded from them until the application takes them, and `closed` is set once the other end has closed the stream, after which no more events are produced.

### `Remote` [@ANCHOR: ham_quac_remote]

`src/transfer.rs`. One connection to a file server. `port` carries the packets, `conn` is the open client connection, and `hello_stream` is the stream number of the request that travelled in the hello, kept until its response has been taken so that it is not asked twice.

### `Response` [@ANCHOR: ham_quac_response]

`src/transfer.rs`. A file server's response taken apart. `status` is the status code, `hash` the SHA-256 in hexadecimal of the file's current version, `size` the file's size, `held` how many bytes of a partial upload the server already holds (for resuming), and `body` the response body.

### `CertId` [@ANCHOR: ham_quac_cert_id]

`src/trust.rs`. One certificate as a revocation list names it: the DER encoding of its issuer's name and its serial number. Both are needed because serial numbers are unique only per issuer. It is what the revoked set holds and what a verified chain records for later checks.

### `ChainStatus` [@ANCHOR: ham_quac_chain_status]

`src/trust.rs`. What a verified chain leaves behind, enough to judge it again without the certificates. `ids` identifies every certificate of the verified path, root included, for revocation checks, and `not_after` is the earliest expiry of any of them in Unix seconds.

### `Verified` [@ANCHOR: ham_quac_verified_chain]

`src/trust.rs`. A chain that passed `Trust::verify`. `callsign` is the callsign inside the end certificate in upper case, `key` is that certificate's P-256 public key used to check signatures, `fp` is the first 8 bytes of the certificate's SHA-256, and `status` holds the serials and expiry of the path.

### `Refused` [@ANCHOR: ham_quac_chain_refused]

`src/trust.rs`. Why a certificate chain was refused. `Malformed`: not DER, or not a P-256 key. `Untrusted`: no path to a root, or a certificate on the path is expired or not yet valid. `Revoked`: one is on a held revocation list. `NoCallsign`: the Subject holds no callsign or more than one.

### `Trust` [@ANCHOR: ham_quac_trust]

`src/trust.rs`. What a station trusts. `roots` are the trusted root certificates, `inter` the intermediate certificates on hand for building paths, `revoked` the certificates named by the revocation lists taken, and `epoch` a counter raised whenever a list is taken, so caches and open connections judge their chains again.

### `Reader` [@ANCHOR: ham_quac_reader]

`src/wire.rs`. A cursor over received bytes used by all parsers. `b` is the borrowed input and `pos` the position of the next read. Every read method returns `None` instead of reading past the end, so truncated or hostile input cannot cause a panic.

### `HelloPart` [@ANCHOR: ham_quac_hello_part]

`src/wire.rs`. One parsed hello packet, a piece of a hello. `ty` is the type byte, `dst` and `src` the destination and source identifiers, `offset` where these bytes start in the whole hello, `total` the whole hello's length, and `bytes` this part's payload, borrowed from the packet.

### `Reassembly` [@ANCHOR: ham_quac_reassembly]

`src/wire.rs`. The parts of one hello, which may arrive in any order. `buf` is the buffer of the hello's total length being filled, and `have` is the set of `(start, end)` ranges received, from which completeness is judged. A part that disagrees about the total is not merged.

### `CertRef` [@ANCHOR: ham_quac_cert_ref]

`src/wire.rs`. How a hello names its sender's certificate. `Full` carries the DER chain, end certificate first, then those above it that were sent. `Fp` carries only the first 8 bytes of the SHA-256 of the end certificate, used when the other station is expected to hold it already.

### `ClientHello` [@ANCHOR: ham_quac_client_hello]

`src/wire.rs`. The client hello of HAM-0029 section 4.1. `callsign` is the calling station; `cert` its certificate or fingerprint; `key_share` its ECDH point; `time` Unix seconds or zero; `server_name` the station called; `server_fp` the server certificate it holds; `manifest_hint` an optional 4-byte hint; `request` application bytes; `signature` covers the hello and is zero until signed.

### `Result_` [@ANCHOR: ham_quac_hello_result]

`src/wire.rs`. The result byte of a server hello: `Accepted` (0); `NotActed` (1), accepted but the request was not acted on; `CertWanted` (2), send the certificate in full; `Refused` (3); and `Cache` (4), answered by a cache. The discriminants are the wire values.

### `ServerHello` [@ANCHOR: ham_quac_server_hello]

`src/wire.rs`. The server hello of section 4.2. `callsign` is the answering station, `result` the outcome, `key_share` its ECDH point (absent when refused), `time` its clock, `cert` its certificate or fingerprint, `reason` the text of a refusal, and `signature` covers the exchange. A `CertWanted` answer ends after the result and is not signed.

### `Frame` [@ANCHOR: ham_quac_frame]

`src/wire.rs`. A frame of a data packet. `Ping`; `Ack` with received packet-number ranges, highest first; `Stream` with stream `id`, `offset`, `fin` and `data`; `PathChallenge` and `PathResponse` with 8 bytes; `Turn` (0 "answer me", 1 "nothing more to send"); and `Ticket` with its 8-byte `id` and lifetime in `minutes`. Other frame types of HAM-0029 are not built.

### `Drop_` [@ANCHOR: ham_quac_packet_drop]

`src/wire.rs`. Why a data packet was not taken. `Silent`: wrong tag, an old or repeated packet number, or too short; it is dropped with no answer, since anyone could have sent it. `Fault`: the tag was correct but a frame was unknown or malformed, so the other end is faulty and the connection is dropped.

### `Channel` [@ANCHOR: ham_quac_channel]

`src/wire.rs`. The packet protection of one connection. `send_key` and `recv_key` are the two 32-byte MAC keys, `id` the connection identifier, `to_server` the direction this end sends, `next` the next packet number to send, and `accepted` the numbers already received, used to refuse repeats.

### `ResumeHello` [@ANCHOR: ham_quac_resume_hello]

`src/wire.rs`. The resumed client hello of section 16.3: a ticket and a tag replace certificates, key share and signature. `callsign` is the caller, `ticket` the ticket identifier, `time` Unix seconds or zero, `manifest_hint` an optional hint, `request` an idempotent request or empty, and `tag` the 8-byte authenticator.

### `ResumeAnswer` [@ANCHOR: ham_quac_resume_answer]

`src/wire.rs`. The server's answer to a resumed hello. `callsign` is the answering station, `resumed` is true when the ticket was accepted and false for "ticket unknown", `nonce` is the server's 8-byte fresh value and `tag` its authenticator. A "ticket unknown" answer ends after the result and carries neither.

### `Capture` [@ANCHOR: ham_quac_pcapng_capture]

`examples/support/pcapng.rs`. A pcapng capture being built in memory by the example programs. `bytes` holds the file so far (section header, interface block and packet blocks) ready to be written out, and `micros` is the timestamp in microseconds given to the next packet block.

### `PtyHost` [@ANCHOR: ham_quac_pty_host]

`examples/support/pty_host.rs`. The example `SessionHost`: it starts programs on a pseudo-terminal or pipes. `shell` is the program run for a `Shell` request and `programs` maps a registered name to its command and fixed arguments. Permission is checked by the server's grants before this host is asked.

### `Running` [@ANCHOR: ham_quac_pty_running]

`examples/support/pty_host.rs`. One program started by the example host. `child` is the process; `input` where input is written; `out` the terminal or standard output, then standard error; `terminal` whether it runs on a pseudo-terminal; `unwritten` input not yet accepted by the program; `exit` how it ended; `reported` whether that has been passed on.
