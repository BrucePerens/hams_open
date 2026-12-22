# Copyright © Bruce Perens K6BP. All Rights Reserved.
import pathlib
import shutil
import tempfile
import unittest

import check_release_config

ANDROID = pathlib.Path(__file__).resolve().parents[1]


class TestCheckReleaseConfig(unittest.TestCase):
    def copy(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp)
        for rel in ("app/build.gradle.kts", "app/src/main/AndroidManifest.xml"):
            (tmp / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ANDROID / rel, tmp / rel)
        return tmp

    def test_the_real_configuration_passes(self):
        self.assertEqual(check_release_config.check(ANDROID), [])

    def test_a_literal_password_is_refused(self):
        tmp = self.copy()
        gradle = tmp / "app/build.gradle.kts"
        gradle.write_text(gradle.read_text().replace('providers.environmentVariable("HAMS_ANDROID_KEY_PASSWORD").get()', '"hunter2"'))
        self.assertIn("keyPassword must come from the environment, not the file", check_release_config.check(tmp))

    def test_committed_key_material_and_new_permissions_are_refused(self):
        tmp = self.copy()
        (tmp / "app/upload.jks").write_bytes(b"x")
        manifest = tmp / "app/src/main/AndroidManifest.xml"
        manifest.write_text(manifest.read_text().replace("<application", '<uses-permission android:name="android.permission.READ_CONTACTS" />\n<application', 1))
        problems = check_release_config.check(tmp)
        self.assertTrue(any("upload.jks" in p for p in problems))
        self.assertTrue(any("READ_CONTACTS" in p for p in problems))

    def test_a_release_needs_a_pinned_key(self):
        tmp = self.copy()
        pins = tmp / "core/src/main/resources/hams_pinned_keys.txt"
        pins.parent.mkdir(parents=True)
        pins.write_text("# only a comment\n\n")
        self.assertEqual(check_release_config.check(tmp), [])  # a development build may run unpinned
        self.assertTrue(any("hams_pinned_keys.txt" in p for p in check_release_config.check(tmp, release=True)))
        self.assertEqual(check_release_config.main([str(tmp), "--release"]), 1)
        pins.write_text("# comment\nRWQabcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUV\n")
        self.assertEqual(check_release_config.check(tmp, release=True), [])
        pins.unlink()
        self.assertTrue(any("hams_pinned_keys.txt" in p for p in check_release_config.check(tmp, release=True)))

    def test_main_exit_codes(self):
        self.assertEqual(check_release_config.main([str(ANDROID)]), 0)
        tmp = self.copy()
        (tmp / "app/x.keystore").write_bytes(b"x")
        self.assertEqual(check_release_config.main([str(tmp)]), 1)


if __name__ == "__main__":
    unittest.main()
