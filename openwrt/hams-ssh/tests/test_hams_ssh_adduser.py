# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-ssh-adduser on stock OpenWrt: busybox there has no `adduser` (found by running the built package in a stock 25.12 x86-64 QEMU image),
so the script must use `useradd` (package shadow-useradd) and the package must depend on it."""

import os
import pathlib
import re
import stat
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "files/usr/libexec/hams-ssh-adduser"


class AdduserTest(unittest.TestCase):
    def test_uses_useradd_not_the_missing_busybox_adduser(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = pathlib.Path(tmp)
            log = tmp / "log"
            bin_dir = tmp / "bin"
            bin_dir.mkdir()
            stub = bin_dir / "useradd"
            stub.write_text('#!/bin/sh\necho "$@" > %s\n' % log)
            stub.chmod(stub.stat().st_mode | stat.S_IXUSR)
            for tool in ("mkdir",):  # only what the script itself calls; no adduser on this PATH (stock OpenWrt has none)
                os.symlink(subprocess.run(["which", tool], capture_output=True, text=True, check=True).stdout.strip(), bin_dir / tool)
            r = subprocess.run(["/bin/sh", str(SCRIPT), "n0call"], env={"PATH": str(bin_dir)}, capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(log.read_text().split(), ["-m", "-d", os.sep.join(["", "home", "n0call"]), "-s", "/bin/ash", "n0call"])

    def test_package_depends_on_shadow_useradd(self):
        text = (ROOT / "Makefile").read_text()
        deps = re.search(r"DEPENDS:=(.*)", text).group(1)
        self.assertIn("+shadow-useradd", deps)


if __name__ == "__main__":
    unittest.main()
