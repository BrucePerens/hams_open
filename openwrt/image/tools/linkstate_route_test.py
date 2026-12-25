#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""HAM-0024 section 14, the route comparison with the internet gone: do the link-state router's computed routes equal BGP's? Usage: linkstate_route_test.py IMAGE

Three OpenWrt x86-64 hub guests in a line, K6BP - K7XYZ - N0CALL (QEMU, no root; `-netdev user,restrict=on`, so hams.com and everything else is unreachable; the links are
QEMU socket netdevs, nothing encrypted). Each runs real BIRD (eBGP to its neighbours over link-local addresses, exporting its own /56; written by this test, because no
product configuration has BGP between hubs) and the image's `hams_node_linkstate` in shadow mode. Each hub's routing file is signed with a THROWAWAY test CA made here
and posted to the hub's own publish endpoint (the daemon does not originate it). IMAGE: build_test_image.sh -l BIN with HAMS_IMAGE_PACKAGES="bird2 ip-full".
Checks: the daemon's shadow report says 2 computed, 2 BGP, 0 differ on all three; then, shadow off, the kernel forwards on the link-state route (proto 201, metric 50)
with BIRD's (metric 100) still there. Exit 0 = all passed."""

import base64
import hashlib
import json
import os
import pathlib
import struct
import subprocess
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from hub_offline_test import Guest, data_disk, throwaway_ca  # noqa: E402

PORT = 20000 + os.getpid() % 20000  # the two socket links use PORT and PORT + 1 on loopback of the host
CALLS = ["K6BP", "K7XYZ", "N0CALL"]
BLOCKS = {c: "2001:db8:ab00:%d000::/56" % (i + 4) for i, c in enumerate(CALLS)}
# per hub: (neighbour, device, neighbour's IPv4 for gossip, neighbour's link-local), then its own (device, IPv4, link-local)
LINKS = {
    "K6BP": ([("K7XYZ", "eth1", "192.168.50.2", "fe80::b1")], [("eth1", "192.168.50.1", "fe80::a1")]),
    "K7XYZ": ([("K6BP", "eth1", "192.168.50.1", "fe80::a1"), ("N0CALL", "eth2", "192.168.51.2", "fe80::c1")],
              [("eth1", "192.168.50.2", "fe80::b1"), ("eth2", "192.168.51.1", "fe80::b2")]),
    "N0CALL": ([("K7XYZ", "eth1", "192.168.51.1", "fe80::b2")], [("eth1", "192.168.51.2", "fe80::c1")]),
}


def lp(data):
    return struct.pack(">H", len(data)) + data


def publish_request(call, routing, key, chain_pem, leaf_der):
    """The HTTP request (the daemon needs a Content-Length, which uclient-fetch --post-file does not send) of the POST that publishes `routing` as `call`'s routing file, seq 1: a signed head (the form of hams_net_bcast encode) beside the file."""
    name = b"hamlink-route"
    channel = hashlib.sha256(b"hams-bcast-v1\0" + call.encode() + b"\0" + name).digest()[:16]
    stamp = struct.pack(">QQ", 1, int(time.time()))
    fingerprint = hashlib.sha256(leaf_der).digest()
    file_sha = hashlib.sha256(routing).digest()
    signed = b"hams-bcast-msg-v1\0" + channel + stamp + lp(call.encode()) + file_sha + b"\0" + fingerprint + hashlib.sha256(b"").digest()
    sig = subprocess.run(["openssl", "dgst", "-sha256", "-sign", str(key)], input=signed, check=True, capture_output=True).stdout
    head = channel + lp(call.encode()) + lp(name) + stamp + lp(call.encode()) + file_sha + b"\0" + fingerprint + lp(sig) + struct.pack(">I", 0)
    body = json.dumps({"chain_pem": chain_pem, "head": base64.b64encode(head).decode(), "file": base64.b64encode(routing).decode()}, separators=(",", ":"))
    return "POST /bcast/%s HTTP/1.0\r\nContent-Length: %d\r\n\r\n%s" % (channel.hex(), len(body), body)


POST = "(cat /mnt/request; sleep 3) | nc 127.0.0.1 7375"


def configs(call):
    nbrs, _ = LINKS[call]
    conf = "me %s\nbind 0.0.0.0:7374\nhubs /mnt/hubs\nroots /mnt/root.pem\ncerts /mnt/operating.pem\ncrls /tmp/no-crl-held\nissuer_keys /mnt/issuer_keys\npublish 127.0.0.1:7375\n" % call
    conf += "".join("neighbour %s %s:7374 %s %s\n" % (n, ip, dev, ll) for n, dev, ip, ll in nbrs)
    i = CALLS.index(call)
    bird = "router id 10.0.0.%d;\nprotocol device {}\nprotocol static own { ipv6; route %s unreachable; }\n" % (i + 1, BLOCKS[call])
    bird += "protocol kernel { metric 100; ipv6 { import none; export where source != RTS_STATIC; }; }\n"
    for n, dev, _ip, ll in nbrs:
        mine = next(m[2] for m in LINKS[call][1] if m[0] == dev)
        bird += "protocol bgp to_%s { local %s as %d; neighbor %s%%'%s' as %d; ipv6 { import all; export all; next hop self; }; }\n" % (
            n, mine, 4200000001 + i, ll, dev, 4200000001 + CALLS.index(n))
    routing = "hub %s %s\n" % (call, BLOCKS[call]) + "".join("link %s rf 10\n" % n for n, *_ in nbrs)
    return conf, bird, "".join(sorted(routing.splitlines(True))).encode()


def main():
    image = pathlib.Path(sys.argv[1])
    failures = []

    def check(name, ok, detail=""):
        print("%s %s %s" % ("PASS" if ok else "FAIL", name, detail.strip().replace("\n", " | ")[-600:]), flush=True)
        if not ok:
            failures.append(name)

    with tempfile.TemporaryDirectory() as tmp:
        d = pathlib.Path(tmp)
        ca = throwaway_ca.ThrowawayCA(d / "ca", "Route Comparison Test")
        certs = {c: ca.issue(c.lower(), callsign=c, days=4) for c in CALLS}
        point = subprocess.run(["sh", "-c", "openssl x509 -in %s -noout -pubkey | openssl ec -pubin -conv_form uncompressed -outform DER 2>/dev/null | tail -c 65 | od -An -v -tx1 | tr -d ' \\n'" % certs["K6BP"][0]],
                               check=True, capture_output=True, text=True).stdout  # a stand-in relay issuer key pin (nothing here is signed by it)
        hubs = "hamlink-hubs 1\n" + "".join("hub %s %s\n" % (c, BLOCKS[c]) for c in CALLS)
        guests = {}
        try:
            socks = {"K6BP": ["listen=127.0.0.1:%d" % PORT], "K7XYZ": ["connect=127.0.0.1:%d" % PORT, "listen=127.0.0.1:%d" % (PORT + 1)],
                     "N0CALL": ["connect=127.0.0.1:%d" % (PORT + 1)]}
            for i, call in enumerate(CALLS):
                conf, bird, routing = configs(call)
                cert, key = certs[call]
                chain = cert.read_text() + ca.intermediates.read_text()
                der = subprocess.run(["openssl", "x509", "-in", str(cert), "-outform", "DER"], check=True, capture_output=True).stdout
                request = publish_request(call, routing, key, chain, der)
                data = d / call
                data.mkdir()
                for name, text in {"ls.conf": conf, "bird.conf": bird, "request": request, "hubs": hubs, "issuer_keys": point + "\n",
                                   "root.pem": pathlib.Path(ca.anchors).read_text(), "operating.pem": ca.intermediates.read_text()}.items():
                    (data / name).write_text(text)
                guests[call] = Guest(call, image, data_disk(d, data), d, ["socket,id=ID," + s for s in socks[call]], 0x20 + i)
                time.sleep(1)  # the listener first
            for g in guests.values():
                g.boot()
            for call, g in guests.items():
                g.run("mount -o ro /dev/vdb /mnt; /etc/init.d/firewall stop; /etc/init.d/bird stop; ifdown wan; ifdown wan6; sleep 4", 60)
                g.run("sysctl -w net.ipv6.conf.all.forwarding=1")
                for dev, ip, ll in LINKS[call][1]:
                    out, _ = g.run("ip link set %s up && ip addr add %s/24 dev %s && ip addr add %s/64 dev %s nodad; echo a=$?" % (dev, ip, dev, ll, dev))
                    check("%s: %s configured" % (call, dev), "a=0" in out, out)
            out, _ = guests["K6BP"].run("uclient-fetch -T 5 -qO /dev/null http://hams.com/ 2>&1; echo fetch=$?", 40)
            check("hams.com is unreachable", "fetch=0" not in out, out)
            for call, g in guests.items():
                out, _ = g.run("bird -c /mnt/bird.conf -s /tmp/bird.ctl; echo b=$?", 30)
                check("%s: BIRD starts" % call, "b=0" in out, out)
                g.run("{ cat /mnt/ls.conf; echo shadow on; } > /tmp/ls.conf; (/usr/sbin/hams_node_linkstate /tmp/ls.conf > /tmp/ls.log 2>&1 &); sleep 2", 20)
            time.sleep(5)
            for call, g in guests.items():
                out, rc = g.run(POST, 30)
                check("%s: its routing file is accepted" % call, " 201 Created" in out, out)
            want = "2 computed, 2 BGP, 0 differ"
            end = time.time() + 200
            for call, g in guests.items():
                out = ""
                while True:
                    out, _ = g.run("grep -E 'computed|BGP' /tmp/ls.log | tail -4; ip -6 route show proto bird", 20)
                    summaries = [line for line in out.splitlines() if line.endswith(" differ")]
                    if (summaries and summaries[-1].endswith(want)) or time.time() > end:
                        break
                    time.sleep(10)
                check("%s: computed routes equal BGP's (shadow: %s)" % (call, want), bool(summaries) and summaries[-1].endswith(want), out)
                out, _ = g.run("ip -6 route show proto 201; echo end")
                check("%s: shadow mode installed nothing" % call, "metric" not in out, out)
            # cut-over: the computed routes are installed and preferred; BIRD's stay
            for g in guests.values():
                g.run("kill $(pgrep hams_node_linkstate); sleep 1; (/usr/sbin/hams_node_linkstate /mnt/ls.conf > /tmp/ls.log 2>&1 &); sleep 3", 20)
            for call, g in guests.items():
                out, rc = g.run(POST, 30)
                print("%s republish: %s" % (call, out.strip()), flush=True)  # 422 when a neighbour already gave the daemon its own file back
            others = {c: [BLOCKS[o].split("::")[0] + "::1" for o in CALLS if o != c] for c in CALLS}
            for call, g in guests.items():
                cmd = "; ".join("ip -6 route get fibmatch %s" % a for a in others[call])
                end = time.time() + 150
                while True:
                    out, _ = g.run(cmd, 20)
                    good = out.count("proto 201 metric 50") == 2
                    if good or time.time() > end:
                        break
                    time.sleep(10)
                check("%s: the kernel forwards to both other hubs on link-state routes" % call, good, out)
                out, _ = g.run("ip -6 route show proto bird")
                check("%s: BIRD's two routes remain as fallback" % call, out.count("metric 100") == 2, out)
        finally:
            for g in guests.values():
                g.close()
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
