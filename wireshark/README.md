# Wireshark plug-ins for the hams.com protocols

Everything we put on the air is in the clear. These Lua plug-ins let anyone monitoring it read it with stock Wireshark or tshark (tested
with tshark 4.4). Nothing to build, no keys needed.

| File | Protocol | Port |
|---|---|---|
| `hams-quac.lua` | QUAC (HAM-0029): hellos (also resumed), data frames, address changes, text sessions, file transfer requests | UDP 8443 |
| `hams-bcast.lua` | Reliable broadcast (HAM-0006): subscriptions, neighbour frames, routing, grant, hub-list and CRL channels; deprecation-list gossip (HAM-0025) | UDP 8444 |
| `hams-ssh-none.lua` | SSH with cipher `none` (HAM-0004) | TCP 2022 |
| `hams-tls-integrity.lua` | The clear content of integrity-only TLS 1.3 (HAM-0005, RFC 9150) | any TLS |

## Install

Copy the `.lua` files into your personal plugin folder and restart Wireshark. **Help > About Wireshark > Folders > Personal Lua
Plugins** shows where it is (usually `~/.local/lib/wireshark/plugins` on Linux and macOS, `%APPDATA%\Wireshark\plugins` on Windows).
To try one without installing: `tshark -X lua_script:hams-quac.lua -r samples/quac.pcapng`.

## Use

Open a capture. The display filters are `hamquac`, `hambcast`, `hamssh` and `hamtls`, for example `hambcast.namespace == "hams.com"`
or `hamquac.callsign == "K1ABC"`. In our captures the pcapng interface name carries the callsigns, because QUAC data packets do not.
For another port use **Decode As**.

## Limits

- Signatures, tags and MACs are shown, not checked.
- A broadcast delta (zstd) is shown as bytes. Certificates are shown as DER bytes.
- QUAC hellos in several packets are rejoined. Stream data and session records split across packets are not.
- QUAC data packets are recognised by their first byte, so other UDP traffic on 8443 starting `0x40` or `0x42` will be misread.
- The SSH and TLS plug-ins need the capture to include the start of the connection.

## Sample captures and tests

`samples/` holds captures of test traffic made on one computer with throwaway keys; no radio is involved.

- `quac.pcapng`: `cargo run --example wireshark_capture -- ../../wireshark/samples/quac.pcapng` in `daemons/ham_quac`.
- `bcast.pcapng`: the same in `daemons/hams_net_bcast`.
- `ssh-none.pcapng`, `tls-integrity.pcapng`: `samples/make_stream_samples.py` (needs our Dropbear build and OpenSSL).

Test: `python3 -m unittest discover -s tests` (needs tshark and editcap, Debian package `tshark`).

## Licence

AGPL-3.0-or-later, like the rest of this repository. It can be combined with Wireshark (GPL-2.0-or-later) under version 3 of the GPL
(GPL-3.0 section 13).
