# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-node-hosts: the resolver tests of design note section 10 that need a real dnsmasq (items 1 to 6 and the upstream-dnsmasq half of 8),
in an unprivileged `unshare -Urnm` namespace: stable order of 3 IPv4 and 3 IPv6 answers, band and hysteresis with a fake Babel route source
(one reload per real change), the tie class and the br-fast 128 case, owner channel over aggregate, a dead resolver, `localise-queries`,
the client's getaddrinfo order, and reverse DNS for every address. Item 7 and the AREDN-build half of item 8 run on the real AREDN image in test_hams_node_hosts_aredn.py. Needs unshare, dig, dnsmasq, zstd, cargo; a missing tool skips."""

import os
import platform
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from test_hams_node_hosts import SEARCH, build_binary  # noqa: E402

NS_SCRIPT = r"""
set -eu
ip link set lo up
W=$1; BIN=$2; CONF=$3
mkdir -p $W/store $W/out
echo "root:x:0:12345:t:/:/bin/false" > $W/passwd; echo "root:x:0:" > $W/group
# a private /etc (links to the host's) with our passwd, group and resolv.conf: a file bind mount on /etc/resolv.conf is silently detached
# when the host renames a new resolv.conf over it (tailscale does so often), and getaddrinfo then fails mid-run
mkdir $W/etc0; mount --rbind /etc $W/etc0; mount -t tmpfs none /etc
ln -s $W/etc0/* /etc/; rm -f /etc/passwd /etc/group /etc/resolv.conf
cp $W/passwd $W/group /etc/; echo "nameserver 10.9.0.1" > /etc/resolv.conf
# a LAN interface for localise-queries and for getaddrinfo's source choice
ip link add d0 type dummy; ip addr add 10.9.0.1/24 dev d0; ip -6 addr add 2001:db8:9::1/64 dev d0 nodad; ip link set d0 up
ip route add default dev d0; ip -6 route add default dev d0
z() { printf "$2" | zstd -q -19 -o $W/store/$1.zst; }
# 1, 2, 6: one name with three IPv4 and three IPv6 addresses
z K6BP~hosts '10.0.0.3 gw.k6bp.ham\n10.0.0.1 gw.k6bp.ham\n10.0.0.2 gw.k6bp.ham\n2001:db8::3 gw.k6bp.ham\n2001:db8::1 gw.k6bp.ham\n2001:db8::2 gw.k6bp.ham\n'
# 2: tie class and br-fast 128 (names are in the table; the routes below rank them)
z N1AB~hosts '10.0.1.1 tie.n1ab.ham\n10.0.1.2 tie.n1ab.ham\n10.0.1.3 tie.n1ab.ham\n10.0.1.4 tie.n1ab.ham\n'
# 5: a same-subnet address and a far one
z W6XX~hosts '10.9.0.7 lq.w6xx.ham\n10.77.0.7 lq.w6xx.ham\n'
# 3: owner K6BP follows its own channel; the aggregate still lists the name K6BP removed, and a name of an owner we do not follow
z hams.com~hosts '10.2.0.1 old.k6bp.ham\n10.2.0.9 x.k2zz.ham\n'
# wait until dnsmasq answers (version.bind is answered locally, the forwarder is dead), 10 s or more on a loaded machine: a fixed sleep lost the race and dig got "connection refused"
up() { for i in $(seq 100); do dig +tries=1 +time=1 @10.9.0.1 version.bind chaos txt >/dev/null 2>&1 && return 0; sleep 0.1; done; echo "dnsmasq did not answer" >&2; return 1; }
# dnsmasq as the init script configures it (addn-hosts directory, no-round-robin, local-ttl 60); the forwarder is dead (port 5999 closed)
dnsmasq -k --no-hosts --no-resolv --server=127.0.0.1#5999 --conf-file=$CONF --listen-address=10.9.0.1 --bind-interfaces --user=root --pid-file=$W/pid &
DPID=$!
up
q() { dig +short +tries=1 +time=2 @10.9.0.1 "$@" | tr '\n' ' '; echo; }
st() { dig +tries=1 +time=5 @10.9.0.1 "$@" | sed -n 's/.*status: \([A-Z]*\).*/\1/p'; }
RC="kill -HUP $DPID; echo r >> $W/reloads"
cat > $W/routes <<EOT
add route a prefix 10.0.0.2/32 installed yes metric 100 table 20 if eth0
add route b prefix 10.0.0.1/32 installed yes metric 300 table 20 if eth0
add route c prefix 10.0.0.3/32 installed yes metric 900 table 20 if eth0
add route d prefix 10.0.1.1/32 installed yes metric 300 table 20 if wlan0
add route e prefix 10.0.1.2/32 installed yes metric 300 table 20 if wg0
add route f prefix 10.0.1.3/32 installed yes metric 128 table 20 if br-fast
add route g prefix 10.0.1.4/32 installed yes metric 128 table 20 if eth0
EOT
$BIN run --store $W/store --out $W/out --mode babel --interval 1 --routes-cmd "cat $W/routes" --reload-cmd "$RC" &
HPID=$!
sleep 3
echo "ten_a: $(for i in 1 2 3 4 5 6 7 8 9 10; do q A gw.k6bp.ham; done | sort | uniq -c | tr -s ' ')"
echo "ten_aaaa: $(for i in 1 2 3 4 5 6 7 8 9 10; do q AAAA gw.k6bp.ham; done | sort | uniq -c | tr -s ' ')"
echo "tie: $(q A tie.n1ab.ham)"
echo "reloads_start: $(wc -l < $W/reloads)"
# 2: a change inside the band (100 to 110) changes nothing and signals nothing
sed -i 's/metric 100 table 20 if eth0/metric 110 table 20 if eth0/' $W/routes
sleep 3
echo "in_band: $(q A gw.k6bp.ham)"
echo "reloads_in_band: $(wc -l < $W/reloads)"
# across the band edge (110 to 700 passes .1 at 300): one rewrite, the new order
sed -i 's/metric 110 table 20 if eth0/metric 700 table 20 if eth0/' $W/routes
sleep 3
echo "across: $(q A gw.k6bp.ham)"
echo "reloads_across: $(wc -l < $W/reloads)"
kill $HPID
# 3: owner over aggregate, run once more now that all files are there
$BIN run --store $W/store --out $W/out --mode babel --once --routes-cmd "cat $W/routes" --reload-cmd "$RC"
sleep 1
echo "owner_removed: [$(q A old.k6bp.ham)] $(st A old.k6bp.ham)"
echo "aggregate_other: $(q A x.k2zz.ham)"
# 4: the forwarder is dead: the table still answers A and AAAA at once; an unknown .ham name is forwarded (D4 B) and gets no answer
echo "dead_a: $(q A gw.k6bp.ham)"
echo "dead_aaaa: $(q AAAA gw.k6bp.ham)"
echo "unknown_status: $(st A nothere.k6bp.ham)"
# 6 (before 5 changes dnsmasq): the client's own order for the same name
python3 - <<'EOT'
import socket
for fam, tag in ((socket.AF_INET, "gai_v4"), (socket.AF_INET6, "gai_v6")):
    print(tag + ":", " ".join(a[4][0] for a in socket.getaddrinfo("gw.k6bp.ham", None, fam, socket.SOCK_STREAM)))
EOT
# 8: reverse DNS of every address of the name
for a in 10.0.0.1 10.0.0.2 10.0.0.3 2001:db8::1 2001:db8::2 2001:db8::3; do echo "ptr $a: $(q -x $a)"; done
# 5: localise-queries, from the LAN interface
kill $DPID; wait $DPID || true
echo "plain_lq: $(dnsmasq -k --no-hosts --no-resolv --conf-file=$CONF --listen-address=10.9.0.1 --bind-interfaces --user=root --pid-file=$W/pid2 & up; q A lq.w6xx.ham; kill $!; wait $! || true)"
dnsmasq -k --no-hosts --no-resolv --localise-queries --conf-file=$CONF --listen-address=10.9.0.1 --bind-interfaces --user=root --pid-file=$W/pid3 &
LPID=$!
up
echo "localised: $(q A lq.w6xx.ham)"
kill $LPID
"""


@unittest.skipUnless(shutil.which("unshare") and shutil.which("dig") and shutil.which("dnsmasq", path=SEARCH) and shutil.which("zstd")
                     and shutil.which("cargo") and shutil.which("python3") and shutil.which("ip"),
                     "needs unshare, ip, dig, dnsmasq, zstd, python3 and cargo")
class ResolverTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        binary = build_binary()
        with tempfile.TemporaryDirectory() as w:
            w = pathlib.Path(w)
            conf = w / "dnsmasq.conf"
            conf.write_text("addn-hosts=%s\nno-round-robin\nlocal-ttl=60\n" % (w / "out"))
            script = w / "ns.sh"
            script.write_text(NS_SCRIPT)
            r = subprocess.run(["unshare", "-Urnm", "sh", str(script), str(w), str(binary), str(conf)],
                               env=dict(os.environ, PATH=SEARCH), capture_output=True, text=True, timeout=240)
        if r.returncode:
            raise RuntimeError("namespace run failed: %s\n%s" % (r.stderr, r.stdout))
        cls.out = {}
        for line in r.stdout.splitlines():
            k, _, v = line.partition(": ")
            cls.out[k.strip()] = v.strip()

    def test_all_addresses_in_a_stable_ranked_order_ten_times(self):
        self.assertEqual(self.out["ten_a"], "10 10.0.0.2 10.0.0.1 10.0.0.3")
        self.assertEqual(self.out["ten_aaaa"], "10 2001:db8::1 2001:db8::2 2001:db8::3")  # no IPv6 route: canonical order

    def test_tie_class_and_the_br_fast_128_case(self):
        # both 128: LAN (.4) before RF (.3); both 300: tunnel (.2) before RF (.1); 128 is a lower band than 300
        self.assertEqual(self.out["tie"], "10.0.1.4 10.0.1.3 10.0.1.2 10.0.1.1")

    def test_a_change_inside_a_band_does_nothing_and_one_across_the_edge_is_one_reload(self):
        self.assertEqual(self.out["reloads_start"], "1")
        self.assertEqual(self.out["in_band"], "10.0.0.2 10.0.0.1 10.0.0.3")
        self.assertEqual(self.out["reloads_in_band"], "1")
        self.assertEqual(self.out["across"], "10.0.0.1 10.0.0.2 10.0.0.3")
        self.assertEqual(self.out["reloads_across"], "2")

    def test_owner_channel_beats_the_aggregate_and_a_removed_name_stays_removed(self):
        self.assertNotIn("10.2.0.1", self.out["owner_removed"])  # forwarded to the dead resolver, never answered from the stale aggregate
        self.assertEqual(self.out["aggregate_other"], "10.2.0.9")

    def test_resolver_dead_the_table_still_answers_and_unknown_names_fail(self):
        self.assertEqual(self.out["dead_a"], "10.0.0.1 10.0.0.2 10.0.0.3")
        self.assertEqual(self.out["dead_aaaa"], "2001:db8::1 2001:db8::2 2001:db8::3")
        # recorded with dnsmasq 2.94: with every forwarder dead it stays silent (no SERVFAIL), the client times out and falls back
        self.assertEqual(self.out["unknown_status"], "")

    def test_localise_queries_returns_only_the_lan_address(self):
        self.assertEqual(self.out["plain_lq"], "10.9.0.7 10.77.0.7")
        self.assertEqual(self.out["localised"], "10.9.0.7")

    def test_client_order_is_recorded(self):
        # the shipped order is the ranked one; what glibc's getaddrinfo (RFC 6724) does to it is the recorded fact
        self.assertEqual(sorted(self.out["gai_v4"].split()), ["10.0.0.1", "10.0.0.2", "10.0.0.3"])
        self.assertEqual(sorted(self.out["gai_v6"].split()), ["2001:db8::1", "2001:db8::2", "2001:db8::3"])
        # recorded with glibc 2.41: its sort undoes our IPv4 ranking here (rule 10 keeps the order among equal prefixes, but the
        # destinations compare by longest common prefix with the source); IPv6 comes out as served
        if platform.libc_ver()[1] == "2.41":
            self.assertEqual(self.out["gai_v4"], "10.0.0.1 10.0.0.2 10.0.0.3")
            self.assertEqual(self.out["gai_v6"], "2001:db8::1 2001:db8::2 2001:db8::3")

    def test_reverse_dns_of_every_address(self):
        for a in ("10.0.0.1", "10.0.0.2", "10.0.0.3", "2001:db8::1", "2001:db8::2", "2001:db8::3"):
            self.assertEqual(self.out["ptr " + a], "gw.k6bp.ham.", a)


if __name__ == "__main__":
    unittest.main()
