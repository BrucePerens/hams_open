#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
import subprocess
import unittest

import sandbox_stage


class TestSandboxStage(unittest.TestCase):
    def test_the_dropin_replaces_only_the_command(self):
        text = sandbox_stage.stage_dropin(["/usr/bin/odoo", "--db-filter=%d"])
        self.assertEqual(text, "[Service]\nEnvironmentFile=/opt/hams/stage/stage.env\nExecStart=\nExecStart=/usr/bin/odoo --db-filter=%%d\n")

    def test_a_sandbox_that_holds_has_no_problems(self):
        def holds(command, **_kwargs):
            return subprocess.CompletedProcess(command, 0 if command[-1] in sandbox_stage.MUST_ALLOW else 1)

        self.assertEqual(sandbox_stage.probe_sandbox(holds, main_pid=1), [])

    def test_every_hole_and_every_blocked_path_is_reported(self):
        for status, expected in ((0, sandbox_stage.MUST_REFUSE), (1, sandbox_stage.MUST_ALLOW)):
            problems = sandbox_stage.probe_sandbox(
                lambda command, **_kwargs: subprocess.CompletedProcess(command, status), main_pid=1)
            self.assertEqual(len(problems), len(expected))


if __name__ == "__main__":
    unittest.main()
