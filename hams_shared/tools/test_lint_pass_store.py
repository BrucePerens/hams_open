#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# lint-reads: hams_shared only
import contextlib
import io
import json
import os
import subprocess
import tempfile
import unittest
from unittest import mock

import lint_exec
import lint_pass_store
import run_linters


class PassStoreTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.scratch = os.path.realpath(scratch.name)

    def checkout(self, name):
        top = os.path.join(self.scratch, name)
        for path, text in (("mod/a.py", "a\n"), ("mod/notes.md", "n\n"), ("tools/t.py", "t\n")):
            os.makedirs(os.path.dirname(os.path.join(top, path)), exist_ok=True)
            with open(os.path.join(top, path), "w", encoding="utf-8") as handle:
                handle.write(text)
        self.commit(top, "init", "-q")
        return top

    def commit(self, top, *first):
        env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t", GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@t")
        for name in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"):
            env.pop(name, None)
        for args in ([first] if first[0] == "init" else []) + [("add", "-A"), ("commit", "-qm", "x")]:
            subprocess.run(["git", "-C", top, *args], check=True, env=env)

    def key(self, top):
        step = lint_exec.Step("check", argv=["python3", os.path.join(top, "tools", "t.py")], cwd=top, roots=(os.path.join(top, "mod"),),
                              suffixes=frozenset({".py"}))
        return lint_pass_store.step_key(step, lint_pass_store.Content(), [(top, "repo")], os.path.join(top, "tools"), "v")

    def write(self, top, path, text):
        with open(os.path.join(top, path), "w", encoding="utf-8") as handle:
            handle.write(text)

    # [@ANCHOR: test_a_key_is_the_same_in_two_checkouts_and_changes_with_an_input]
    # Tests [@ANCHOR: lint_pass_store:content]
    # Tests [@ANCHOR: lint_pass_store:step_key]
    def test_a_key_is_the_same_in_two_checkouts_and_changes_with_an_input(self):
        one, two = self.checkout("one"), self.checkout("two")
        first = self.key(one)
        self.assertTrue(first)
        self.assertEqual(self.key(two), first)
        self.write(two, "mod/notes.md", "other\n")  # not an input of the step, committed or not
        self.assertEqual(self.key(two), first)
        self.write(two, "mod/a.py", "b\n")
        self.assertIsNone(self.key(two), "uncommitted input")
        self.commit(two, "commit")
        self.assertNotEqual(self.key(two), first)
        self.write(one, "mod/new.py", "n\n")
        self.assertIsNone(self.key(one), "untracked input")
        self.assertIsNone(lint_pass_store.Content().digest(self.scratch, None))

    # [@ANCHOR: test_a_pass_is_stored_and_the_next_run_logs_the_hit]
    # Tests [@ANCHOR: lint_pass_store:record]
    def test_a_pass_is_stored_and_the_next_run_logs_the_hit(self):
        store, log = os.path.join(self.scratch, "store"), os.path.join(self.scratch, "log")
        keys = {"good": "a" * 64, "bad": "b" * 64}
        results = [lint_exec.Result("good", 0, "", 2.0), lint_exec.Result("bad", 1, "", 1.0), lint_exec.Result("unkeyed", 0, "", 1.0)]
        for _ in range(2):
            lint_pass_store.record(keys, results, "hams_com", 3.26, "merge", pass_dir=store, log=log)
        with open(log, encoding="utf-8") as handle:
            lines = [json.loads(line) for line in handle]
        self.assertEqual(lines[0]["waited"], 3.3)
        self.assertEqual([step["hit"] for step in lines[0]["steps"]], [False, False, False])
        self.assertEqual([step["hit"] for step in lines[1]["steps"]], [True, False, False])
        old = os.path.join(store, "aa", "a" * 64)
        os.utime(old, (0, 0))
        lint_pass_store.prune(os.path.dirname(old))
        self.assertFalse(os.path.exists(old))

    # [@ANCHOR: test_a_stored_pass_is_used_only_when_reading_is_switched_on]
    # Tests [@ANCHOR: lint_pass_store:passed]
    def test_a_stored_pass_is_used_only_when_reading_is_switched_on(self):
        store = os.path.join(self.scratch, "store")
        keys = {"good": "a" * 64, "never": "b" * 64}
        lint_pass_store.record({"good": "a" * 64}, [lint_exec.Result("good", 0, "", 1.0)], "r", 0, pass_dir=store,
                               log=os.path.join(self.scratch, "log"))
        on = {"HAMS_LINT_PASS_STORE_READ": "on"}
        self.assertEqual(lint_pass_store.passed(keys, on, store), {"good"})
        self.assertEqual(lint_pass_store.passed(keys, {}, store), set())
        self.assertEqual(lint_pass_store.passed(keys, dict(on, HAMS_LINT_NO_CACHE="1"), store), set())

    # [@ANCHOR: test_a_broken_pass_store_never_fails_a_lint_run]
    # Tests [@ANCHOR: run_linters:pass_store]
    def test_a_broken_pass_store_never_fails_a_lint_run(self):
        with mock.patch.object(lint_pass_store, "keys_for", side_effect=OSError("no")), \
                mock.patch.object(lint_pass_store, "record", side_effect=ValueError("no")), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(run_linters._pass_store_keys([], ("x",), "t"), {})
            run_linters._pass_store_record({}, [], "hams_com", 0)


if __name__ == "__main__":
    unittest.main()
