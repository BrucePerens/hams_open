#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""UDP and HTTP between two relays behind two STOCK AREDN x86-64 nodes (QEMU, no root; design note section 4).

Usage: aredn_reach_test.py AREDN_IMAGE HOST_IMAGE PROBE_BINARY. HOST_IMAGE is a stock OpenWrt x86-64 image (the two relay
hosts), PROBE_BINARY a static musl `hams_net_probe`. Exit 0 = all passed. About 5 minutes; run through agent_procs.py.

Four guests: relay A - node A - (DtD link) - node B - relay B. An AREDN x86 node carries its LAN (untagged) and its DtD
link (VLAN 2) on one port, so each node's port is a QEMU hub with a socket to its relay and one to `Vlan2Bridge`, which
joins the two nodes and passes only VLAN 2. Each node is set up as its owner would (`firstuse_setup`, `node-setup`, reboot).
Two LAN modes are checked: the default ("direct", dmz_mode 3) and NAT (dmz_mode 0) without and then with port forwards."""

import argparse
import functools
import http.server
import os
import queue
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "image" / "tools"))
from smoke_test import BOOT_PROMPT, Console, free_port  # noqa: E402
sys.path.insert(0, str(Path(__file__).resolve().parent))
import aredn_firewall  # noqa: E402

PORT = 8444  # the gossip port, used here for the UDP leg and the HTTP leg


# [@ANCHOR: aredn_reach_vlan2]
def is_dtdlink(frame):
    """True for an 802.1Q frame tagged VLAN 2, AREDN's DtD link."""
    return len(frame) >= 16 and frame[12:14] == b"\x81\x00" and (struct.unpack("!H", frame[14:16])[0] & 0x0FFF) == 2


# [@ANCHOR: aredn_reach_bridge]
class Vlan2Bridge:
    """A cable between the two nodes: accepts QEMU `-netdev socket,connect=` peers and passes VLAN 2 frames between them."""

    def __init__(self):
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.port = self.listener.getsockname()[1]
        self.peers = []
        self.lock = threading.Lock()
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self):
        while True:
            try:
                conn, _ = self.listener.accept()
            except OSError:
                return
            with self.lock:
                self.peers.append(conn)
            threading.Thread(target=self._pump, args=(conn,), daemon=True).start()

    def _pump(self, conn):
        stream = conn.makefile("rb")
        while True:
            head = stream.read(4)
            if len(head) < 4:
                return
            frame = stream.read(struct.unpack("!I", head)[0])
            if not is_dtdlink(frame):
                continue
            with self.lock:
                for peer in self.peers:
                    if peer is not conn:
                        try:
                            peer.sendall(head + frame)
                        except OSError:
                            pass

    def close(self):
        self.listener.close()


# [@ANCHOR: aredn_reach_guest]
class Guest(Console):
    """A Console with its own network devices (Console always adds a user-mode NIC first, which a node must not have)."""

    def __init__(self, image, net):
        accel = ["-enable-kvm", "-cpu", "host"] if os.access("/dev/kvm", os.W_OK) else ["-cpu", "max"]
        cmd = ["qemu-system-x86_64", *accel, "-m", "384", "-smp", "2", "-display", "none", "-monitor", "none",
               "-serial", "stdio", "-drive", "file=%s,format=raw,if=virtio,snapshot=on" % image, *net]
        self.proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.buf = ""
        self.q = queue.Queue()
        threading.Thread(target=self._read, daemon=True).start()

    def boot(self, timeout=300):
        if self.wait_for(lambda b: BOOT_PROMPT in b or None, timeout) is None:
            raise RuntimeError("no console prompt: " + self.buf[-300:])
        time.sleep(3)
        self.send("\n")
        time.sleep(5)

    def sh(self, script, timeout=90):
        """Run a script; its output without colour codes, or "TIMEOUT"."""
        self.send("cat > /tmp/s.sh <<'HAMS_EOF'\n%s\nHAMS_EOF\n" % script.strip())
        res = self.run("sh /tmp/s.sh", timeout)
        return re.sub(r"\x1b\[[0-9;]*m", "", res[0]).strip() if res else "TIMEOUT"


def node_net(mac, relay_port, bridge_port):
    return ["-netdev", "hubport,id=e0,hubid=0", "-device", "virtio-net-pci,netdev=e0,mac=%s" % mac,
            "-netdev", "socket,id=lan,listen=127.0.0.1:%d" % relay_port, "-netdev", "hubport,id=h1,hubid=0,netdev=lan",
            "-netdev", "socket,id=dtd,connect=127.0.0.1:%d" % bridge_port, "-netdev", "hubport,id=h2,hubid=0,netdev=dtd"]


def relay_net(mac, relay_port):
    return ["-netdev", "socket,id=lan,connect=127.0.0.1:%d" % relay_port, "-device", "virtio-net-pci,netdev=lan,mac=%s" % mac,
            "-netdev", "user,id=wan", "-device", "virtio-net-pci,netdev=wan"]


def reconfigure(node, commands):
    """Change the node's AREDN settings, run node-setup and reboot, as its web interface does."""
    out = node.sh(commands + "\n/usr/local/bin/node-setup >/tmp/ns.log 2>&1; echo setup=$?", 180)
    if "setup=0" not in out:
        raise RuntimeError("node-setup failed: " + out[-500:])
    node.buf = ""
    node.send("reboot\n")
    node.boot()


def relay_address(relay, mode):
    """Give the relay its LAN address: by DHCP from the node; the address it got."""
    out = relay.sh("uci set network.lan.proto=dhcp; uci -q delete network.lan.ipaddr; uci -q delete network.lan.netmask\n"
                   "uci commit network; /etc/init.d/network restart; /etc/init.d/firewall stop; /etc/init.d/dnsmasq stop\n"
                   "ifdown wan; ifdown wan6\n"
                   "for i in $(seq 30); do ip -4 -o addr show dev br-lan | grep -q '%s' && break; sleep 3; done\n"
                   "echo addr=$(ip -4 -o addr show dev br-lan | sed -n 's/.*inet \\([0-9.]*\\).*/\\1/p' | head -1)" % mode, 150)
    found = re.search(r"addr=(\d+\.\d+\.\d+\.\d+)", out)
    if not found:
        raise RuntimeError("relay got no address: " + out[-500:])
    return found.group(1)


def firewall_needs(node, behind):
    """What aredn_firewall says node's running firewall still lacks for a relay at `behind`."""
    text = node.sh("cat /etc/config/firewall")
    return aredn_firewall.needed(aredn_firewall.Firewall(text), [("udp", PORT), ("tcp", PORT)], behind, aredn_firewall.MESH_ZONES)


def probe(relay, ip):
    """`hams_net_probe check` from `relay`, retried while the mesh route appears."""
    return relay.sh("for i in 1 2 3 4 5 6; do /tmp/probe check %s %d %d && break; sleep 10; done" % (ip, PORT, PORT), 150)


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("aredn_image")
    ap.add_argument("host_image")
    ap.add_argument("probe")
    args = ap.parse_args()
    failures = []

    def check(name, ok, detail=""):
        print("%s %s %s" % ("PASS" if ok else "FAIL", name, detail.replace("\r\n", " | ")[-300:]), flush=True)
        if not ok:
            failures.append(name)

    served = tempfile.TemporaryDirectory()
    shutil.copy(args.probe, Path(served.name) / "probe")
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=served.name)
    web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=web.serve_forever, daemon=True).start()
    bridge = Vlan2Bridge()
    guests = []
    try:
        pa, pb = free_port(), free_port()
        node_a = Guest(args.aredn_image, node_net("52:54:00:0a:00:01", pa, bridge.port))
        guests.append(node_a)
        node_b = Guest(args.aredn_image, node_net("52:54:00:0b:00:02", pb, bridge.port))
        guests.append(node_b)
        time.sleep(2)
        relay_a = Guest(args.host_image, relay_net("52:54:00:0a:00:11", pa))
        guests.append(relay_a)
        relay_b = Guest(args.host_image, relay_net("52:54:00:0b:00:12", pb))
        guests.append(relay_b)
        for guest in guests:
            guest.boot()
        for relay in (relay_a, relay_b):
            out = relay.sh("for i in $(seq 20); do wget -q -O /tmp/probe http://10.0.2.2:%d/probe && break; sleep 3; done\n"
                           "chmod 755 /tmp/probe; ls -l /tmp/probe" % web.server_address[1], 120)
            check("relay has the probe", "/tmp/probe" in out and "No such" not in out, out)
        for node, call in ((node_a, "N0CALL-A"), (node_b, "N0CALL-B")):
            reconfigure(node, "/usr/local/bin/firstuse_setup %s labpass-%s" % (call, call))

        ip_a, ip_b = relay_address(relay_a, "inet 10\\."), relay_address(relay_b, "inet 10\\.")
        for relay in (relay_a, relay_b):
            relay.sh("/tmp/probe serve %d %d </dev/null >/tmp/serve.log 2>&1 &" % (PORT, PORT), 30)
        for name, relay, peer in (("B to A", relay_b, ip_a), ("A to B", relay_a, ip_b)):
            out = probe(relay, peer)
            check("default LAN mode, no rules added: %s (%s)" % (name, peer), "udp ok" in out and "http ok" in out, out)
        check("aredn_firewall on node A's running firewall (default mode) asks for nothing", firewall_needs(node_a, ip_a) == [])

        reconfigure(node_a, "uci -c /etc/config.mesh set setup.globals.dmz_mode=0; uci -c /etc/config.mesh commit setup")
        nat_a = relay_address(relay_a, "inet 172\\.")
        mesh_ip = node_a.sh("ip -4 -o addr | sed -n 's/.*inet \\(10\\.[0-9.]*\\)\\/.*/ip=\\1/p' | head -1")
        mesh_a = re.search(r"ip=(10\.[0-9.]+)", mesh_ip)
        if not mesh_a:
            raise RuntimeError("node A has no mesh address: " + mesh_ip)
        mesh_a = mesh_a.group(1)
        out = probe(relay_b, mesh_a)
        check("NAT mode, no port forward: both legs are refused (%s)" % mesh_a, "udp FAIL" in out and "http FAIL" in out, out)
        cmds = firewall_needs(node_a, nat_a)
        check("aredn_firewall asks for port forwards in NAT mode", cmds[-1:] == ["reboot"], " ; ".join(cmds))
        reconfigure(node_a, "\n".join(cmds[:-2]))  # reconfigure() runs node-setup and reboots
        relay_address(relay_a, "inet 172\\.")
        out = probe(relay_b, mesh_a)
        check("NAT mode with the two port forwards: B to A (%s)" % mesh_a, "udp ok" in out and "http ok" in out, out)
        out = probe(relay_a, ip_b)
        check("NAT mode: A's own traffic out to B needs no rule", "udp ok" in out and "http ok" in out, out)
    finally:
        for guest in reversed(guests):
            guest.close()
        bridge.close()
        web.shutdown()
        served.cleanup()
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
