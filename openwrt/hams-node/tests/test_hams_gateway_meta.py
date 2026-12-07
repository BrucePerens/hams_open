# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-gateway is a files-free meta package: every package it pulls in exists as a pkg/<name>.mk."""

import pathlib
import re
import unittest

PKG = pathlib.Path(__file__).resolve().parent.parent / "pkg"


class GatewayMeta(unittest.TestCase):
    def test_depends_exist_and_package_is_arch_independent(self):
        text = (PKG / "hams-gateway.mk").read_text()
        deps = re.search(r"DEPENDS:=(.*)", text).group(1).split()
        self.assertIn("+hams-node-boundary", deps)
        # HAM-0003: gateways run the RF packet inspector
        self.assertIn("+hams-flow-inspect", deps)
        for d in deps:
            self.assertTrue((PKG / (d.lstrip("+") + ".mk")).exists(), d)
        self.assertIn("PKGARCH:=all", text)


if __name__ == "__main__":
    unittest.main()
