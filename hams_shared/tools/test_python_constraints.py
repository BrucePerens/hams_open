#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
import unittest

import python_constraints as pc
import python_drift

REPORT = {"install": [{"metadata": {"name": "Zope.Event", "version": "6.2"},
                       "download_info": {"archive_info": {"hashes": {"sha256": "aa"}}}},
                      {"metadata": {"name": "lxml", "version": "6.2.1"},
                       "download_info": {"archive_info": {"hashes": {"sha256": "bb"}}}}]}


class TestPythonConstraints(unittest.TestCase):
    def test_requirement_names_ignore_versions_options_and_comments(self):
        lines = ["# comment", "-r other.txt", "Pillow>=13.0.0", "  lxml_html.clean==1 \\", "    --hash=sha256:x"]
        self.assertEqual(pc.requirement_names(lines), {"pillow", "lxml-html-clean"})

    def test_python_packages_come_from_depends_and_the_manifest(self):
        found = pc.apt_python_packages("adduser, python3-pil (>= 1), python3:any",
                                       {"apt_packages": ["python3-redis", "nginx", {"name": "python3-pika"}]})
        self.assertEqual(found, {"python3-pil", "python3-redis", "python3-pika"})

    def test_the_closure_follows_dependencies_and_virtual_names(self):
        table = "python3-pypdf\tpython3-pdf\tpython3-brotli (>= 1)\npython3-brotli\t\t\n"
        self.assertEqual(pc.closure({"python3-pdf"}, table), {"python3-pdf", "python3-pypdf", "python3-brotli"})

    def test_the_file_is_sorted_hashed_and_names_the_holds(self):
        text = pc.render(REPORT, "# header\nlxml<7  # why\n")
        self.assertIn("# held: lxml<7  # why\n", text)
        self.assertNotIn("# held: # header", text)
        self.assertTrue(text.endswith("lxml==6.2.1 --hash=sha256:bb\nzope-event==6.2 --hash=sha256:aa\n"))

    def test_a_file_without_a_hash_is_refused(self):
        with self.assertRaises(RuntimeError):
            pc.render({"install": [{"metadata": {"name": "a", "version": "1"}, "download_info": {}}]}, "")


class TestDriftAgainstPins(unittest.TestCase):
    def test_only_pinned_packages_off_their_version_are_listed(self):
        pins = python_drift.pinned("# held: x<2\nlxml==6.2.1 --hash=sha256:bb\nzope-event==6.2 --hash=sha256:aa\n")
        self.assertEqual(pins, {"lxml": "6.2.1", "zope-event": "6.2"})
        lines = python_drift.off_pins(pins, {"lxml": "5.4.0", "zope-event": "6.2", "extra": "1"})
        self.assertEqual([line.split()[0] for line in lines], ["lxml"])


if __name__ == "__main__":
    unittest.main()
