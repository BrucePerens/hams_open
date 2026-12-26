# SPDX-License-Identifier: AGPL-3.0-or-later
"""The plug-ins decode the sample captures under tshark, and cut-off packets raise no Lua error. Skipped when tshark is not installed;
TSHARK="command ..." names another one (run.sh splits it on spaces)."""

import os
import pathlib
import shlex
import shutil
import subprocess
import unittest

HERE = pathlib.Path(__file__).resolve().parent
TSHARK = os.environ.get("TSHARK", "tshark")


def run(sample, *options):
    done = subprocess.run([str(HERE / "run.sh"), sample, *options], capture_output=True, text=True, timeout=120, check=True)
    return done.stdout


@unittest.skipUnless(shutil.which(shlex.split(TSHARK)[0]), "tshark is not installed")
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
        editcap = os.environ.get("EDITCAP", "editcap")
        if not shutil.which(shlex.split(editcap)[0]):
            self.skipTest("editcap is not installed")
        for sample in sorted((HERE.parent / "samples").glob("*.pcapng")):
            for length in (29, 33, 41, 45, 60, 90, 150, 300):
                cut = HERE.parent / "samples" / f".cut-{length}-{sample.name}"
                try:
                    subprocess.run([*shlex.split(editcap), "-s", str(length), str(sample), str(cut)], check=True, capture_output=True, timeout=120)
                    self.assertNotIn("Lua Error", run(cut.name, "-V"), f"{sample.name} at {length}")
                finally:
                    cut.unlink(missing_ok=True)


if __name__ == "__main__":
    unittest.main()
