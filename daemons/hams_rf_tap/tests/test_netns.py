# SPDX-License-Identifier: AGPL-3.0-or-later
"""The RF tap (HAM-0031) end to end in private network namespaces (`unshare -Urn`, no radio, no root).

Namespace A is the node, namespace B the far side. veth vr0/vr1 stands for the radio, vw0/vw1 for the wired internet. The
collector runs in B. Shown: packets sent and received on the radio reach a viewer as pcapng with call sign, interface and
direction; with the uplink down the radio traffic still flows, nothing crosses the radio for the tap, and what was held is
delivered when the link returns. Set HAMS_RF_TAP_BIN to the built binary. Run: python3 -m unittest test_netns"""
import os, pathlib, shutil, socket, struct, subprocess, sys, tempfile, time, unittest

HERE = pathlib.Path(__file__).resolve().parent
os.environ["PATH"] += ":/usr/sbin:/sbin"
BIN = os.environ.get("HAMS_RF_TAP_BIN") or str(pathlib.Path(os.environ.get("CARGO_TARGET_DIR", HERE.parent / "target")) / "debug" / "hams_rf_tap")


def sh(*argv):
    subprocess.run(argv, check=True)


def udp(payload, to, netns=None):
    code = "import socket;s=socket.socket(2,2);s.sendto(%r,(%r,9999))" % (payload, to)
    sh(*(["nsenter", "-t", str(netns), "-n"] if netns else []), sys.executable, "-c", code)


def blocks(data):
    while len(data) >= 12:
        kind, length = struct.unpack_from("<II", data)
        if len(data) < length:
            return
        yield kind, data[8:length - 4]
        data = data[length:]


def options(data):
    out = {}
    while len(data) >= 4:
        code, length = struct.unpack_from("<HH", data)
        if not code:
            break
        out[code] = data[4:4 + length]
        data = data[4 + (length + 3) // 4 * 4:]
    return out


def packets(stream):
    """(callsign, interface, direction, ip packet) for every packet in a pcapng stream."""
    interfaces, found = [], []
    for kind, body in blocks(stream):
        if kind == 1:
            o = options(body[8:])
            interfaces.append((o[3].decode(), o[2].decode()))
        elif kind == 6:
            number, _, _, caplen = struct.unpack_from("<IIII", body)
            flags = struct.unpack("<I", options(body[20 + (caplen + 3) // 4 * 4:])[2])[0]
            found.append(interfaces[number] + ({1: "in", 2: "out"}[flags], body[20:20 + caplen]))
    return found


class Viewer:
    def __init__(self, port):
        self.s = socket.create_connection(("203.0.113.2", port), timeout=30)
        self.data = b""

    def until(self, *marks):
        end = time.time() + 60
        while True:
            found = packets(self.data)
            if all(any(m in p[3] for p in found) for m in marks):
                return found
            if time.time() > end:
                raise AssertionError("missing %r in %r" % (marks, found))
            self.data += self.s.recv(65536)


class Namespace(unittest.TestCase):
    # Tests [@ANCHOR: hams_rf_tap_collector_init] [@ANCHOR: hams_rf_tap_collector_send] [@ANCHOR: hams_rf_tap_collector_node]
    # Tests [@ANCHOR: hams_rf_tap_collector_viewer] [@ANCHOR: hams_rf_tap_collector_main] [@ANCHOR: hams_rf_tap_collector_cli]
    # Tests [@ANCHOR: hams_rf_tap_option] [@ANCHOR: hams_rf_tap_block] [@ANCHOR: hams_rf_tap_header]
    # Tests [@ANCHOR: hams_rf_tap_packet_block] [@ANCHOR: hams_rf_tap_ring_push] [@ANCHOR: hams_rf_tap_ring_next]
    # Tests [@ANCHOR: hams_rf_tap_ring_push] [@ANCHOR: hams_rf_tap_ring_next] [@ANCHOR: hams_rf_tap_header]
    # Tests [@ANCHOR: hams_rf_tap_packet_block] [@ANCHOR: hams_rf_tap_args] [@ANCHOR: hams_rf_tap_capture]
    # Tests [@ANCHOR: hams_rf_tap_stream] [@ANCHOR: hams_rf_tap_main] [@ANCHOR: hams_rf_tap_check]
    # Tests [@ANCHOR: hams_rf_tap_open] [@ANCHOR: hams_rf_tap_recv] [@ANCHOR: hams_rf_tap_lost]
    # Tests [@ANCHOR: hams_rf_tap_connect_one] [@ANCHOR: hams_rf_tap_connect]
    def test_tap(self):
        if os.environ.get("RF_TAP_INSIDE"):
            return self.inside()
        if not (shutil.which("unshare") and shutil.which("ip") and os.path.exists(BIN)):
            self.skipTest("needs unshare, ip and %s" % BIN)
        sh("unshare", "-Urn", "env", "RF_TAP_INSIDE=1", "HAMS_RF_TAP_BIN=" + BIN, sys.executable, "-m", "unittest", "-v", str(pathlib.Path(__file__)))

    def inside(self):
        far = subprocess.Popen(["unshare", "-n", "sleep", "600"])
        self.addCleanup(far.wait)
        self.addCleanup(far.kill)
        mine = os.readlink("/proc/self/ns/net")
        while os.readlink("/proc/%d/ns/net" % far.pid) == mine:
            time.sleep(0.05)
        there = ["nsenter", "-t", str(far.pid), "-n"]
        sh("ip", "link", "set", "lo", "up")
        for near, peer, net in (("vr0", "vr1", "198.51.100"), ("vw0", "vw1", "192.0.2"), ("vv0", "vv1", "203.0.113")):
            sh("ip", "link", "add", near, "type", "veth", "peer", "name", peer, "netns", str(far.pid))
            sh("ip", "addr", "add", net + ".1/24", "dev", near)
            sh("ip", "link", "set", near, "up")
            sh(*there, "ip", "addr", "add", net + ".2/24", "dev", peer)
            sh(*there, "ip", "link", "set", peer, "up")
        collector = subprocess.Popen(there + [sys.executable, str(HERE.parent / "collector.py")], stdout=subprocess.PIPE, text=True)
        assert collector.stdout is not None
        self.addCleanup(collector.stdout.close)
        self.addCleanup(collector.wait)
        self.addCleanup(collector.kill)
        self.assertEqual(collector.stdout.readline(), "nodes 7373 viewers 7374\n")
        viewer = Viewer(7374)  # on its own link, so it stays connected while the node's uplink is down
        self.addCleanup(viewer.s.close)
        node = subprocess.Popen([BIN, "--callsign", "K6BP", "--iface", "vr0", "--uplink", "vw0", "--collector", "192.0.2.2:7373"])
        self.addCleanup(node.wait)
        self.addCleanup(node.kill)
        time.sleep(1)
        udp(b"sent-by-node", "198.51.100.2")
        udp(b"heard-by-node", "198.51.100.1", far.pid)
        udp(b"not-on-radio", "192.0.2.2")
        found = viewer.until(b"sent-by-node", b"heard-by-node")
        for mark, direction in ((b"sent-by-node", "out"), (b"heard-by-node", "in")):
            hit = [p for p in found if mark in p[3] and p[3][9] == 17]  # ICMP errors quote the payload too
            self.assertEqual([p[:3] for p in hit], [("K6BP", "vr0", direction)])
            self.assertEqual(hit[0][3][0] >> 4, 4)
        self.assertFalse([p for p in found if b"not-on-radio" in p[3]])

        # A second node with an AX.25 interface: one merged stream with two link types.
        def block(kind, body):
            return struct.pack("<II", kind, len(body) + 12) + body + struct.pack("<I", len(body) + 12)

        frame = bytes.fromhex("82a0a4a640406096886eacb04061") + b"\x03\xf0ax25-frame!"
        other = socket.create_connection(("203.0.113.2", 7373), timeout=10)
        self.addCleanup(other.close)
        other.sendall(struct.pack("<IIIHHQI", 0x0A0D0D0A, 28, 0x1A2B3C4D, 1, 0, 2**64 - 1, 28)
                      + block(1, struct.pack("<HHIHH4sHH4sI", 3, 0, 65535, 2, 3, b"ax0", 3, 4, b"W1AW", 0))
                      + block(6, struct.pack("<IIIII", 0, 0, 0, len(frame), len(frame)) + frame + b"\0" * (-len(frame) % 4)
                                       + struct.pack("<HHII", 2, 4, 1, 0)))
        viewer.until(b"ax25-frame!")
        if shutil.which("tcpdump"):
            with tempfile.NamedTemporaryFile(suffix=".pcapng") as f:
                f.write(viewer.data[:sum(len(b) + 12 for _, b in blocks(viewer.data))])
                f.flush()
                read = subprocess.run(["tcpdump", "-n", "-r", f.name], capture_output=True, text=True)
                self.assertNotEqual(read.stdout + read.stderr, "")
        if shutil.which("tshark"):  # stock Wireshark reads the merged stream from a pipe, as a viewer does
            fields = ["frame.interface_name", "frame.interface_description", "frame.packet_flags_direction", "_ws.col.protocol"]
            shown = subprocess.run(["tshark", "-r", "-", "-T", "fields"] + [a for f in fields for a in ("-e", f)],
                                  input=viewer.data, capture_output=True, check=True)
            rows = [line.split("\t") for line in shown.stdout.decode().splitlines()]
            self.assertIn(["vr0", "K6BP"], [r[:2] for r in rows])
            self.assertIn(["ax0", "W1AW"], [r[:2] for r in rows])
            self.assertTrue(any("AX.25" in r[3] for r in rows), rows)
            live = subprocess.run(["tshark", "-i", "-", "-T", "fields", "-e", "frame.interface_description"],
                                  input=viewer.data, capture_output=True, timeout=30)
            self.assertIn(b"W1AW", live.stdout, live.stderr)
            self.assertIn(b"K6BP", live.stdout, live.stderr)

        # Wired link down, with a route over the radio that must not be used.
        sh("ip", "link", "set", "vw0", "down")
        sh("ip", "route", "add", "192.0.2.0/24", "via", "198.51.100.2")
        for i in range(5):
            udp(b"while-down-%d" % i, "198.51.100.2")
        time.sleep(25)
        sh("ip", "route", "del", "192.0.2.0/24", "via", "198.51.100.2")
        sh("ip", "link", "set", "vw0", "up")
        found = viewer.until(*[b"while-down-%d" % i for i in range(5)])
        self.assertFalse([p for p in found if p[3][9] == 6], "the tap's own TCP crossed the radio")
