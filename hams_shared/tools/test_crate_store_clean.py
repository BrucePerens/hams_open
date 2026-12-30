#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for crate_store_clean.py: the three conditions, each alone keeping an entry, and the cases where nothing is deleted."""
import json
import os
import shutil
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import crate_store  # noqa: E402
import crate_store_clean as clean  # noqa: E402

OLD = time.time() - 3 * 24 * 3600


class CleanTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="crate-store-clean-test-")
        self.addCleanup(self._cleanup)
        self.root = crate_store.store_root({"HAMS_CRATE_STORE": os.path.join(self.tmp, "store")})
        self.tree = os.path.join(self.tmp, "tree")
        self.build = os.path.join(self.tmp, "build")
        os.makedirs(os.path.join(self.tree, "daemon"))
        os.makedirs(os.path.join(self.build, "debug", "deps"))
        self.lock('[[package]]\nname = "kept"\nversion = "1.0.0"\n')
        crate_store._write_atomic(os.path.join(self.root, "builds", "b1"), self.build + "\n")
        self.env = {"HAMS_CRATE_STORE_TREES": self.tree}

    def _cleanup(self):
        for directory, dirs, _files in os.walk(self.tmp):
            for name in dirs:
                os.chmod(os.path.join(directory, name), 0o755)
        shutil.rmtree(self.tmp, ignore_errors=True)

    def lock(self, text):
        with open(os.path.join(self.tree, "daemon", "Cargo.lock"), "w", encoding="utf-8") as handle:
            handle.write("version = 4\n\n" + text)

    def entry(self, name, crate, used=OLD):
        directory = os.path.join(self.root, "objects", name)
        os.makedirs(directory)
        for part, text in (("rlib", "x"), ("meta.json", json.dumps({"source": "/c/registry/src/i/" + crate}))):
            with open(os.path.join(directory, part), "w", encoding="utf-8") as handle:
                handle.write(text)
        mark = os.path.join(self.root, "used", name)
        crate_store._touch(mark)
        os.utime(mark, (used, used))
        os.utime(directory, (OLD, OLD))
        os.chmod(directory, 0o555)
        return directory

    # Tests [@ANCHOR: crate_store_clean:deletable]
    # Tests [@ANCHOR: crate_store_clean:linked_entries]
    # Tests [@ANCHOR: crate_store_clean:needed_crates]
    def test_each_condition_alone_keeps_an_entry_and_only_all_three_allow_deletion(self):
        linked = self.entry("linked", "old-0.1.0")
        os.symlink(os.path.join(linked, "rlib"), os.path.join(self.build, "debug", "deps", "libold.rlib"))
        self.entry("needed", "kept-1.0.0")
        self.entry("recent", "old-0.2.0", used=time.time() - 3600)
        self.entry("free", "old-0.3.0")
        self.assertEqual(clean.deletable(self.root, self.env), ["free"])
        self.assertEqual(clean.deletable(self.root, self.env, now=OLD + clean.GRACE_SECONDS - 60), [], "one minute short of a day unused")

    # Tests [@ANCHOR: crate_store_clean:delete]
    def test_delete_removes_the_entry_and_its_mark_and_leaves_the_others(self):
        self.entry("needed", "kept-1.0.0")
        self.entry("free", "old-0.3.0")
        clean.delete(self.root, clean.deletable(self.root, self.env))
        self.assertEqual(os.listdir(os.path.join(self.root, "objects")), ["needed"])
        self.assertEqual(os.listdir(os.path.join(self.root, "used")), ["needed"])
        self.assertEqual([name for name in os.listdir(os.path.join(self.root, "tmp")) if name.startswith("gone-")], [])

    # Tests [@ANCHOR: crate_store_clean:drop_stale_work_files]
    def test_old_work_files_go_and_recent_ones_and_entries_stay(self):
        self.entry("needed", "kept-1.0.0")
        tmp = os.path.join(self.root, "tmp")
        for name, when in (("hash-old", OLD), ("hash-new", time.time())):
            crate_store._touch(os.path.join(tmp, name))
            os.utime(os.path.join(tmp, name), (when, when))
        half = os.path.join(tmp, "entry-1-1")
        os.makedirs(half)
        crate_store._touch(os.path.join(half, "rlib"))
        os.utime(half, (OLD, OLD))
        self.assertEqual(clean.drop_stale_work_files(self.root), 2)
        self.assertEqual(os.listdir(tmp), ["hash-new"])
        self.assertEqual(os.listdir(os.path.join(self.root, "objects")), ["needed"])

    def test_an_unreadable_registered_directory_means_nothing_is_deleted(self):
        self.entry("free", "old-0.3.0")
        closed = os.path.join(self.build, "debug")
        os.chmod(closed, 0)
        self.addCleanup(os.chmod, closed, 0o755)
        if os.access(closed, os.R_OK):
            self.skipTest("running as a user that permissions do not stop")
        with self.assertRaises(clean.Unreadable):
            clean.deletable(self.root, self.env)

    def test_a_registered_directory_that_is_gone_is_forgotten(self):
        self.entry("free", "old-0.3.0")
        shutil.rmtree(self.build)
        self.assertEqual(clean.deletable(self.root, self.env), ["free"])
        self.assertEqual(os.listdir(os.path.join(self.root, "builds")), [])

    def test_an_unreadable_directory_in_a_tree_stops_the_run_unless_it_is_an_overlay_work_directory(self):
        self.entry("free", "old-0.3.0")
        overlay_work = os.path.join(self.tree, ".wt", "job", "work", "work")
        os.makedirs(overlay_work)
        os.chmod(overlay_work, 0)
        self.addCleanup(os.chmod, overlay_work, 0o755)
        if os.access(overlay_work, os.R_OK):
            self.skipTest("running as a user that permissions do not stop")
        self.assertEqual(clean.deletable(self.root, self.env), ["free"], "the kernel's overlay work directory is passed over")
        closed = os.path.join(self.tree, "checkout")
        os.makedirs(closed)
        os.chmod(closed, 0)
        self.addCleanup(os.chmod, closed, 0o755)
        with self.assertRaises(clean.Unreadable):
            clean.deletable(self.root, self.env)

    def test_the_trees_variable_has_no_default_and_a_missing_tree_stops_the_run(self):
        self.entry("free", "old-0.3.0")
        for env in ({}, {"HAMS_CRATE_STORE_TREES": ""}, {"HAMS_CRATE_STORE_TREES": "relative/dir"}):
            with self.assertRaises(crate_store.StoreError) as caught:
                clean.deletable(self.root, env)
            self.assertIn("HAMS_CRATE_STORE_TREES", str(caught.exception))
        with self.assertRaises(clean.Unreadable):
            clean.deletable(self.root, {"HAMS_CRATE_STORE_TREES": self.tree + os.pathsep + os.path.join(self.tmp, "absent")})


if __name__ == "__main__":
    unittest.main()
