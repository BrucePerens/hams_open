# SPDX-License-Identifier: AGPL-3.0-or-later
"""node_limits: table synthesis, DNS probe against a fake dnsmasq, record parsing and the limit calculation."""

import importlib.util
import json
import pathlib
import socket
import tempfile
import threading
import unittest

_spec = importlib.util.spec_from_file_location("node_limits", pathlib.Path(__file__).resolve().parent.parent / "tools" / "node_limits.py")
nl = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(nl)


class FakeDnsmasq:
    """A UDP server that knows the names of the hosts text it was last 'reloaded' with."""

    def __init__(self):
        self.names = set()
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", 0))  # burn-ignore-self-hosted-server
        self.sock.settimeout(0.05)
        self.stop = False
        self.t = threading.Thread(target=self.run, daemon=True)
        self.t.start()

    @property
    def addr(self):
        return self.sock.getsockname()

    def load(self, text):
        self.names = {ln.split()[1] for ln in text.splitlines()}

    def run(self):
        while not self.stop:
            try:
                data, peer = self.sock.recvfrom(512)
            except OSError:
                continue
            labels, i = [], 12
            while data[i]:
                labels.append(data[i + 1:i + 1 + data[i]].decode())
                i += data[i] + 1
            hit = ".".join(labels) in self.names
            q = data[12:i + 5]
            reply = data[:2] + (b"\x81\x80" if hit else b"\x81\x83") + b"\0\1" + (b"\0\1" if hit else b"\0\0") + b"\0\0\0\0" + q
            if hit:
                reply += b"\xc0\x0c\0\1\0\1\0\0\0\x3c\0\4\x0a\0\0\1"
            self.sock.sendto(reply, peer)

    def close(self):
        self.stop = True
        self.t.join()
        self.sock.close()


class NodeLimits(unittest.TestCase):
    def test_table_is_canonical_sorted_and_sized(self):
        t = nl.canonical_table(1000)
        lines = t.splitlines()
        self.assertEqual(lines, sorted(lines))
        names = {ln.split()[1] for ln in lines}
        self.assertEqual(len(names), 1000)
        self.assertTrue(1500 < len(lines) < 1900)  # note section 8: 1,701 lines for 1,000 names
        self.assertEqual(t, nl.canonical_table(1000))

    def test_probe_sees_the_reload(self):
        d = FakeDnsmasq()
        try:
            held = {}
            ticks = iter(range(0, 1000))
            r, rss = nl.measure_size(
                50, lambda text: held.update(text=text), lambda: d.load(held["text"]),
                lambda name: nl.answers(d.addr, name), lambda: 1234, clock=lambda: next(ticks) * 0.25)
            self.assertEqual(rss, 1234)
            self.assertGreater(r, 0)
            self.assertFalse(nl.answers(d.addr, "nobody.zz.ham"))
        finally:
            d.close()

    def test_timeout_is_none(self):
        ticks = iter(range(0, 10000))
        r, _ = nl.measure_size(5, lambda t: None, lambda: None, lambda n: False, lambda: 1,
                               clock=lambda: next(ticks) * 10.0, limit_s=60.0)
        self.assertIsNone(r)

    def test_hostsdir_update_is_timed_and_the_probe_file_removed(self):
        d = FakeDnsmasq()
        try:
            with tempfile.TemporaryDirectory() as tmp:
                def ask(name):  # stands in for inotify: load whatever non-dot files are there
                    for p in pathlib.Path(tmp).iterdir():
                        if not p.name.startswith("."):
                            d.load(p.read_text())
                    return nl.answers(d.addr, name)

                ticks = iter(range(0, 1000))
                s = nl.measure_hostsdir(tmp, 300, "t1", ask, clock=lambda: next(ticks) * 0.25)
                self.assertGreater(s, 0)
                self.assertIn("u299.t1.ham", d.names)
                self.assertEqual(list(pathlib.Path(tmp).iterdir()), [])
                ticks = iter(range(0, 1000))
                self.assertIsNone(nl.measure_hostsdir(tmp, 1, "t2", lambda n: False, clock=lambda: next(ticks) * 10.0))
                self.assertEqual(list(pathlib.Path(tmp).iterdir()), [])
        finally:
            d.close()

    def test_a_slow_hostsdir_update_caps_the_limit(self):
        lines = [json.dumps(nl.record("e", n, 0.1, 100, 64000, hostsdir_s=s)) for n, s in ((1000, 1.0), (9000, 9.0))]
        self.assertEqual(nl.limits(nl.parse_records(lines))["e"], 5000)
        timed_out = [json.dumps(nl.record("f", n, 0.1, 100, 64000, hostsdir_s=s)) for n, s in ((1000, 1.0), (2000, None))]
        self.assertEqual(nl.limits(nl.parse_records(timed_out))["f"], 1000)

    def rec(self, model, n, s, rss, ram=64000):
        return json.dumps(nl.record(model, n, s, rss, ram))

    def test_limit_interpolates_and_never_extrapolates(self):
        lines = [self.rec("a", 1000, 1.0, 2000), self.rec("a", 4000, 4.0, 4000), self.rec("a", 8000, 8.0, 6000)]
        self.assertEqual(nl.limits(nl.parse_records(lines))["a"], 5000)  # 5 s budget crossed at 5,000 names
        fast = [self.rec("b", 1000, 0.1, 100), self.rec("b", 8000, 0.8, 800)]
        self.assertEqual(nl.limits(nl.parse_records(fast))["b"], 8000)  # no growth past the measured size

    def test_memory_can_be_the_limit(self):
        lines = [self.rec("c", 1000, 0.1, 1000, 32000), self.rec("c", 9000, 0.9, 9000, 32000)]
        # 10% of 32,000 kB is 3,200 kB: crossed a quarter of the way from 1,000 to 9,000... at 3,200 -> 1000+8000*2200/8000
        self.assertEqual(nl.limits(nl.parse_records(lines))["c"], 3200)

    def test_timed_out_size_caps_the_limit(self):
        lines = [self.rec("d", 1000, 1.0, 100), self.rec("d", 2000, None, 100)]
        self.assertEqual(nl.limits(nl.parse_records(lines))["d"], 1000)

    def test_non_finite_number_is_refused(self):
        with self.assertRaises(ValueError):
            nl.parse_records(['{"model": "a", "names": 5, "reload_s": NaN, "rss_kb": 1, "ram_kb": 1}'])

    def test_bad_record_names_its_line(self):
        with self.assertRaisesRegex(ValueError, "line 2"):
            nl.parse_records([self.rec("a", 1, 1.0, 1), '{"model": "a"}'])

    def test_unmeasured_model_is_absent_so_default_applies(self):
        self.assertEqual(nl.limits([]), {})
        self.assertEqual(nl.DEFAULT_NAMES, 8000)

    def test_dns_query_round_trip(self):
        q = nl.dns_query("a.b.ham")
        self.assertEqual(q[12:], b"\x01a\x01b\x03ham\0\0\1\0\1")


if __name__ == "__main__":
    unittest.main()
