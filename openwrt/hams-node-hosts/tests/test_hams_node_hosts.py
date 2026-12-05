# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-node-hosts: the init script with stand-in tools, and a real dnsmasq reading the file hams_node_hosts renders
(all addresses of a name answered, in the ranked order, every time; one reload per real change). The dnsmasq part needs dnsmasq, dig
and `unshare -Urnm`, and builds the binary with cargo; a missing tool skips it."""

import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
INITD = HERE.parent / "files" / "etc" / "init.d" / "hams-node-hosts"
CRATE = HERE.parents[2] / "daemons" / "hams_net_bcast"
SEARCH = os.environ["PATH"] + ":/usr/sbin:/sbin"
HARNESS = """
procd_open_instance() { echo procd_open_instance >> "$FAKE/log"; }
procd_close_instance() { echo procd_close_instance >> "$FAKE/log"; }
procd_set_param() { echo "procd_set_param $*" >> "$FAKE/log"; }
procd_add_reload_trigger() { :; }
. "$SCRIPT"
"$@"
"""


class InitTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        (self.root / "bin").mkdir()
        self.tool("uci", 'case "$3" in dhcp.@dnsmasq[0]) echo dnsmasq;; dhcp.@dnsmasq[0].confdir) echo %s;; '
                  'hams_node_hosts.main.enabled) echo 1;; hams_node_hosts.main.out) echo %s;; hams_node_hosts.main.store) echo %s;; esac\nexit 0\n'
                  % (self.root / "conf.d", self.root / "run", self.root / "store"))

    def tool(self, name, body):
        p = self.root / "bin" / name
        p.write_text("#!/bin/sh\n" + body)
        p.chmod(0o755)

    def run_fn(self, fn, **env):
        env = dict(os.environ, PATH="%s:%s" % (self.root / "bin", os.environ["PATH"]), FAKE=str(self.root), SCRIPT=str(INITD),
                   HAMS_NODE_INITD=str(self.root / "bin"), HAMS_NODE_HOSTS_CONF=str(self.root / "conf.d" / "hams-hosts.conf"),
                   HAMS_NODE_HOSTS_BIN="/usr/sbin/hams_node_hosts", HAMS_NODE_BABEL_SOCK=str(self.root / "no.sock"), **env)
        (self.root / "log").unlink(missing_ok=True)
        r = subprocess.run(["sh", "-c", HARNESS, "sh", fn], env=env, capture_output=True, text=True)
        log = self.root / "log"
        return r, log.read_text().splitlines() if log.exists() else []

    def test_start_writes_the_three_lines_tests_them_restarts_dnsmasq_once_and_runs_the_renderer(self):
        self.tool("dnsmasq", 'echo "dnsmasq $*" >> "$FAKE/log"\n')
        r, log = self.run_fn("start_service")
        self.assertEqual(r.returncode, 0, r.stderr)
        conf = (self.root / "conf.d" / "hams-hosts.conf").read_text().splitlines()
        self.assertEqual(conf, ["addn-hosts=%s" % (self.root / "run"), "no-round-robin", "local-ttl=60"])
        self.assertEqual(log[0], "dnsmasq --test -C %s" % (self.root / "conf.d" / "hams-hosts.conf"))
        self.assertEqual(log.count("dnsmasq restart"), 1)
        self.assertIn("procd_set_param command /usr/sbin/hams_node_hosts run --store %s --out %s --mode kernel"
                      % (self.root / "store", self.root / "run"), log)

    def test_babel_socket_selects_babel_mode(self):
        self.tool("dnsmasq", "exit 0\n")
        sock = self.root / "no.sock"
        import socket
        s = socket.socket(socket.AF_UNIX)
        s.bind(str(sock))
        self.addCleanup(s.close)
        _, log = self.run_fn("start_service")
        self.assertTrue(any(l.endswith("--mode babel") for l in log), log)

    def test_dnsmasq_rejecting_the_lines_stops_start_and_leaves_no_file(self):
        self.tool("dnsmasq", "exit 1\n")
        r, log = self.run_fn("start_service")
        self.assertNotEqual(r.returncode, 0)
        self.assertFalse((self.root / "conf.d" / "hams-hosts.conf").exists())
        self.assertFalse(any(l.startswith("procd_set_param command") for l in log))

    def test_stop_removes_the_lines(self):
        self.tool("dnsmasq", "exit 0\n")
        self.run_fn("start_service")
        self.run_fn("stop_service")
        self.assertFalse((self.root / "conf.d" / "hams-hosts.conf").exists())


def build_binary():
    r = subprocess.run(["nice", "-n", "15", "cargo", "build", "--bin", "hams_node_hosts", "--message-format=short"], cwd=CRATE,
                       capture_output=True, text=True, env=dict(os.environ, CARGO_BUILD_JOBS="6"))
    if r.returncode:
        raise RuntimeError(r.stderr)
    out = subprocess.run(["cargo", "metadata", "--no-deps", "--format-version=1"], cwd=CRATE, capture_output=True, text=True)
    import json
    return pathlib.Path(json.loads(out.stdout)["target_directory"]) / "debug" / "hams_node_hosts"


NS_SCRIPT = r"""
set -eu
ip link set lo up
W=$1; BIN=$2; CONF=$3
mkdir -p $W/store $W/out
# dnsmasq drops its group with setgroups(), which a rootless user namespace denies: a passwd entry with a group that does not exist,
# bind-mounted over /etc in this private mount namespace only, makes it skip that step (as in hams-node's netns harness)
echo "root:x:0:12345:t:/:/bin/false" > $W/passwd; echo "root:x:0:" > $W/group
mount --bind $W/passwd /etc/passwd; mount --bind $W/group /etc/group
# the channel: one name, three IPv4 and three IPv6 addresses (the store file is made by the binary's own test helper: plain zstd)
printf '10.0.0.3 gw.k6bp.ham\n10.0.0.1 gw.k6bp.ham\n10.0.0.2 gw.k6bp.ham\n2001:db8::3 gw.k6bp.ham\n2001:db8::1 gw.k6bp.ham\n2001:db8::2 gw.k6bp.ham\n' | zstd -q -19 -o $W/store/K6BP~hosts.zst
dnsmasq -k --no-hosts --no-resolv --conf-file=$CONF --port=5353 --listen-address=127.0.0.1 --bind-interfaces --user=root --pid-file=$W/pid &
DPID=$!
sleep 1
q() { dig +short +tries=1 +time=2 @127.0.0.1 -p 5353 "$@" | tr '\n' ' '; echo; }
# Babel stub: .2 is nearest, then .1, then .3
cat > $W/routes <<EOT
add route a prefix 10.0.0.2/32 installed yes metric 100 table 20 if eth0
add route b prefix 10.0.0.1/32 installed yes metric 300 table 20 if eth0
add route c prefix 10.0.0.3/32 installed yes metric 900 table 20 if eth0
EOT
$BIN run --store $W/store --out $W/out --mode babel --once --routes-cmd "cat $W/routes" --reload-cmd "kill -HUP $DPID; echo r >> $W/reloads"
sleep 1
for i in 1 2 3 4 5 6 7 8 9 10; do q A gw.k6bp.ham; done | sort | uniq -c
q AAAA gw.k6bp.ham
q -x 10.0.0.2
$BIN run --store $W/store --out $W/out --mode babel --once --routes-cmd "cat $W/routes" --reload-cmd "kill -HUP $DPID; echo r >> $W/reloads"
wc -l < $W/reloads
kill $DPID
"""


@unittest.skipUnless(shutil.which("unshare") and shutil.which("dig") and shutil.which("dnsmasq", path=SEARCH) and shutil.which("zstd")
                     and shutil.which("cargo"), "needs unshare, dig, dnsmasq, zstd and cargo")
class DnsmasqTests(unittest.TestCase):
    def test_real_dnsmasq_answers_every_address_in_ranked_order_every_time(self):
        binary = build_binary()
        with tempfile.TemporaryDirectory() as w:
            w = pathlib.Path(w)
            conf = w / "dnsmasq.conf"
            conf.write_text("addn-hosts=%s\nno-round-robin\nlocal-ttl=60\n" % (w / "out"))
            script = w / "ns.sh"
            script.write_text(NS_SCRIPT)
            r = subprocess.run(["unshare", "-Urnm", "sh", str(script), str(w), str(binary), str(conf)],
                               env=dict(os.environ, PATH=SEARCH), capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = r.stdout.strip().splitlines()
        self.assertEqual(lines[0].strip(), "10 10.0.0.2 10.0.0.1 10.0.0.3")  # ten identical answers, ranked
        self.assertEqual(lines[1].strip().split(), ["2001:db8::1", "2001:db8::2", "2001:db8::3"])  # no IPv6 route: canonical order
        self.assertEqual(lines[2].strip(), "gw.k6bp.ham.")
        self.assertEqual(lines[3].strip(), "1")  # second pass: file unchanged, no second reload


if __name__ == "__main__":
    unittest.main()
