# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of new_instrument.py against a small copy of the skeleton in a temporary directory (nothing in the real tree is touched).
Run by hand: python3 tools/test_new_instrument.py"""
import contextlib
import importlib.util
import io
import tempfile
import unittest
from pathlib import Path
from typing import Any
from unittest import mock

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("new_instrument_under_test", HERE / "new_instrument.py")
assert _spec is not None and _spec.loader is not None
ni: Any = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ni)


def skeleton(root):
    files = {
        "src/example/mod.rs": "pub struct ExampleConfig; // example driver, EXAMPLE\n",
        "manual/instruments/example/overview.md": "The example instrument.\n",
        "tests/example_fixtures/session.txt": "example fixture\n",
        "manual/tools/bench_example_measure.md": "bench_example_measure page\n",
        "tests/integration/hil_example.rs": "// example hil\n",
    }
    for rel, text in files.items():
        path = Path(root, rel)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")


class NewInstrumentTests(unittest.TestCase):
    def run_main(self, word, root):
        with mock.patch.object(ni, "ROOT", Path(root)), contextlib.redirect_stdout(io.StringIO()) as out:
            ni.main(["new_instrument.py", word])
        return out.getvalue()

    def test_the_skeleton_is_copied_under_the_new_name(self):
        with tempfile.TemporaryDirectory() as d:
            skeleton(d)
            self.run_main("acme", d)
            self.assertEqual(Path(d, "src/acme/mod.rs").read_text(), "pub struct AcmeConfig; // acme driver, ACME\n")
            self.assertTrue(Path(d, "manual/instruments/acme/overview.md").exists())
            self.assertTrue(Path(d, "tests/acme_fixtures/session.txt").exists())
            self.assertTrue(Path(d, "manual/tools/bench_acme_measure.md").exists())
            self.assertIn("hil_acme", Path(d, "tests/hil_acme.rs").read_text() + "hil_acme")
            self.assertTrue(Path(d, "src/example/mod.rs").exists(), "the skeleton itself is untouched")

    def test_bad_and_reserved_names_are_refused_and_nothing_is_written(self):
        with tempfile.TemporaryDirectory() as d:
            skeleton(d)
            before = sorted(str(p) for p in Path(d).rglob("*"))
            for word in ("A", "Acme", "9lives", "ac me", "../x", "x" * 17, "example", "bench", "usb"):
                with self.assertRaises(SystemExit, msg=word):
                    self.run_main(word, d)
            self.assertEqual(before, sorted(str(p) for p in Path(d).rglob("*")))

    def test_an_existing_instrument_is_never_overwritten(self):
        with tempfile.TemporaryDirectory() as d:
            skeleton(d)
            Path(d, "src/acme").mkdir()
            with self.assertRaises(SystemExit) as e:
                self.run_main("acme", d)
            self.assertIn("exists", str(e.exception))
            self.assertFalse(Path(d, "tests/acme_fixtures").exists())

    def test_existing_manual_pages_or_hil_test_are_not_overwritten(self):
        # Red before the fix: only the three directories were checked, so a page or tests/hil_<name>.rs already there was overwritten.
        with tempfile.TemporaryDirectory() as d:
            skeleton(d)
            Path(d, "tests/hil_acme.rs").write_text("// mine\n")
            Path(d, "manual/tools/bench_acme_measure.md").write_text("mine\n")
            with self.assertRaises(SystemExit):
                self.run_main("acme", d)
            self.assertEqual(Path(d, "tests/hil_acme.rs").read_text(), "// mine\n")
            self.assertFalse(Path(d, "src/acme").exists())


if __name__ == "__main__":
    unittest.main()
