# SPDX-License-Identifier: GPL-2.0-or-later
"""The hams-flow-inspect subpackage (HAM-0023): its files are the daemon's own, it starts before the boundary table, depends on the nft queue
modules, and is a procd service with respawn."""

import pathlib
import re
import unittest

HERE = pathlib.Path(__file__).resolve().parent
NODE = HERE.parent
CRATE = HERE.parents[2] / "daemons" / "hams_flow_inspect"
INIT = NODE / "files" / "etc" / "init.d" / "hams-flow-inspect"
MK = NODE / "pkg" / "hams-flow-inspect.mk"


def start_of(path):
    return int(re.search(r"^START=(\d+)$", path.read_text(), re.M).group(1))


class FlowInspectPackageTests(unittest.TestCase):
    def test_the_shipped_table_is_the_daemons_table(self):
        self.assertEqual((NODE / "files/etc/hams-flow-inspect/hams_inspect.nft").read_text(), (CRATE / "hams_inspect.nft").read_text())

    def test_it_starts_before_the_boundary_table(self):
        self.assertLess(start_of(INIT), start_of(NODE / "files/etc/init.d/hams-node-boundary"))

    def test_it_is_a_procd_service_with_respawn_loading_the_table_first(self):
        text = INIT.read_text()
        self.assertIn("USE_PROCD=1", text)
        self.assertIn("procd_set_param respawn", text)
        self.assertLess(text.index("nft -f /etc/hams-flow-inspect/hams_inspect.nft"), text.index("procd_open_instance"))
        self.assertIn("--queue 97", text)

    def test_the_radios_the_firewall_knows_join_its_set_at_start(self):
        self.assertIn('nft add element inet hams_inspect rf_ifaces', INIT.read_text())
        self.assertIn("hams_node_fw.main.rf_iface", INIT.read_text())

    def test_the_package_depends_on_the_queue_modules_and_the_boundary_and_installs_its_files(self):
        mk = MK.read_text()
        depends = next(line for line in mk.splitlines() if line.strip().startswith("DEPENDS:="))
        for dep in ("+kmod-nfnetlink-queue", "+kmod-nft-queue", "+hams-node-boundary"):
            self.assertIn(dep, depends)
        for part in ("hams_flow_inspect", "init.d/hams-flow-inspect", "hams_inspect.nft", "postinst", "prerm"):
            self.assertIn(part, mk)
        self.assertNotIn("PKGARCH:=all", mk)

    def test_the_package_is_not_part_of_the_default_gateway(self):
        self.assertNotIn("hams-flow-inspect", (NODE / "pkg" / "hams-gateway.mk").read_text())


if __name__ == "__main__":
    unittest.main()
