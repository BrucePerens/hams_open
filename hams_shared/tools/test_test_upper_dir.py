#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Where test.py's sandbox overlays write: the configured disk directory, its per-run directories and their sweep."""

import fcntl
import os
import shutil
import tempfile
import unittest
from unittest.mock import MagicMock

import test as runner


class UpperDirTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.none = os.path.join(self.tmp, "no-such-file")

    # Tests [@ANCHOR: test:configured_upper_dir]
    def test_unset_is_none_and_a_bad_directory_is_refused(self):
        self.assertIsNone(runner.configured_upper_dir({}, self.none))
        for bad in ("relative", "/no/such/dir", "/var/tmp", "/"):
            with self.assertRaises(ValueError):
                runner.configured_upper_dir({runner.TEST_UPPER_ENV: bad}, self.none)

    # Tests [@ANCHOR: test:claim_upper_run_dir]
    def test_a_finished_runs_directory_is_swept_and_a_live_one_is_kept(self):
        live, live_held = runner.claim_upper_run_dir(self.tmp)
        self.addCleanup(os.close, live_held)
        dead, dead_held = runner.claim_upper_run_dir(self.tmp)
        os.makedirs(os.path.join(dead, "upper", "home"))
        os.close(dead_held)
        new, new_held = runner.claim_upper_run_dir(self.tmp)
        self.addCleanup(os.close, new_held)
        self.assertTrue(os.path.isdir(live))
        self.assertTrue(os.path.isdir(new))
        self.assertFalse(os.path.exists(dead))
        self.assertFalse(os.path.exists(dead + ".lock"))
        with open(live + ".lock") as handle:
            with self.assertRaises(BlockingIOError):
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)

    # Tests [@ANCHOR: test:mount_upper_root]
    def test_the_run_directory_is_bound_on_the_mount_point_and_unset_stays_on_mnt(self):
        run = MagicMock()
        self.assertEqual(runner.mount_upper_root(None, run=run), "/mnt")
        run.assert_not_called()
        point = os.path.join(self.tmp, "point")
        base = os.path.join(self.tmp, "base")
        os.mkdir(base)
        self.assertEqual(runner.mount_upper_root(base, mount_point=point, run=run), point)
        command = run.call_args[0][0]
        self.assertEqual((command[:2], command[3]), (["mount", "--bind"], point))
        self.assertEqual(os.path.dirname(command[2]), base)


if __name__ == "__main__":
    unittest.main()
