# SPDX-License-Identifier: GPL-2.0-or-later
"""wrt.sh run against a fake root, a fake wget serving a local directory, and stand-in apk/opkg that log their arguments."""
import base64
import os
import pathlib
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parents[1] / "wrt.sh"
SDK = next(pathlib.Path(os.environ.get("AGENT_WORK_ROOT") or os.path.expanduser("~/agent_work"), "tools/openwrt-sdk").glob("openwrt-sdk-*"), None)
WGET = """#!/bin/sh
# wget -T SECONDS -qO DEST URL : URL must start with $BASE; the file is read from $SERVE
[ "$1" = -T ] || exit 2
shift 2
[ "$1" = -qO ] || exit 2
f=${3#"$BASE"}
[ -f "$SERVE$f" ] || exit 1
[ "$2" = /dev/null ] || cp "$SERVE$f" "$2"
"""
PM = """#!/bin/sh
echo "$(basename "$0") $*" >> "$LOG"
"""


class WrtSh(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.root = pathlib.Path(t.name)
        for d in ("bin", "fs/etc", "serve/keys", "serve/openwrt/25.12/x86_64", "serve/openwrt/24.10/mips_24kc",
                  "serve/aredn/4.26.10.0/x86-64"):
            (self.root / d).mkdir(parents=True)
        (self.root / "bin/wget").write_text(WGET)
        (self.root / "bin/wget").chmod(0o755)
        for f in ("openwrt/25.12/x86_64/packages.adb", "openwrt/24.10/mips_24kc/Packages.sig", "aredn/4.26.10.0/x86-64/packages.adb"):
            (self.root / "serve" / f).write_text("x")
        (self.root / "serve/keys/hams-feed-apk.pem").write_text("APKKEY\n")
        self.log = self.root / "log"

    def release(self, release, arch, target="x86/64"):
        (self.root / "fs/etc/openwrt_release").write_text(
            "DISTRIB_ID='OpenWrt'\nDISTRIB_RELEASE='%s'\nDISTRIB_ARCH='%s'\nDISTRIB_TARGET='%s'\n" % (release, arch, target))

    def pm(self, name):
        (self.root / "bin" / name).write_text(PM)
        (self.root / "bin" / name).chmod(0o755)

    def run_sh(self, *args):
        env = {"PATH": "%s:/usr/bin:/bin" % (self.root / "bin"), "HAMS_ROOT": str(self.root / "fs"), "HAMS_PKG_BASE": "http://t/p",
               "BASE": "http://t/p", "SERVE": str(self.root / "serve"), "LOG": str(self.log)}
        return subprocess.run(["sh", str(SCRIPT), *args], capture_output=True, text=True, env=env)

    def logged(self):
        return self.log.read_text().splitlines() if self.log.exists() else []

    def test_apk_openwrt_installs_key_feed_and_package_then_undo(self):
        self.release("25.12.6", "x86_64")
        self.pm("apk")
        r = self.run_sh()
        self.assertEqual(r.returncode, 0, r.stderr)
        fs = self.root / "fs/etc/apk"
        self.assertEqual((fs / "keys/hams-feed.pem").read_text(), "APKKEY\n")
        self.assertEqual((fs / "repositories.d/hams.list").read_text(), "http://t/p/openwrt/25.12/x86_64/packages.adb\n")
        self.assertEqual(self.logged(), ["apk update", "apk add hams-gateway"])
        self.assertIn("To undo:", r.stdout)
        r = self.run_sh("undo")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.logged()[-1], "apk del hams-gateway")
        self.assertFalse((fs / "keys/hams-feed.pem").exists())
        self.assertFalse((fs / "repositories.d/hams.list").exists())

    def test_aredn_uses_release_and_target(self):
        self.release("25.12.6", "x86_64", "x86/64")
        (self.root / "fs/etc/mesh-release").write_text("4.26.10.0\n")
        self.pm("apk")
        r = self.run_sh()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.root / "fs/etc/apk/repositories.d/hams.list").read_text(), "http://t/p/aredn/4.26.10.0/x86-64/packages.adb\n")

    def test_unsupported_release_is_refused_and_changes_nothing(self):
        self.release("23.05.6", "x86_64")
        self.pm("apk")
        r = self.run_sh()
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("no hams.com packages for openwrt/23.05/x86_64", r.stderr)
        self.assertFalse((self.root / "fs/etc/apk").exists())
        self.assertEqual(self.logged(), [])

    def test_turrisos_9_uses_the_24_10_feed(self):
        (self.root / "fs/etc/openwrt_release").write_text(
            "DISTRIB_ID='TurrisOS'\nDISTRIB_RELEASE='9.1.5'\nDISTRIB_ARCH='mips_24kc'\nDISTRIB_TARGET='x'\n")
        self.pm("opkg")
        (self.root / "bin/usign").write_text("#!/bin/sh\necho 0001020304050607\n")
        (self.root / "bin/usign").chmod(0o755)
        (self.root / "serve/keys/hams-feed-usign.pub").write_text("untrusted comment: t\nAAAA\n")
        r = self.run_sh()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.root / "fs/etc/opkg/customfeeds.conf").read_text(), "src/gz hams http://t/p/openwrt/24.10/mips_24kc\n")

    def test_snapshot_is_refused(self):
        self.release("SNAPSHOT", "x86_64")
        self.pm("apk")
        r = self.run_sh()
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("unsupported release", r.stderr)

    def test_not_openwrt_is_refused(self):
        r = self.run_sh()
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("not an OpenWrt", r.stderr)

    @unittest.skipUnless(SDK, "needs the SDK's usign to make a real key")
    def test_opkg_key_file_is_named_by_usign_fingerprint(self):
        self.release("24.10.8", "mips_24kc", "ath79/generic")
        self.pm("opkg")
        usign = SDK / "staging_dir/host/bin/usign"
        sec, pub = self.root / "s.sec", self.root / "s.pub"
        (self.root / "bin/usign").write_text('#!/bin/sh\nexec "%s" "$@"\n' % usign)
        (self.root / "bin/usign").chmod(0o755)
        subprocess.run([str(usign), "-G", "-c", "t", "-s", str(sec), "-p", str(pub)], check=True)
        (self.root / "serve/keys/hams-feed-usign.pub").write_text(pub.read_text())
        fp = subprocess.run([str(usign), "-F", "-p", str(pub)], capture_output=True, text=True, check=True).stdout.strip()
        r = self.run_sh()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.root / "fs/etc/opkg/keys" / ("hams-" + fp)).read_text(), pub.read_text())
        self.assertEqual((self.root / "fs/etc/opkg/customfeeds.conf").read_text(), "src/gz hams http://t/p/openwrt/24.10/mips_24kc\n")
        self.assertEqual(self.logged(), ["opkg update", "opkg install hams-gateway"])
        r = self.run_sh("undo")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.root / "fs/etc/opkg/customfeeds.conf").read_text(), "")
        self.assertEqual(list((self.root / "fs/etc/opkg/keys").iterdir()), [])

    def test_opkg_second_run_keeps_one_feed_line(self):
        self.release("24.10.8", "mips_24kc", "ath79/generic")
        self.pm("opkg")
        (self.root / "bin/usign").write_text("#!/bin/sh\necho 0001020304050607\n")
        (self.root / "bin/usign").chmod(0o755)
        body = base64.b64encode(b"Ed" + bytes(range(8)) + bytes(32)).decode()
        (self.root / "serve/keys/hams-feed-usign.pub").write_text("untrusted comment: t\n%s\n" % body)
        feeds = self.root / "fs/etc/opkg/customfeeds.conf"
        feeds.parent.mkdir(parents=True)
        feeds.write_text("src/gz other http://x/y\n")
        for _ in range(2):
            r = self.run_sh()
            self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(feeds.read_text(), "src/gz other http://x/y\nsrc/gz hams http://t/p/openwrt/24.10/mips_24kc\n")


if __name__ == "__main__":
    unittest.main()
