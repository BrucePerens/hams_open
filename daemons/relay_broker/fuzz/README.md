# relay_broker fuzz targets

libFuzzer targets for the broker's untrusted input: `wire_request` and `wire_response` (`Request::decode` and
`Response::decode`; whatever decodes must re-encode to something that decodes to the same value, and
`frame_body_len` must not panic) and `config_parse` (`Config::parse`), and `hub_config_render` (a decoded hub request rendered into `hostapd.conf` and `dnsmasq.conf`: no panic, only printable ASCII, and a value never adds a line).

Build and run exactly as in `../../radiod_client/fuzz/README.md` (own workspace root; `cargo +nightly fuzz run <target>`,
or the stable `RUSTC_BOOTSTRAP` recipe there).

Added 2026-12-10: `policy_check_path` (`Policy::check_path` on arbitrary client paths: no panic; an accepted path is byte-for-byte the one given, absolute under the device root, no empty, `.` or `..` segment, not on the deny list) and `audit_json_line` (`AuditEvent::to_json_line` with an arbitrary detail: one line, valid JSON, the detail comes back unchanged).
