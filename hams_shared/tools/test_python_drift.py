#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
import contextlib
import io
import os
import tempfile
import types
import unittest

import python_drift


def distribution(name, version):
    return types.SimpleNamespace(metadata={"Name": name}, version=version)


class TestPythonDrift(unittest.TestCase):
    def test_the_first_copy_on_the_path_is_the_one_listed(self):
        found = python_drift.installed([distribution("Pillow_x", "13"), distribution("pillow-x", "11"), distribution(None, "1")])
        self.assertEqual(found, {"pillow-x": "13"})

    def test_differences(self):
        lines = python_drift.differences({"a": "1", "b": "2", "c": "3"}, {"a": "1", "b": "9", "d": "4"})
        self.assertEqual([line.split()[0] for line in lines], ["b", "c", "d"])

    def test_compare_with_a_saved_list_exits_1_on_drift(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "there")
            with open(path, "w", encoding="utf-8") as handle:
                handle.write("no-such-package==1\n")
            with contextlib.redirect_stdout(io.StringIO()) as out:
                status = python_drift.main(["compare", "--file", path])
        self.assertEqual(status, 1)
        self.assertIn("no-such-package", out.getvalue())

    def test_the_remote_list_is_this_file_on_stdin(self):
        seen = {}

        def run(command, **kwargs):
            seen.update(command=command, source=kwargs["input"])
            return types.SimpleNamespace(returncode=0, stdout=b"a==1\n", stderr=b"")

        self.assertEqual(python_drift.remote_list("host", "ssh -i key", run), "a==1\n")
        self.assertEqual(seen["command"], ["ssh", "-i", "key", "host", "/usr/bin/python3 -s - list"])
        self.assertIn(b"def installed", seen["source"])


if __name__ == "__main__":
    unittest.main()
