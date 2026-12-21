#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Station identification check for a capture of the broadcast on an RF link (design note hams-net-reliable-broadcast section 6).

  bcast_rf_id.py capture.pcap [--udp-port 8444] [--tcp-port 8444] [--every 600] [--end-grace 30] [--extra-ids ids.txt]

Reads a classic libpcap file (tcpdump -w; Ethernet, raw IP or Linux cooked) taken on the RF side of a node. A UDP datagram
to or from --udp-port whose payload is a broadcast frame (1-byte length, the sender's callsign in clear, a kind byte) is an
identification by its source address. The HTTP fetches are the TCP flows to or from --tcp-port; the frames carry the call but
a TCP stream does not, so each flow must be covered by identifications of the same source address under the rule of
47 CFR 97.119(a): at least one every --every seconds (default 600) while the flow lasts, and one within --end-grace seconds
after its last packet (a design choice; the note says only "at the end"). Identifications that are not broadcast frames (the
node's own ID, an SSH DEBUG message) are passed as seconds-since-epoch, one per line, in --extra-ids; they count for every
address. Exit status 0 when every flow is covered, 1 otherwise, 2 for unreadable input. Output: one line per flow.
"""

import argparse
import math
import socket
import struct
import sys

FRAME_KINDS = range(0, 32)  # a design choice: kind bytes of the frame format are small numbers; anything else is not a frame


def read_pcap(data):
    """[(time, ip_version, src, dst, proto, sport, dport, payload)] for the TCP and UDP packets of a classic pcap."""
    if len(data) < 24:
        raise ValueError("not a pcap file")
    magic = data[:4]
    if magic in (b"\xd4\xc3\xb2\xa1", b"\x4d\x3c\xb2\xa1"):
        e, scale = "<", (1e-9 if magic[0] == 0x4D else 1e-6)
    elif magic in (b"\xa1\xb2\xc3\xd4", b"\xa1\xb2\x3c\x4d"):
        e, scale = ">", (1e-9 if magic[3] == 0x4D else 1e-6)
    else:
        raise ValueError("not a classic pcap file")
    link = struct.unpack(e + "I", data[20:24])[0]
    skip = {1: 14, 101: 0, 113: 16}.get(link)
    if skip is None:
        raise ValueError(f"unsupported link type {link}")
    out, i = [], 24
    while i + 16 <= len(data):
        sec, frac, caplen, _ = struct.unpack(e + "IIII", data[i:i + 16])
        pkt = data[i + 16:i + 16 + caplen]
        i += 16 + caplen
        p = _packet(pkt[skip:])
        if p:
            out.append((sec + frac * scale,) + p)
    return out


def _packet(ip):
    if not ip:
        return None
    ver = ip[0] >> 4
    if ver == 4 and len(ip) >= 20:
        ihl, proto, src, dst = (ip[0] & 15) * 4, ip[9], socket.inet_ntoa(ip[12:16]), socket.inet_ntoa(ip[16:20])
        l4 = ip[ihl:]
    elif ver == 6 and len(ip) >= 40:
        proto, src, dst = ip[6], socket.inet_ntop(socket.AF_INET6, ip[8:24]), socket.inet_ntop(socket.AF_INET6, ip[24:40])
        l4 = ip[40:]
    else:
        return None
    if proto == 17 and len(l4) >= 8:
        return (ver, src, dst, "udp", *struct.unpack("!HH", l4[:4]), l4[8:])
    if proto == 6 and len(l4) >= 20:
        return (ver, src, dst, "tcp", *struct.unpack("!HH", l4[:4]), l4[(l4[12] >> 4) * 4:])
    return None


def frame_call(payload):
    """The callsign of a broadcast frame payload, or None."""
    if len(payload) < 3:
        return None
    n = payload[0]
    call = payload[1:1 + n]
    if not 3 <= n <= 12 or len(payload) < n + 2 or payload[n + 1] not in FRAME_KINDS:
        return None
    try:
        s = call.decode("ascii")
    except UnicodeDecodeError:
        return None
    return s if s.replace("/", "").isalnum() and any(c.isdigit() for c in s) and s.upper() == s else None


def analyse(packets, udp_port, tcp_port, every=600.0, end_grace=30.0, extra_ids=()):
    """List of dicts, one per TCP flow to or from tcp_port: flow, start, end, ids (times), ok, why."""
    ids = {}
    for t, _, src, _, proto, sport, dport, payload in packets:
        if proto == "udp" and udp_port in (sport, dport) and frame_call(payload):
            ids.setdefault(src, []).append(t)
    flows = {}
    for t, _, src, dst, proto, sport, dport, payload in packets:
        if proto == "tcp" and tcp_port in (sport, dport):
            key = tuple(sorted([(src, sport), (dst, dport)]))
            f = flows.setdefault(key, {"start": t, "end": t, "senders": {}})
            f["end"] = t
            f["senders"][src] = f["senders"].get(src, 0) + len(payload)
    out = []
    for key, f in sorted(flows.items(), key=lambda kv: kv[1]["start"]):
        # the station that sent the data is the one that must identify; a flow with no data is a failed connect
        sender = max(f["senders"], key=f["senders"].get)
        times = sorted(set(ids.get(sender, []) + list(extra_ids)))
        ok, why = True, ""
        edges = [t for t in times if f["start"] - every <= t <= f["end"] + end_grace]
        prev = f["start"]
        for t in [x for x in edges if x >= f["start"]] + [f["end"] + 0.0]:
            if t - prev > every:
                ok, why = False, f"no identification between {prev:.0f} and {t:.0f}"
                break
            prev = t
        if ok and not any(f["end"] <= t <= f["end"] + end_grace for t in times):
            ok, why = False, f"no identification within {end_grace:.0f} s after the end"
        if ok and not any(t <= f["start"] + every for t in edges):
            ok, why = False, "no identification near the start"
        out.append({"flow": key, "sender": sender, "start": f["start"], "end": f["end"],
                    "ids": [t for t in times if f["start"] - every <= t <= f["end"] + end_grace], "ok": ok, "why": why})
    return out


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("capture")
    p.add_argument("--udp-port", type=int, default=8444)
    p.add_argument("--tcp-port", type=int, default=8444)
    p.add_argument("--every", type=float, default=600.0)
    p.add_argument("--end-grace", type=float, default=30.0)
    p.add_argument("--extra-ids")
    a = p.parse_args(argv)
    try:
        with open(a.capture, "rb") as f:
            packets = read_pcap(f.read())
        extra = []
        if a.extra_ids:
            with open(a.extra_ids) as f:
                extra = [float(x) for x in f.read().split()]
            if not all(math.isfinite(x) for x in extra):
                raise ValueError("extra ids must be finite numbers")
    except (OSError, ValueError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    res = analyse(packets, a.udp_port, a.tcp_port, a.every, a.end_grace, extra)
    for r in res:
        print(f"{'OK  ' if r['ok'] else 'FAIL'} {r['sender']} {r['start']:.0f}-{r['end']:.0f} ids={len(r['ids'])} {r['why']}")
    if not res:
        print("no HTTP flows in the capture")
    return 0 if all(r["ok"] for r in res) else 1


if __name__ == "__main__":
    sys.exit(main())
