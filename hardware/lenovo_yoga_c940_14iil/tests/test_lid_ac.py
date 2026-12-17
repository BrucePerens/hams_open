# SPDX-License-Identifier: GPL-3.0-or-later
"""Lid closed on AC does not suspend; on battery it still does (logind drop-in shipped, installed on this model only).

Run:  python3 -B -m unittest discover -s hardware/lenovo_yoga_c940_14iil/tests
"""
import configparser
import os
import unittest

PKG = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CONF = "logind.conf.d/50-lenovo-yoga-c940-14iil.conf"
INSTALLED = "/etc/systemd/logind.conf.d/50-lenovo-yoga-c940-14iil.conf"


def read(rel):
    with open(os.path.join(PKG, rel)) as f:
        return f.read()


class LidOnAcTests(unittest.TestCase):
    def test_dropin_ignores_lid_on_ac_and_leaves_battery_alone(self):
        cp = configparser.ConfigParser(comment_prefixes=("#",))
        cp.read_string(read(CONF))
        self.assertEqual(cp.sections(), ["Login"])
        self.assertEqual(cp["Login"]["HandleLidSwitchExternalPower"], "ignore")
        self.assertEqual(cp["Login"]["HandleLidSwitchDocked"], "ignore")
        self.assertNotIn("HandleLidSwitch", cp["Login"])  # battery: logind's default (suspend)

    def test_shipped_installed_on_this_model_only_and_removed(self):
        self.assertIn(f"install -D -m 0644 {CONF} $(P)/usr/share/lenovo-yoga-c940-14iil-support/"
                      "logind-50-lenovo-yoga-c940-14iil.conf", read("debian/rules"))
        post = read("debian/lenovo-yoga-c940-14iil-support.postinst")
        gate = post.index("if grep -q '^Lenovo Yoga C940-14IIL'")
        end = post.index("\n        fi\n", gate)
        self.assertIn(INSTALLED, post[gate:end])
        self.assertIn("kill -s HUP systemd-logind", post[gate:end])
        rm = read("debian/lenovo-yoga-c940-14iil-support.postrm")
        self.assertIn(INSTALLED, rm)
        self.assertIn("kill -s HUP systemd-logind", rm)


if __name__ == "__main__":
    unittest.main()
