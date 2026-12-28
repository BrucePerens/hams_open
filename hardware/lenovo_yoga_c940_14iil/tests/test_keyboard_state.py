# SPDX-License-Identifier: GPL-3.0-or-later
"""yoga-keyboard-state: device parsing, bit decoding, xset parsing and the Caps Lock agreement verdict.

Run:  python3 -B -m unittest discover -s hardware/lenovo_yoga_c940_14iil/tests
"""
import importlib.machinery
import importlib.util
import os
import tempfile
import unittest

PKG = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
_loader = importlib.machinery.SourceFileLoader("yks", os.path.join(PKG, "scripts/yoga-keyboard-state"))
_spec = importlib.util.spec_from_loader("yks", _loader)
yks = importlib.util.module_from_spec(_spec)
_loader.exec_module(yks)

PROC = """I: Bus=0011 Vendor=0001 Product=0001 Version=ab41
N: Name="AT Translated Set 2 keyboard"
H: Handlers=sysrq kbd event3 leds

I: Bus=0019 Vendor=17aa Product=5054 Version=4101
N: Name="Ideapad extra buttons"
H: Handlers=rfkill kbd event9

I: Bus=0011 Vendor=0002 Product=0007 Version=01b1
N: Name="SynPS/2 Synaptics TouchPad"
H: Handlers=mouse0 event5
"""


class KeyboardStateTests(unittest.TestCase):
    def test_keyboards_are_the_kbd_handlers(self):
        self.assertEqual(yks.keyboards(PROC), [("AT Translated Set 2 keyboard", "/dev/input/event3"),
                                               ("Ideapad extra buttons", "/dev/input/event9")])

    def test_set_bits(self):
        self.assertEqual(yks.set_bits(bytes([0b10, 0, 0b100])), [1, 18])

    def test_ioctl_numbers_match_linux(self):
        self.assertEqual(yks.ioctl_number(0x18, 96), 0x80604518)  # EVIOCGKEY(96)
        self.assertEqual(yks.ioctl_number(0x19, 1), 0x80014519)   # EVIOCGLED(1)

    def test_sysfs_leds(self):
        with tempfile.TemporaryDirectory() as d:
            for name, v in (("input0::capslock", "1"), ("input0::numlock", "0"), ("input0::scrolllock", "1")):
                os.makedirs(f"{d}/{name}")
                with open(f"{d}/{name}/brightness", "w") as f:
                    f.write(v + "\n")
            self.assertEqual(yks.sysfs_leds(d), {"capslock": True, "numlock": False})

    def test_xset(self):
        text = "  LED mask:  00000001\n  auto repeat:  on\n  Caps Lock:   on    Num Lock:    off   Scroll Lock: off\n"
        self.assertEqual(yks.xset_locks(text), {"caps": True, "num": False})
        self.assertEqual(yks.xset_locks("nothing"), {})

    def test_verdict(self):
        self.assertTrue(yks.verdict({"led": False, "wayland": True}).startswith("MISMATCH"))
        self.assertTrue(yks.verdict({"led": True, "wayland": True}).startswith("Caps Lock agrees"))

    def test_packaged(self):
        with open(os.path.join(PKG, "debian/rules")) as f:
            self.assertIn("scripts/yoga-keyboard-state $(P)/usr/bin/yoga-keyboard-state", f.read())


if __name__ == "__main__":
    unittest.main()
