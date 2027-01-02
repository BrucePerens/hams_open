#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
import os
import subprocess
import tempfile
import unittest

import daemon_unit_stage as stage

UNIT = """[Unit]
After=rabbitmq-server.service
Requires=rabbitmq-server.service
ConditionPathExists=/nonexistent/config
[Service]
User=someone
ReadWritePaths=/var/lib/one -/var/lib/optional
LoadCredential=band.key:/etc/band.key
ExecStartPre=/usr/bin/python3 /opt/hams/daemons/x/main.py --start-test
ExecStart=/usr/bin/python3 /opt/hams/daemons/x/main.py \\
    $DAEMON_ARGS
"""


class TestDaemonUnitStage(unittest.TestCase):
    # Tests [@ANCHOR: daemon_unit_stage:server_units]
    def test_python_daemons_are_checked_and_the_rest_are_listed(self):
        manifest = {"static_files": [
            {"path": "/opt/hams/systemd/x.service", "content": UNIT},
            {"path": "/opt/hams/systemd/b.service", "content": "[Service]\nExecStart=/opt/hams/bin/b --x\n"},
            {"path": "/opt/hams/systemd/x.timer", "content": ""},
        ]}
        checkable, skipped = stage.server_units(manifest)
        self.assertEqual(checkable["x.service"][1], "/opt/hams/daemons/x/main.py")
        self.assertEqual(skipped, {"b.service": "/opt/hams/bin/b --x"})

    # Tests [@ANCHOR: daemon_unit_stage:load_check_dropin]
    def test_the_dropin_replaces_what_runs_and_takes_the_network_away(self):
        text = stage.load_check_dropin(UNIT, "/opt/hams/daemons/x/main.py")
        self.assertIn("PrivateNetwork=yes", text)
        self.assertIn("ExecStartPre=\n", text)
        self.assertIn("ExecStart=/usr/bin/python3 %s /opt/hams/daemons/x/main.py /var/lib/one\n" % stage.LOAD_CHECK_PATH, text)
        self.assertNotIn("User=", text)

    # Tests [@ANCHOR: daemon_unit_stage:without_dependencies]
    def test_dependencies_are_left_out_and_the_sandbox_is_kept(self):
        text = stage.without_dependencies(UNIT)
        self.assertNotIn("Requires=", text)
        self.assertNotIn("After=", text)
        self.assertIn("ReadWritePaths=/var/lib/one", text)

    # Tests [@ANCHOR: daemon_unit_stage:placeholder_environment]
    def test_a_missing_environment_file_gets_every_name_of_its_group(self):
        manifest = {"env_groups": {"a.env": ["A_URL", "A_PORT", "A_KEY"]}}
        self.assertEqual(stage.placeholder_environment("/etc/a.env", manifest), "A_URL=http://127.0.0.1:9\nA_PORT=9\nA_KEY=stage\n")

    # Tests [@ANCHOR: daemon_unit_stage:load_check]
    def test_the_load_check_runs_the_top_level_but_not_main(self):
        with tempfile.TemporaryDirectory() as directory:
            check, script = os.path.join(directory, "check.py"), os.path.join(directory, "daemon.py")
            with open(check, "w", encoding="utf-8") as handle:
                handle.write(stage.LOAD_CHECK)
            with open(script, "w", encoding="utf-8") as handle:
                handle.write("print('top')\nif __name__ == '__main__':\n    print('main')\n")
            done = subprocess.run(["/usr/bin/python3", check, script], capture_output=True, text=True, check=True)
        self.assertEqual(done.stdout, "top\nload check ok\n")

    # Tests [@ANCHOR: daemon_unit_stage:check_units]
    def test_a_unit_that_does_not_start_is_a_problem_with_its_log(self):
        def run(command, **_kwargs):
            failed = command[:2] == ["systemctl", "start"]
            return subprocess.CompletedProcess(command, int(failed), "ImportError: nope" if command[0] == "journalctl" else "", "")

        with tempfile.TemporaryDirectory() as directory:
            problems = stage.check_units({"x.service": ("[Service]\n", "/opt/hams/x.py")}, run, directory, lambda _text: None)
        self.assertEqual(problems, ["daemon unit x.service: ImportError: nope"])


if __name__ == "__main__":
    unittest.main()
