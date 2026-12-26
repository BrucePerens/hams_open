# SPDX-License-Identifier: GPL-2.0-or-later
"""The hams-rf-tap subpackage (HAM-0031): the init script starts the tap only when configured, with every radio and collector."""
import pathlib
import subprocess
import unittest

NODE = pathlib.Path(__file__).resolve().parents[1]
STUBS = """
uci() { eval "printf '%%s' \\"\\$U_$(echo "$3" | tr . _)\\""; }
procd_open_instance() { :; }
procd_close_instance() { :; }
procd_set_param() { [ "$1" = command ] && { shift; printf '%%s ' "$@"; }; :; }
procd_append_param() { shift; printf '%%s ' "$@"; }
%s
. %s
start_service
"""


def start(**values):
    text = STUBS % ("\n".join("U_%s='%s'" % kv for kv in values.items()), NODE / "files/etc/init.d/hams-rf-tap")
    return subprocess.run(["sh", "-c", text], capture_output=True, text=True, check=True).stdout.split()


class RfTapPackage(unittest.TestCase):
    def test_unconfigured_does_not_start(self):
        self.assertEqual(start(network_wan_device="eth0", hams_node_fw_main_rf_iface="rf0"), [])

    def test_radios_and_collectors(self):
        out = start(hams_node_rf_tap_main_callsign="K6BP", hams_node_rf_tap_main_collector="a:7373 b:7373",
                    network_wan_device="eth0", hams_node_fw_main_rf_iface="rf0 rf1")
        self.assertEqual(out, "/usr/sbin/hams_rf_tap --callsign K6BP --uplink eth0 --buffer 4194304 --iface rf0 --iface rf1 "
                              "--collector a:7373 --collector b:7373".split())

    def test_package_ships_the_files(self):
        text = (NODE / "pkg/hams-rf-tap.mk").read_text()
        for part in ("usr/sbin", "init.d/hams-rf-tap", "config/hams_node_rf_tap"):
            self.assertIn(part, text)


if __name__ == "__main__":
    unittest.main()
