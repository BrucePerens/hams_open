# SPDX-License-Identifier: AGPL-3.0-or-later
"""The plug-ins decode the sample captures under tshark, and cut-off packets raise no Lua error. Needs tshark and editcap (Debian and
Ubuntu: the tshark package)."""

import importlib.util
import pathlib
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
BUILD = HERE.parents[1] / "openwrt" / "hams-ssh" / "build_hams_dropbear.sh"


def run(sample, *options):
    # errors="replace": tshark prints raw packet bytes, and a cut-off packet can end inside a UTF-8 character.
    done = subprocess.run([str(HERE / "run.sh"), sample, *options], capture_output=True, text=True, errors="replace", timeout=120, check=True)
    return done.stdout


class Dissectors(unittest.TestCase):
    def check(self, sample, *wanted):
        text = run(sample) + run(sample, "-V")  # the summary lines, then every field
        for item in wanted:
            self.assertIn(item, text)
        self.assertNotIn("Lua Error", text)
        self.assertNotIn("Malformed", text)

    def test_quac(self):
        self.check("quac.pcapng", "Client hello, K1ABC -> w1xyz.ham  GET /index HTTP/1.1", "Server hello, W1XYZ: accepted",
                   "Resumed client hello, K1ABC  GET /again", "Resumed server hello, W1XYZ: resumed", "Frame: TICKET",
                   "Frame: PATH_CHALLENGE", "Frame: PATH_RESPONSE", "PUT /.ham/file/log.adi", "73 from W1XYZ",
                   "Session record: open", "Session record: identification: DE W1XYZ", "Session record: input: echo CQ de K1ABC",
                   "Session record: output")

    def test_reliable_broadcast_and_gossip(self):
        self.check("bcast.pcapng", "W1HUB: Hello", "W1HUB: List page (2)", "W1HUB: Head request", "Push W1HUB/hamlink-route seq 7",
                   "link K1ABC 10", "hub W1HUB fd00:1::/56", "grant K1ABC", "seq 8 (head)", "File request seq 8", "File answer seq 8",
                   "W1HUB: Certificates", "Pushed message hams.com/crl-identity seq 5", "SUB, holding seq 4", "Gossip: HAMS-GOSSIP 41",
                   "Gossip: HAMS-COOKIE", '{"kind":"full","seq":42}')

    def test_ssh_without_encryption(self):
        self.check("ssh-none.pcapng", "SSH-2.0-dropbear", "KEXINIT", "USERAUTH_SUCCESS", "exec | echo CQ de K1ABC", "CHANNEL_DATA CQ de K1ABC",
                   "DE W1AW")

    def test_integrity_only_tls(self):
        self.check("tls-integrity.pcapng", "[clear: GET /cq HTTP/1.1]", "[clear: HTTP/1.1 200 OK]", "73 from W1XYZ")

    def test_cut_off_packets_raise_no_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            for sample in sorted((HERE.parent / "samples").glob("*.pcapng")):
                for length in (29, 33, 41, 45, 60, 90, 150, 300):
                    cut = pathlib.Path(tmp) / f"cut-{length}-{sample.name}"
                    subprocess.run(["editcap", "-s", str(length), str(sample), str(cut)], check=True, capture_output=True, timeout=120)
                    self.assertNotIn("Lua Error", run(cut, "-V"), f"{sample.name} at {length}")

    # [@ANCHOR: test_wireshark_stream_samples_regenerate]
    # Tests [@ANCHOR: wireshark_samples_free_port]
    # Tests [@ANCHOR: wireshark_samples_forward]
    # Tests [@ANCHOR: wireshark_samples_block]
    # Tests [@ANCHOR: wireshark_samples_write_pcapng]
    # Tests [@ANCHOR: wireshark_samples_ssh]
    # Tests [@ANCHOR: wireshark_samples_tls]
    def test_newly_made_stream_captures_decode(self):
        spec = importlib.util.spec_from_file_location("make_stream_samples", HERE.parent / "samples" / "make_stream_samples.py")
        samples = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(samples)
        with tempfile.TemporaryDirectory() as tmp:
            out = pathlib.Path(tmp)
            subprocess.run([str(BUILD), "-o", str(out / "bin")], check=True, capture_output=True, timeout=600)
            samples.ssh(out / "bin", out)
            samples.tls(out)
            self.assertIn("CHANNEL_DATA CQ de K1ABC", run(out / "ssh-none.pcapng"))
            self.assertIn("[clear: GET /cq HTTP/1.1]", run(out / "tls-integrity.pcapng"))


if __name__ == "__main__":
    unittest.main()
