# seplos_rs

SEPLOS BMS emergency-state monitor (rules in `HANDOVER.md` and `README.md`).

- [@ANCHOR: seplos_rs_trusted] `clock.rs` `trusted`: The clock is trusted when NTP is synchronised, or an RTC is asserted with a trusted time on file, or an NTP sync was seen within the free-run limit; a clock before the floor date or behind the saved trusted time never is.
- [@ANCHOR: seplos_rs_monitor_update] `emergency.rs` `Monitor::update`: One observation moves the state: it enters on an untrusted clock, sun up without charging (unless charge is at least 90%), or charge at or below 20%, and leaves only with a trusted clock, sun up, charging or charge at least 90%, and charge at or above 30%; each transition is returned once.
- [@ANCHOR: seplos_rs_monitor_resume] `emergency.rs` `Monitor::resumed`: A monitor can start already in an emergency (saved by a previous run), so after a restart the exit rule still fires `Exited` once and `emergency_end` runs.
- [@ANCHOR: seplos_rs_reason_as_string] `emergency.rs` `Reason::as_string`: The reasons for an emergency, joined into the text passed to the hook as SEPLOS_REASON.
- [@ANCHOR: seplos_rs_date_from_days] `history.rs` `Date::from_days`: A day count since 1970-01-01 becomes a calendar date (proleptic Gregorian).
- [@ANCHOR: seplos_rs_date_parse] `history.rs` `Date::parse`: A history file date `YYYY-MM-DD` is read back; anything else is refused.
- [@ANCHOR: seplos_rs_history_record] `history.rs` `History::record`: A sample updates the day's lowest and highest charge, amp-hours in and out (long gaps are not counted) and emergency hours, and the 48-hour five-minute sample list.
- [@ANCHOR: seplos_rs_history_periods] `history.rs` `History::periods`: Days are grouped by a key (month, year, calendar month) into period summaries for the graphs.
- [@ANCHOR: seplos_rs_history_to_text] `history.rs` `History::to_text`: The history is written as plain text, one line per day and per sample.
- [@ANCHOR: seplos_rs_history_from_text] `history.rs` `History::from_text`: A damaged history file loses only the damaged lines.
- [@ANCHOR: seplos_rs_check_hook] `main.rs` `check_hook`: A hook runs only if it is an executable regular file not writable by group or others, in a directory not writable by group or others.
- [@ANCHOR: seplos_rs_emergency_flag] `main.rs` `set_emergency_flag`: The `--emergency-file` exists exactly while an emergency is on (written before `emergency_start`, removed after `emergency_end`), so a restarted monitor resumes it instead of leaving the system in the emergency target.
- [@ANCHOR: seplos_rs_main] `main.rs` `main`: The monitor polls the BMS, runs the state machines and fires the hooks; out-of-range arguments exit 2.
- [@ANCHOR: seplos_rs_observation_env] `main.rs` `observation_env`: Hooks receive SEPLOS_REASON, SOC, CURRENT, VOLTAGE, SUN_UP, CHARGING and CLOCK_TRUSTED in the environment.
- [@ANCHOR: seplos_rs_run_hook] `main.rs` `run_hook`: A hook is run by full path from the hook directory with SEPLOS_EVENT set; a refused or failing hook is logged and never stops the monitor.
- [@ANCHOR: seplos_rs_save_history] `main.rs` `save_history`: The history is written to a temporary file and renamed into place.
- [@ANCHOR: seplos_rs_save_last_trusted] `main.rs` `save_last_trusted`: The last trusted time is saved so a clock that went backwards is never trusted.
- [@ANCHOR: seplos_rs_probe_tick] `probe.rs` `Probe::tick`: In an emergency a probe window opens every interval and closes after its duration; leaving the emergency cancels it without a close action.
- [@ANCHOR: seplos_rs_protocol_error_display] `protocol.rs` `ProtocolError::fmt`: Each protocol failure has a readable message.
- [@ANCHOR: seplos_rs_decode_reply] `protocol.rs` `decode_reply`: A reply is accepted only with a `~` start, major version 2, correct length checksum and frame checksum, a zero response code and hex INFO.
- [@ANCHOR: seplos_rs_encode_request] `protocol.rs` `encode_request`: A request frame is `~` VER ADR DEV CID2 LENGTH INFO CHKSUM CR in ASCII hex.
- [@ANCHOR: seplos_rs_exchange] `protocol.rs` `exchange`: A reply is read as the 13-byte header, exactly the advertised INFO length, then checksum and CR, so a short INFO still decodes (the seplos_c offset bug).
- [@ANCHOR: seplos_rs_hex4] `protocol.rs` `hex4`: Four ASCII hex characters decode to a 16-bit value.
- [@ANCHOR: seplos_rs_hex_digit] `protocol.rs` `hex_digit`: One ASCII hex character decodes to 0-15; anything else is refused.
- [@ANCHOR: seplos_rs_sun_elevation] `sun.rs` `elevation_deg`: Solar elevation from the unix time, latitude and longitude; the sun is up above -0.833 degrees.
- [@ANCHOR: seplos_rs_telemetry_reader_take] `telemetry.rs` `Reader::take`: The INFO cursor refuses to read past the end.
- [@ANCHOR: seplos_rs_telemetry_parse] `telemetry.rs` `parse`: Current is a signed two's-complement count of 10 mA (positive while charging), voltage is in 10 mV and state of charge in 0.1%.
- [@ANCHOR: seplos_rs_telemetry_read] `telemetry.rs` `read`: The BMS at an address is asked for a pack and the answer decoded.
- [@ANCHOR: seplos_rs_web_handle] `web.rs` `handle`: One request line is read with a timeout and answered; bad requests get 400 or 405.
- [@ANCHOR: seplos_rs_web_num] `web.rs` `num`: A non-finite number is shown as 0 so the JSON stays valid.
- [@ANCHOR: seplos_rs_web_parse_request_line] `web.rs` `parse_request_line`: Only GET and HEAD with an origin-form path are accepted.
- [@ANCHOR: seplos_rs_web_periods_json] `web.rs` `periods_json`: Period summaries are served as a JSON array.
- [@ANCHOR: seplos_rs_web_respond] `web.rs` `respond`: The page and its read-only JSON endpoints; unknown paths get 404.
- [@ANCHOR: seplos_rs_web_serve] `web.rs` `serve`: Connections are served one short thread each, at most a fixed number at once, and the rest get 503.
- [@ANCHOR: seplos_rs_web_status_text] `web.rs` `status_text`: Status codes 200, 400, 404 and 405 have their reason phrases.
- [@ANCHOR: seplos_rs_web_write_response] `web.rs` `write_response`: A response carries content type, length, no-store and a content security policy; HEAD gets no body.
