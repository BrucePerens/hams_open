# SPDX-License-Identifier: GPL-2.0-or-later
"""Namespace harness for the shipped hams-node scripts against a test route server (no real prefix, no outside network).

One run builds two network namespaces joined by a veth inside `unshare -Urnm` (the node, and a stand-in for the hams.com route
server and its resolvers; 2001:db8::/32 is the documentation prefix standing in for the real /40). In it:
  * BIRD: the file `hams-node-bird render` writes meets a route-server BIRD. The session is Established, the node's /60 reaches the
    server, a hostile node (export all, other members' /60, a /48 outside the /40) is filtered by the server's import filter, and
    the node imports only other members' /60../64 inside the /40 (not its own, not a /48, not a /56).
  * Firewall: the zones `hams-node-fw render` writes are translated rule for rule into an nft ruleset (the OpenWrt firewall4 meaning of
    zone input DROP and an ACCEPT rule with proto and dest_port) and enforced in the node namespace: a connection from the ham side
    to a port that is not open is refused, an open port answers, opening a port in uci opens it, an encrypted-service port is not
    opened toward RF.
  * dnsmasq: a real dnsmasq with the file `hams-node-dns render` writes sends .ham and the /40 reverse zone to the ham resolver and
    public names only to the node's normal upstream.
Router advertisements and DHCPv6 are odhcpd's (`hams-node-lan`, unit-tested with a stand-in uci); odhcpd is not on the dev box, so the
harness does not run them.
Needs bird, dnsmasq, nft, dig and `unshare -Urnm`; each part is skipped (named) when its program is missing.
"""

import ipaddress
import json
import os
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SBIN = HERE.parent / "files" / "usr" / "sbin"
sys.path.insert(0, str(HERE))
import test_hams_node_bird as bird_tests  # noqa: E402
BIRD_BASE = bird_tests.BASE

SEARCH = os.environ["PATH"] + ":/usr/sbin:/sbin"


def tool(name):
    return shutil.which(name, path=SEARCH)


BIRD, BIRDC, NFT, DNSMASQ = tool("bird"), tool("birdc"), tool("nft"), tool("dnsmasq")
NEEDED = ("unshare", "nsenter", "dig", "ip")
NODE = "2001:db8:ab00:10::1"  # the node's tunnel address (a /128 inside its /60)
RS = "2001:db8:ab00::1"
RS_DNS = "2001:db8:ab00::53"
OTHER60 = "2001:db8:ab00:20::/60"
UCI = ('#!/bin/sh\n[ "$2" = get ] && k=$3 || k=$2\n[ "$1" = -q ] && [ "$2" = show ] && exit 0\n'
       'grep "^$k=" "$FAKE/uci" | head -n 1 | cut -d= -f2-\n')
# what a route server's import filter and a hostile node's extra routes look like; the server also announces routes for the node to filter
HOSTILE = """protocol static hostile {
    ipv6;
    route 2001:db8:ab00:20::/60 unreachable;
    route 2001:db8:ffff::/48 unreachable;
}
"""
RS_ANNOUNCES = """protocol static others {
    ipv6;
    route 2001:db8:ab00:20::/60 unreachable;
    route 2001:db8:ab00:21::/64 unreachable;
    route 2001:db8:ab00:10::/60 unreachable;
    route 2001:db8:ab00:100::/56 unreachable;
    route 2001:db8:ffff::/48 unreachable;
}
"""
DNS_STUB = r'''
import socket, struct, sys
addr, answer, log = sys.argv[1:4]
s = socket.socket(socket.AF_INET6 if ":" in addr else socket.AF_INET, socket.SOCK_DGRAM)
s.bind((addr, 53))
while True:
    q, peer = s.recvfrom(512)
    i, labels = 12, []
    while q[i]:
        labels.append(q[i + 1:i + 1 + q[i]].decode()); i += 1 + q[i]
    qtype = struct.unpack("!H", q[i + 1:i + 3])[0]
    open(log, "a").write(".".join(labels) + "\n")
    head = q[:2] + (b"\x81\x80" if True else b"") + q[4:6]
    body = q[12:i + 5]
    if qtype == 28:
        r = head + b"\x00\x01\x00\x00\x00\x00" + body + b"\xc0\x0c\x00\x1c\x00\x01\x00\x00\x00\x3c\x00\x10" + socket.inet_pton(socket.AF_INET6, answer)
    else:
        r = head + b"\x00\x00\x00\x00\x00\x00" + body
    s.sendto(r, peer)
'''


def sh(cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, **kw)


def uci_env(work, name, values):
    (work / name).mkdir()
    (work / name / "bin").mkdir()
    (work / name / "bin" / "uci").write_text(UCI)
    (work / name / "bin" / "uci").chmod(0o755)
    (work / name / "uci").write_text("".join("%s=%s\n" % kv for kv in values.items()))
    return dict(os.environ, PATH="%s:%s" % (work / name / "bin", os.environ["PATH"]), FAKE=str(work / name))


def render(script, work, name, values, out=None):
    env = uci_env(work, name, values)
    cmd = ["sh", str(SBIN / script), "render"] + ([str(out)] if out else [])
    return sh(cmd, env=env)


def nft_ruleset(batch):
    """The rendered `uci batch` as nft: each zone's interfaces jump to a chain of its ACCEPT rules ending in the zone's input policy."""
    secs = {}
    for line in batch.splitlines():
        head, _, val = line.partition("=")
        words = head.split()
        if words[0] == "set" and "." in words[1][len("firewall."):]:
            sec, opt = words[1][len("firewall."):].split(".", 1)
            secs.setdefault(sec, {})[opt] = val
        elif words[0] == "set":
            secs.setdefault(words[1][len("firewall."):], {})["_type"] = val
        elif words[0] == "add_list":
            sec, opt = words[1][len("firewall."):].split(".", 1)
            secs.setdefault(sec, {}).setdefault(opt, []).append(val)
    zones = {s["name"]: s for s in secs.values() if s.get("_type") == "zone"}
    out = ["table inet hamstest {", " chain input {", "  type filter hook input priority 0; policy accept;",
           "  ct state established,related accept", "  icmpv6 type { nd-neighbor-solicit, nd-neighbor-advert } accept"]
    for z, s in zones.items():
        out.append("  iifname { %s } jump z_%s" % (", ".join('"%s"' % n for n in s["network"]), z))
    out.append(" }")
    for z, s in zones.items():
        out.append(" chain z_%s {" % z)
        for r in secs.values():
            if r.get("_type") == "rule" and r.get("src") == z and "dest" not in r and r.get("target") == "ACCEPT":
                if r.get("proto") in ("tcp", "udp"):
                    out.append("  meta l4proto %s %s dport %s accept" % (r["proto"], r["proto"], r["dest_port"]))
                elif r.get("proto") == "ah":
                    out.append("  meta l4proto ah accept")
        out.append("  %s" % ("drop" if s["input"] == "DROP" else "accept"))
        out.append(" }")
    out.append("}")
    return "\n".join(out) + "\n"


def inner(work):
    """Runs inside `unshare -Urnm`: the node namespace. Prints the results as JSON on the last line."""
    work = pathlib.Path(work)
    res = {}
    ns = subprocess.Popen(["unshare", "-n", "sleep", "120"])
    time.sleep(1)
    P = str(ns.pid)

    def rsns(*a, **k):
        return sh(["nsenter", "-t", P, "-n"] + list(a), **k)

    sh(["ip", "link", "add", "vn", "type", "veth", "peer", "name", "vr"])
    sh(["ip", "link", "set", "vr", "netns", P])
    sh(["ip", "link", "set", "lo", "up"])
    sh(["ip", "link", "set", "vn", "up"])
    sh(["ip", "-6", "addr", "add", NODE + "/128", "dev", "vn", "nodad"])
    sh(["ip", "-6", "route", "add", "2001:db8:ab00::/40", "dev", "vn"])
    rsns("ip", "link", "set", "lo", "up")
    rsns("ip", "link", "set", "vr", "up")
    for a in ("%s/40" % RS, RS_DNS + "/128"):
        rsns("ip", "-6", "addr", "add", a, "dev", "vr", "nodad")
    rsns("ip", "-6", "route", "add", NODE + "/128", "dev", "vr")
    procs = []

    def bg(cmd, ns=False, **kw):
        procs.append(subprocess.Popen((["nsenter", "-t", P, "-n"] if ns else []) + cmd, **kw))

    def bird_state(conf, ctl, ns, name):
        """Starts a BIRD on conf; returns its `birdc` runner."""
        def cmd(a):
            return [BIRDC, "-s", str(work / ctl)] + list(a)

        bg(["timeout", "60", BIRD, "-f", "-c", str(work / conf), "-s", str(work / ctl)], ns=ns, stderr=open(work / (ctl + ".log"), "w"))
        return lambda *a: (rsns(*cmd(a)) if ns else sh(cmd(a))).stdout

    # ---- BIRD: the shipped node file against a route server, then a hostile node's file against the same server
    rs_conf = bird_tests.BirdTests.RS_CONF + RS_ANNOUNCES
    (work / "rs.conf").write_text(rs_conf)
    rs = bird_state("rs.conf", "rs.ctl", True, "rs")
    node = bird_state("node.conf", "n.ctl", False, "node")
    for _ in range(40):
        if "Established" in node("show", "protocols", "hams_rs1"):
            break
        time.sleep(1)
    time.sleep(2)
    res["node_session"] = node("show", "protocols", "hams_rs1")
    res["node_routes"] = node("show", "route")
    res["rs_routes"] = rs("show", "route", "protocol", "m1")
    res["rs_all"] = rs("show", "route", "all", "2001:db8:ab00:10::/60")
    res["kernel_routes"] = sh(["ip", "-6", "route", "show"]).stdout
    # a node that exports everything it has (not the shipped file): the server's import filter alone must hold
    own = "route 2001:db8:ab00:10::/60 unreachable;"
    extra = own + "\n    route 2001:db8:ab00:20::/60 unreachable;\n    route 2001:db8:ffff::/48 unreachable;"
    hostile = (work / "node.conf").read_text().replace("export filter hams_out;", "export all;").replace(own, extra)
    assert "export all;" in hostile
    procs[1].terminate()
    procs[1].wait()
    (work / "hostile.conf").write_text(hostile)
    h = bird_state("hostile.conf", "h.ctl", False, "hostile")
    for _ in range(40):
        if "Established" in h("show", "protocols", "hams_rs1"):
            break
        time.sleep(1)
    time.sleep(2)
    res["hostile_session"] = h("show", "protocols", "hams_rs1")
    res["hostile_rs_routes"] = rs("show", "route", "protocol", "m1")
    res["hostile_exports"] = h("show", "route", "export", "hams_rs1")
    procs[2].terminate()

    # ---- firewall: the rendered zones, enforced; connection attempts from the ham side (the route-server namespace)
    def attempt(port, proto="tcp"):
        r = rsns("python3", "-c", "import socket,sys\ns=socket.socket(socket.AF_INET6)\ns.settimeout(2)\n"
                 "try:\n s.connect(('%s',%d))\nexcept ConnectionRefusedError:\n print('refused')\nexcept socket.timeout:\n print('timeout')\nelse:\n print('open')\n" % (NODE, port))
        return r.stdout.strip()

    listeners = []
    for port in (5710, 8080, 9999):
        ls = socket.socket(socket.AF_INET6)
        ls.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        ls.bind(("::", port))
        ls.listen(8)
        listeners.append(ls)
        threading.Thread(target=lambda s=ls: [s.accept() for _ in iter(int, 1)], daemon=True).start()
    fw = {"hams_node.main.prefix60": "2001:db8:ab00:10::/60", "hams_node_fw.main.iface": "vn", "hams_node_fw.main.open": "tcp:5710"}
    r = render("hams-node-fw", work, "fw1", fw)
    res["fw_render_rc"] = r.returncode
    (work / "fw1.nft").write_text(nft_ruleset(r.stdout))
    sh([NFT, "-f", str(work / "fw1.nft")])
    res["fw_open_port"] = attempt(5710)
    res["fw_closed_port"] = attempt(8080)
    res["fw_closed_port2"] = attempt(9999)
    r = render("hams-node-fw", work, "fw2", dict(fw, **{"hams_node_fw.main.open": "tcp:5710 tcp:8080"}))
    sh([NFT, "delete", "table", "inet", "hamstest"])
    (work / "fw2.nft").write_text(nft_ruleset(r.stdout))
    sh([NFT, "-f", str(work / "fw2.nft")])
    res["fw_opened_in_uci"] = attempt(8080)
    res["fw_still_closed"] = attempt(9999)
    r = render("hams-node-fw", work, "fw3", dict(fw, **{"hams_node_fw.main.open": "tcp:5710 tcp:22", "hams_node_fw.main.rf_iface": "vr0"}))
    res["fw_rf_ssh"] = {"stderr": r.stderr, "batch": r.stdout}
    sh([NFT, "delete", "table", "inet", "hamstest"])
    res["fw_removed_all_open"] = attempt(9999)

    # ---- dnsmasq: .ham and the /40 reverse zone to the ham resolver, public names to the node's upstream only
    # dnsmasq drops to its user's group with setgroups(), which a rootless user namespace denies; a passwd entry whose group does not
    # exist (bind-mounted over /etc inside this private mount namespace only) makes it skip that step. Nothing else about dnsmasq changes.
    (work / "passwd").write_text("root:x:0:12345:harness:/:/bin/false\n")
    (work / "group").write_text("root:x:0:\n")
    for f in ("passwd", "group"):
        mnt = sh(["mount", "--bind", str(work / f), "/etc/" + f])
        assert mnt.returncode == 0, mnt.stderr
    sh(["ip", "-6", "addr", "add", "2001:db8:5::1/128", "dev", "lo", "nodad"])
    (work / "stub.py").write_text(DNS_STUB)
    bg(["python3", str(work / "stub.py"), RS_DNS, "2001:db8:ab00:77::1", str(work / "ham_dns.log")], ns=True)
    bg(["python3", str(work / "stub.py"), "2001:db8:5::1", "2001:db8:5::99", str(work / "public_dns.log")])
    time.sleep(1)
    r = render("hams-node-dns", work, "dns", {"hams_node_dns.main.enabled": "1", "hams_node_dns.main.prefix": "2001:db8:ab00::/40",
                                              "hams_node_dns.main.resolver": RS_DNS}, out=work / "dns" / "ham.conf")
    res["dns_render_rc"] = r.returncode
    bg(["timeout", "30", DNSMASQ, "-k", "--no-resolv", "--no-hosts", "--conf-file=%s" % (work / "dns" / "ham.conf"), "--server=2001:db8:5::1",
        "--port=5354", "--listen-address=::1", "--bind-interfaces", "--user=root", "--log-facility=-", "--pid-file=" + str(work / "dnsmasq.pid")], stderr=open(work / "dnsmasq.log", "w"))
    time.sleep(2)

    def dig(name):
        return sh(["dig", "+short", "+time=3", "+tries=1", "-p", "5354", "@::1", "AAAA", name]).stdout.strip()

    res["dns_ham"] = dig("host.ham")
    res["dns_reverse"] = dig(ipaddress.ip_address("2001:db8:ab00:99::7").reverse_pointer)
    res["dns_public"] = dig("example.com")
    res["ham_log"] = (work / "ham_dns.log").read_text().split() if (work / "ham_dns.log").exists() else []
    res["public_log"] = (work / "public_dns.log").read_text().split() if (work / "public_dns.log").exists() else []
    for p in procs:
        p.terminate()
    ns.terminate()
    print("RESULT " + json.dumps(res))


@unittest.skipUnless(all(shutil.which(p) for p in NEEDED) and BIRD and BIRDC and NFT and DNSMASQ,
                     "needs bird, dnsmasq, nft, dig, ip, unshare, nsenter")
class NetnsHarness(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if sh(["unshare", "-Urn", "true"]).returncode:
            raise unittest.SkipTest("unshare -Urn is not allowed here")
        tmp = tempfile.mkdtemp(prefix="hams-node-harness-")
        cls.addClassCleanup(shutil.rmtree, tmp, True) if not os.environ.get("KEEP") else print(tmp)
        work = pathlib.Path(tmp)
        env = uci_env(work, "bird", {"hams_node_bird.main." + k: v for k, v in dict(BIRD_BASE, server=RS, secret_file=str(work / "secret"), rf_secret_dir=str(work)).items()})
        (work / "secret").write_text("x\n")
        done = sh(["sh", str(SBIN / "hams-node-bird"), "render", str(work / "node.conf")], env=env)
        assert done.returncode == 0, done.stderr
        done = sh(["unshare", "-Urnm", sys.executable, "-I", str(pathlib.Path(__file__).resolve()), "--inner", str(work)], timeout=300)
        lines = [line for line in done.stdout.splitlines() if line.startswith("RESULT ")]
        cls.out = done.stdout + done.stderr
        assert lines, cls.out
        cls.r = json.loads(lines[-1][7:])

    def test_bird_session_is_established_and_the_node_prefix_reaches_the_server(self):
        self.assertIn("Established", self.r["node_session"], self.out)
        self.assertIn("2001:db8:ab00:10::/60", self.r["rs_routes"])
        self.assertIn("2001:db8:ab00:10::/60", self.r["node_routes"])

    def test_bird_node_imports_only_other_members_inside_its_filter(self):
        kernel = self.r["kernel_routes"]
        self.assertIn("2001:db8:ab00:20::/60", kernel)
        self.assertIn("2001:db8:ab00:21::/64", kernel)
        self.assertNotIn("2001:db8:ab00:100::/56", kernel)  # too short
        self.assertNotIn("2001:db8:ffff::/48", kernel)  # outside the /40
        self.assertNotIn("2001:db8:ab00:10::/60 via", kernel)  # its own prefix never comes back from the server

    def test_bird_server_filters_a_node_that_announces_what_it_must_not(self):
        self.assertIn("Established", self.r["hostile_session"], self.out)
        sent = self.r["hostile_exports"]  # control: the hostile node does send the routes the server must refuse
        self.assertIn("2001:db8:ab00:20::/60", sent)
        self.assertIn("2001:db8:ffff::/48", sent)
        learned = self.r["hostile_rs_routes"]
        self.assertIn("2001:db8:ab00:10::/60", learned)
        self.assertNotIn("2001:db8:ab00:20::/60", learned)  # another member's /60 from this node
        self.assertNotIn("2001:db8:ffff::/48", learned)

    def test_firewall_drops_inbound_from_the_ham_side_except_open_ports(self):
        self.assertEqual(self.r["fw_render_rc"], 0)
        self.assertEqual(self.r["fw_open_port"], "open")
        self.assertEqual(self.r["fw_closed_port"], "timeout", "a dropped port gives no answer, not a refusal")
        self.assertEqual(self.r["fw_closed_port2"], "timeout")

    def test_firewall_opens_a_port_listed_in_uci_and_only_that_port(self):
        self.assertEqual(self.r["fw_opened_in_uci"], "open")
        self.assertEqual(self.r["fw_still_closed"], "timeout")
        self.assertEqual(self.r["fw_removed_all_open"], "open", "control: with no ruleset the same port answers")

    def test_firewall_does_not_open_an_encrypted_service_port_toward_rf(self):
        self.assertIn("not opened toward RF", self.r["fw_rf_ssh"]["stderr"])
        self.assertNotIn("set firewall.hams_rf_in_tcp_22", self.r["fw_rf_ssh"]["batch"])

    def test_dnsmasq_sends_ham_and_the_reverse_zone_to_the_ham_resolver_only(self):
        self.assertEqual(self.r["dns_render_rc"], 0)
        self.assertEqual(self.r["dns_ham"], "2001:db8:ab00:77::1")
        self.assertEqual(self.r["dns_reverse"], "2001:db8:ab00:77::1")
        self.assertIn("host.ham", self.r["ham_log"])
        self.assertEqual(self.r["dns_public"], "2001:db8:5::99")
        self.assertNotIn("example.com", self.r["ham_log"], "a public name must not reach the ham resolver")
        self.assertNotIn("host.ham", self.r["public_log"], "a .ham name must not reach the public upstream")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--inner":
        inner(sys.argv[2])
    else:
        unittest.main()
