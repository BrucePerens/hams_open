# SPDX-License-Identifier: AGPL-3.0-or-later
"""install.sh stages the binary, the table file and the right service file for each init system, and uninstall removes them."""
import os
import pathlib
import subprocess
import tempfile
import unittest

CRATE = pathlib.Path(__file__).resolve().parent.parent


class InstallTests(unittest.TestCase):
    def run_install(self, d, *args, **env):
        return subprocess.run(["sh", str(CRATE / "install.sh"), *args], env=dict(os.environ, DESTDIR=d, **env), capture_output=True, text=True)

    def test_systemd_and_procd_service_files_and_uninstall(self):
        with tempfile.TemporaryDirectory() as d:
            fake = pathlib.Path(d) / "bin"
            fake.write_bytes(b"\x7fELF")
            root = pathlib.Path(d) / "root"
            for env, unit in (({}, "etc/systemd/system/hams-flow-inspect.service"), ({"FORCE_OPENWRT": "1"}, "etc/init.d/hams-flow-inspect")):
                p = self.run_install(str(root), "install", str(fake), **env)
                self.assertEqual(p.returncode, 0, p.stderr)
                self.assertTrue((root / "usr/sbin/hams_flow_inspect").stat().st_mode & 0o111)
                self.assertEqual((root / "etc/hams-flow-inspect/hams_inspect.nft").read_text(), (CRATE / "hams_inspect.nft").read_text())
                text = (root / unit).read_text()
                # the table is loaded before the binary starts, and removed when the service stops
                self.assertLess(text.index("nft -f"), text.index("hams_flow_inspect --queue 97"))
                self.assertIn("delete table inet hams_inspect", text)
                p = self.run_install(str(root), "uninstall", **env)
                self.assertEqual(p.returncode, 0, p.stderr)
                self.assertEqual([f for f in root.rglob("*") if f.is_file()], [])

    def test_a_missing_binary_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertEqual(self.run_install(d, "install", d + "/none").returncode, 2)


if __name__ == "__main__":
    unittest.main()
