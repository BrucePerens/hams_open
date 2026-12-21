# SPDX-License-Identifier: AGPL-3.0-or-later
"""bcast_rf_id on synthetic captures (built here; a real RF capture is the hardware step)."""

import importlib.util
import pathlib
import socket
import struct
import tempfile
import unittest

_spec = importlib.util.spec_from_file_location("bcast_rf_id", pathlib.Path(__file__).resolve().parent.parent / "tools" / "bcast_rf_id.py")
rid = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rid)

A, B = "10.1.0.5", "10.2.0.9"


def ip4(src, dst, proto, l4):
    n = 20 + len(l4)
    return struct.pack("!BBHHHBBH4s4s", 0x45, 0, n, 0, 0, 64, proto, 0, socket.inet_aton(src), socket.inet_aton(dst)) + l4


def udp(src, dst, sport, dport, payload):
    return ip4(src, dst, 17, struct.pack("!HHHH", sport, dport, 8 + len(payload), 0) + payload)


def tcp(src, dst, sport, dport, payload=b""):
    return ip4(src, dst, 6, struct.pack("!HHIIBBHHH", sport, dport, 0, 0, 5 << 4, 0x10, 1000, 0, 0) + payload)


def frame(call="K6BP", kind=1):
    return bytes([len(call)]) + call.encode() + bytes([kind]) + b"body"


def pcap(packets):
    out = struct.pack("<IHHiIII", 0xA1B2C3D4, 2, 4, 0, 0, 65535, 101)
    for t, ip in packets:
        out += struct.pack("<IIII", int(t), int((t % 1) * 1e6), len(ip), len(ip)) + ip
    return out


class RfId(unittest.TestCase):
    def run_it(self, pk, **kw):
        return rid.analyse(rid.read_pcap(pcap(pk)), 8444, 8444, **kw)

    def http(self, t0, t1, src=A, dst=B):
        return [(t0, tcp(dst, src, 40000, 8444)), (t0 + 1, tcp(src, dst, 8444, 40000, b"x" * 500)), (t1, tcp(src, dst, 8444, 40000, b"y" * 500))]

    def test_frame_call(self):
        self.assertEqual(rid.frame_call(frame("K6BP")), "K6BP")
        self.assertEqual(rid.frame_call(frame("W1AW/7")), "W1AW/7")
        for bad in (b"", b"\x04abcd\x01", b"\x04k6bp\x01x", frame("K6BP", 200), b"\x03\xff\xfe\xfdx"):
            self.assertIsNone(rid.frame_call(bad))

    def test_short_transfer_with_ids_at_start_and_end_passes(self):
        pk = self.http(1000, 1005) + [(999, udp(A, B, 8444, 8444, frame())), (1010, udp(A, B, 8444, 8444, frame()))]
        r = self.run_it(sorted(pk, key=lambda x: x[0]))
        self.assertEqual(len(r), 1)
        self.assertTrue(r[0]["ok"], r[0]["why"])
        self.assertEqual(r[0]["sender"], A)

    def test_no_id_at_the_end_fails(self):
        pk = self.http(1000, 1005) + [(999, udp(A, B, 8444, 8444, frame()))]
        r = self.run_it(sorted(pk, key=lambda x: x[0]))
        self.assertFalse(r[0]["ok"])
        self.assertIn("after the end", r[0]["why"])

    def test_gap_over_ten_minutes_fails_and_extra_ids_fill_it(self):
        pk = sorted(self.http(1000, 2500) + [(999, udp(A, B, 8444, 8444, frame())), (2510, udp(A, B, 8444, 8444, frame()))], key=lambda x: x[0])
        self.assertFalse(self.run_it(pk)[0]["ok"])
        r = self.run_it(pk, extra_ids=[1500, 2000])
        self.assertTrue(r[0]["ok"], r[0]["why"])

    def test_other_station_ids_do_not_count(self):
        pk = sorted(self.http(1000, 1005) + [(999, udp(B, A, 8444, 8444, frame("W1AW"))), (1010, udp(B, A, 8444, 8444, frame("W1AW")))], key=lambda x: x[0])
        self.assertFalse(self.run_it(pk)[0]["ok"])

    def test_ethernet_link_type_and_bad_files(self):
        ip = udp(A, B, 8444, 8444, frame())
        eth = b"\0" * 12 + b"\x08\x00" + ip
        f = struct.pack("<IHHiIII", 0xA1B2C3D4, 2, 4, 0, 0, 65535, 1) + struct.pack("<IIII", 5, 0, len(eth), len(eth)) + eth
        self.assertEqual(rid.read_pcap(f)[0][4], "udp")
        with self.assertRaises(ValueError):
            rid.read_pcap(b"x" * 40)

    def test_cli_exit_codes(self):
        with tempfile.NamedTemporaryFile(suffix=".pcap") as f:
            f.write(pcap(self.http(1000, 1005)))
            f.flush()
            self.assertEqual(rid.main([f.name]), 1)
        self.assertEqual(rid.main(["/nonexistent/x.pcap"]), 2)
        with tempfile.NamedTemporaryFile(suffix=".pcap") as f, tempfile.NamedTemporaryFile("w", suffix=".txt") as ids:
            f.write(pcap(self.http(1000, 1005)))
            f.flush()
            ids.write("nan\n")
            ids.flush()
            self.assertEqual(rid.main([f.name, "--extra-ids", ids.name]), 2)


if __name__ == "__main__":
    unittest.main()
