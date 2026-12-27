# SPDX-License-Identifier: GPL-3.0-or-later
"""The touchpad defaults (GNOME dconf: tap-to-click off, disable-while-typing on) are shipped by the support package
and installed into the local dconf database only on a Lenovo Yoga C940-14IIL, and removed again on remove/purge.

Run:  python3 -B -m unittest discover -s hardware/lenovo_yoga_c940_14iil/tests
"""
import configparser
import os
import unittest

PKG = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DCONF = "dconf.d/50-lenovo-yoga-c940-14iil"
SHIPPED = "/usr/share/lenovo-yoga-c940-14iil-support/dconf-50-lenovo-yoga-c940-14iil"
INSTALLED = "/etc/dconf/db/local.d/50-lenovo-yoga-c940-14iil"


def read(rel):
    with open(os.path.join(PKG, rel)) as f:
        return f.read()


class TouchpadDefaultsTests(unittest.TestCase):
    def test_dconf_keyfile_turns_tapping_off_and_dwt_on(self):
        cp = configparser.ConfigParser(comment_prefixes=("#",))
        cp.read_string(read(DCONF))
        self.assertEqual(cp.sections(), ["org/gnome/desktop/peripherals/touchpad", "org/gnome/shell"])
        self.assertEqual(cp["org/gnome/shell"]["enabled-extensions"], "['yoga-lock-key-bypass@hams.com']")
        tp = cp["org/gnome/desktop/peripherals/touchpad"]
        self.assertEqual(tp["tap-to-click"], "false")
        self.assertEqual(tp["disable-while-typing"], "true")

    def test_rules_ship_the_keyfile(self):
        rules = read("debian/rules")
        self.assertIn(f"install -D -m 0644 {DCONF} $(P){SHIPPED}", rules)

    def test_postinst_installs_it_only_on_this_model(self):
        post = read("debian/lenovo-yoga-c940-14iil-support.postinst")
        gate = post.index("if grep -q '^Lenovo Yoga C940-14IIL' /sys/class/dmi/id/product_version")
        end = post.index("\n        fi\n", gate)
        block = post[gate:end]
        self.assertIn(SHIPPED, block)
        self.assertIn(INSTALLED, block)
        self.assertIn("system-db:local", block)
        self.assertIn("dconf update", block)
        self.assertEqual(post.count(INSTALLED), 1)

    def test_postrm_removes_it(self):
        post = read("debian/lenovo-yoga-c940-14iil-support.postrm")
        self.assertIn(INSTALLED, post)
        self.assertIn("dconf update", post)


if __name__ == "__main__":
    unittest.main()
