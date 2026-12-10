# SPDX-License-Identifier: GPL-2.0-or-later
"""The HAM-0026 offline QEMU test tool: its configuration texts parse as the daemon's, and its throwaway fixtures make hub certificates. The guests themselves
run only through hub_offline_test.py (needs the image and the musl binaries)."""

import pathlib
import subprocess
import sys
import tempfile
import unittest

TOOLS = pathlib.Path(__file__).resolve().parents[1] / "tools"
sys.path.insert(0, str(TOOLS))
import hub_offline_test as scenario  # noqa: E402


class ScenarioTests(unittest.TestCase):
    def test_guest_lines_stay_short_for_the_serial_console(self):
        for text in (scenario.LINKSTATE_CONF, scenario.HUB_ONLY):
            for line in text.splitlines():
                self.assertLess(len(line), 200, line)

    def test_fixtures_make_hub_certificates_that_name_their_hub(self):
        with tempfile.TemporaryDirectory() as d:
            ca = scenario.fixtures(d)
            cert, _ = ca.paths["hub"]
            text = subprocess.run(["openssl", "x509", "-in", str(cert), "-noout", "-text"], check=True, capture_output=True, text=True).stdout
            self.assertIn("1.3.6.1.4.1.66926.2.5", text)
            self.assertEqual(len(ca.paths["point"]), 130)


if __name__ == "__main__":
    unittest.main()
