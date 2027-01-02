#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""
Tests for check_layers.py, the layering check, on small throwaway trees (no cargo).

Tests [@ANCHOR: check_layers:strip]
Tests [@ANCHOR: check_layers:match_brace]
Tests [@ANCHOR: check_layers:test_regions]
Tests [@ANCHOR: check_layers:load_tree]
Tests [@ANCHOR: check_layers:top_modules]
Tests [@ANCHOR: check_layers:production_refs]
Tests [@ANCHOR: check_layers:member_crates]
Tests [@ANCHOR: check_layers:path_reaches]
Tests [@ANCHOR: check_layers:rust_graph]
Tests [@ANCHOR: check_layers:file_graph]
Tests [@ANCHOR: check_layers:analyse]
Tests [@ANCHOR: check_layers:base_state]
Tests [@ANCHOR: check_layers:renamed_units]
Tests [@ANCHOR: check_layers:added_lines]
Tests [@ANCHOR: check_layers:find_programs]
"""

import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.realpath(__file__))
sys.path.insert(0, HERE)

import check_layers as layering  # noqa: E402

RELAY = "daemons/hams_local_relay"

MAIN = """
mod low;
mod high;
#[cfg(test)]
mod low_tests;
#[cfg(test)]
mod tests {
    use crate::high;
}
use relay_leaf::{moved};
pub(crate) struct State;
fn main() { high::run(); }
"""

LOW = """
// crate::high::in_a_comment
/* /* nested */ crate::high::x */
const TEXT: &str = "crate::high::in_a_string { ";
const RAW: &str = r#"crate::high::raw " quote"#;
const BRACE: char = '{';
pub fn run(_: &crate::State) { crate::moved::go(); }
#[cfg(test)]
mod tests {
    use crate::high;
}
"""


class TreeCase(unittest.TestCase):
    def setUp(self):
        self.repo = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.repo, True)
        self.write("Cargo.toml", "[package]\nname = 'hams_local_relay'\n")
        self.write("src/main.rs", MAIN)
        self.write("src/low.rs", LOW)
        self.write("src/high.rs", "pub fn run() { crate::low::run(&crate::State); }\n")
        self.write("src/low_tests.rs", "use crate::high;\n")
        self.write("leaf/Cargo.toml", "[package]\nname = 'relay_leaf'\n")
        self.write("leaf/src/lib.rs", "pub mod moved;\n")
        self.write("leaf/src/moved.rs", "pub fn go() {}\n")
        self.layers = {
            "root": "hams_local_relay",
            "tiers": {"relay_leaf": 1, "relay_low": 2, "hams_local_relay": 8},
            "modules": {"low": "relay_low", "high": "hams_local_relay"},
            "baseline": ["low -> (main)"],
        }
        self.save()

    def write(self, relative, text, program=RELAY):
        path = os.path.join(self.repo, program, relative)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(text)

    def save(self):
        self.write("docs/layers.json", json.dumps(self.layers))

    def git(self, *arguments):
        subprocess.run(["git", "-C", self.repo, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.hooksPath=/dev/null", *arguments],
                       check=True, capture_output=True)

    def commit_as_main(self):
        self.git("init", "-q")
        self.git("add", "-A")
        self.git("commit", "-qm", "base")
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")

    def run_check(self, *flags):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = layering.main([self.repo, *flags])
        return code, out.getvalue()


class RustTests(TreeCase):
    def test_passes_on_the_baseline_and_ignores_comments_strings_and_tests(self):
        code, out = self.run_check()
        self.assertEqual((code, "1 upward edges, 0 problem(s)" in out), (0, True), out)
        self.assertIn("relay_leaf 100%", out)
        self.assertIn("hams_local_relay: low -> (main)", self.run_check("--edges")[1])

    def test_a_new_upward_edge_fails(self):
        self.write("src/low.rs", LOW + "fn f() { super::high::run(); }\n")
        code, out = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("new upward edge low -> high", out)

    def test_an_edge_to_a_member_crate_of_the_same_tier_fails(self):
        self.layers["tiers"]["relay_leaf"] = 2
        self.save()
        self.assertIn("new upward edge low -> relay_leaf", self.run_check()[1])

    def test_a_gone_baseline_edge_and_entry_fail_until_shrunk(self):
        self.layers["baseline"].append("low -> high")
        self.layers["modules"]["gone"] = "relay_low"
        self.save()
        code, out = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("baseline edge low -> high no longer exists: delete the line", out)
        self.assertIn("lists `gone`", out)
        self.assertEqual(self.run_check("--shrink")[0], 0)

    def test_shrink_never_adds_an_edge(self):
        self.write("src/low.rs", LOW + "fn f() { crate::high::run(); }\n")
        self.assertEqual(self.run_check("--shrink")[0], 1)

    def test_a_module_needs_an_entry_but_a_test_module_does_not(self):
        del self.layers["modules"]["high"]
        self.save()
        out = self.run_check()[1]
        self.assertIn("module `high` has no entry", out)
        self.assertNotIn("low_tests", out)

    def test_a_source_file_outside_the_module_tree_must_be_listed(self):
        self.write("src/bin/tool.rs", "fn main() {}\n")
        self.assertIn("src/bin/tool.rs is in no module and not listed", self.run_check()[1])
        self.layers["files"] = {"src/bin/": "hams_local_relay"}
        self.save()
        self.assertEqual(self.run_check()[0], 0)

    def test_a_crate_must_have_a_tier_and_depend_only_downward(self):
        self.write("other/Cargo.toml", "[package]\nname = 'relay_other'\n[dependencies]\nrelay_leaf = { path = '../leaf' }\n")
        self.write("other/src/lib.rs", "")
        self.assertIn("`relay_other` has no entry", self.run_check()[1])
        self.layers["tiers"]["relay_other"] = 1
        self.save()
        self.assertIn("which is not lower", self.run_check()[1])

    def test_a_path_attribute_into_a_member_crate_and_a_dangling_fuzz_path_fail(self):
        self.write("src/bin/tool.rs", '#[path = "../../leaf/src/moved.rs"]\nmod moved;\n')
        self.write("fuzz/fuzz_targets/t.rs", '#[path = "../../src/nothing.rs"]\nmod nothing;\n')
        out = self.run_check()[1]
        self.assertIn("reaches into relay_leaf's src/", out)
        self.assertIn("#[path] names no file", out)

    def test_a_repository_with_no_layers_file_has_nothing_to_check(self):
        os.remove(os.path.join(self.repo, RELAY, "docs", "layers.json"))
        self.assertEqual(self.run_check()[0], 0)


class TargetTests(TreeCase):
    """check_layers.py on a target it cannot check says so instead of passing."""

    def test_a_missing_or_non_directory_repository_is_not_a_pass(self):
        for target in (os.path.join(self.repo, "nothing"), os.path.join(self.repo, RELAY, "docs", "layers.json")):
            with self.subTest(target=target), contextlib.redirect_stderr(io.StringIO()) as err:
                with self.assertRaises(SystemExit) as raised:
                    layering.main([target])
                self.assertEqual(raised.exception.code, 2)
                self.assertIn("this is not a pass", err.getvalue())


class BaseTests(TreeCase):
    """The baseline against origin/main's copy: a change may not add a line."""

    def setUp(self):
        super().setUp()
        self.commit_as_main()

    def add_edge_and_line(self):
        self.write("src/low.rs", LOW + "fn f() { crate::high::run(); }\n")
        self.layers["baseline"].append("low -> high")
        self.save()

    def test_an_unchanged_baseline_passes(self):
        code, out = self.run_check()
        self.assertEqual((code, "history" in out), (0, False), out)

    def test_an_added_line_fails_even_though_its_edge_exists(self):
        self.add_edge_and_line()
        code, out = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("baseline line `low -> high` is not in origin/main", out)

    def test_an_added_line_still_fails_once_committed(self):
        self.add_edge_and_line()
        self.git("commit", "-qam", "grow")
        self.assertEqual(self.run_check()[0], 1)

    def test_a_line_renamed_by_a_git_move_passes(self):
        self.git("mv", f"{RELAY}/src/low.rs", f"{RELAY}/src/bottom.rs")
        self.write("src/main.rs", MAIN.replace("mod low;", "mod bottom;"))
        self.layers["modules"] = {"bottom": "relay_low", "high": "hams_local_relay"}
        self.layers["baseline"] = ["bottom -> (main)"]
        self.save()
        code, out = self.run_check()
        self.assertEqual(code, 0, out)

    def test_a_rename_without_a_git_move_fails(self):
        self.write("src/bottom.rs", "pub fn other(_: &crate::State) {}\n")
        os.remove(os.path.join(self.repo, RELAY, "src/low.rs"))
        self.write("src/main.rs", MAIN.replace("mod low;", "mod bottom;"))
        self.layers["modules"] = {"bottom": "relay_low", "high": "hams_local_relay"}
        self.layers["baseline"] = ["bottom -> (main)"]
        self.save()
        self.git("add", "-A")
        self.assertIn("`bottom -> (main)` is not in origin/main", self.run_check()[1])

    def test_an_edge_to_a_module_moved_into_a_member_crate_is_the_same_line(self):
        self.layers["tiers"]["relay_leaf"] = 3
        self.layers["baseline"] = ["low -> (main)", "low -> relay_leaf"]
        renames = {f"{RELAY}/src/moved.rs": f"{RELAY}/leaf/src/moved.rs"}
        self.assertEqual(layering.renamed_units(RELAY, "rust", renames), {"moved": "member:leaf"})
        program = os.path.join(self.repo, RELAY)
        old = dict(self.layers, baseline=["low -> (main)", "low -> moved"])
        self.write("docs/layers.json", json.dumps(old))
        self.git("commit", "-qam", "old")
        base = subprocess.run(["git", "-C", self.repo, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
        self.assertEqual(layering.added_lines(self.repo, program, self.layers, (base, renames)), [])

    def test_a_glob_reexport_of_a_member_crates_module_names_nothing(self):
        root = layering.strip("pub(crate) use relay_leaf::moved::*;\nuse relay_leaf::{other, deep::{self, *}};\n")
        self.assertEqual(layering.reexports(root), {"other": "relay_leaf"})
        self.write("src/main.rs", MAIN + "pub(crate) use relay_leaf::moved::*;\n")
        self.assertEqual(self.run_check()[0], 0)

    def test_removing_the_file_with_lines_left_fails(self):
        os.remove(os.path.join(self.repo, RELAY, "docs", "layers.json"))
        self.assertIn("is gone while its baseline still had lines", self.run_check()[1])

    def test_a_new_program_may_bring_its_baseline(self):
        self.write("main.py", "import os\n", program="tool")
        self.write("docs/layers.json", json.dumps({"language": "python", "tiers": {"a": 0}, "modules": {"main.py": "a"}, "baseline": []}),
                   program="tool")
        code, out = self.run_check()
        self.assertEqual(code, 0, out)


class OtherLanguageTests(TreeCase):
    def program(self, language, files, modules):
        os.remove(os.path.join(self.repo, RELAY, "docs", "layers.json"))
        for name, text in files.items():
            self.write(name, text, program="app")
        self.write("docs/layers.json", json.dumps({"language": language, "tiers": {"base": 0, "top": 1}, "modules": modules, "baseline": []}),
                   program="app")
        return self.run_check()

    def test_python_upward_import_and_unlisted_file(self):
        code, out = self.program("python", {
            "util/a.py": "from .. import app\n", "util/b.py": "from . import a\n", "app.py": "import util.b\n",
            "stray.py": "", "test_app.py": "import app\n"}, {"util/": "base", "app.py": "top"})
        self.assertEqual(code, 1)
        self.assertIn("new upward edge util/a.py -> app.py", out)
        self.assertIn("source file stray.py is not listed", out)
        self.assertNotIn("test_app", out)
        self.assertIn("1 upward edges", out)

    def test_javascript_upward_import_but_not_a_commented_one(self):
        code, out = self.program("javascript", {
            "core/a.js": "// import x from '../app.js'\nimport { y } from '../app.js';\n", "app.js": "import './core/a.js';\n"},
            {"core/": "base", "app.js": "top"})
        self.assertEqual(code, 1)
        self.assertIn("new upward edge core/a.js -> app.js", out)
        self.assertIn("1 upward edges", out)


class LibraryAndWorkspaceTests(unittest.TestCase):
    # Tests [@ANCHOR: check_layers:load_tree]
    # Tests [@ANCHOR: check_layers:rust_graph]
    def setUp(self):
        self.program = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.program, True)

    def write(self, relative, text):
        path = os.path.join(self.program, relative)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(text)

    def test_a_library_is_read_from_lib_rs(self):
        self.write("src/lib.rs", "pub mod low;\npub mod high;\n")
        self.write("src/low.rs", "use crate::high;\n")
        self.write("src/high.rs", "")
        layers = {"root": "api", "entry": "lib.rs", "tiers": {"base": 0, "top": 1, "api": 2},
                  "modules": {"low": "base", "high": "top"}, "baseline": []}
        problems, upward, _stale, _rebuilt = layering.analyse(self.program, layers)
        self.assertEqual(upward, {"low -> high"})
        self.assertEqual(len(problems), 1, problems)

    def test_a_workspace_is_its_crates_and_a_dev_dependency_is_not_one(self):
        self.write("crates/a/Cargo.toml", "[package]\nname = 'a'\n[dev-dependencies]\nb = {path = '../b'}\n")
        self.write("crates/a/src/lib.rs", "")
        self.write("crates/b/Cargo.toml", "[package]\nname = 'b'\n[dependencies]\na = {path = '../a'}\n")
        self.write("crates/b/src/lib.rs", "")
        layers = {"root": "", "members_dir": "crates", "tiers": {"a": 0, "b": 1}, "modules": {}, "baseline": []}
        self.assertEqual(layering.analyse(self.program, layers)[0], [])
        layers["tiers"] = {"a": 1, "b": 0}
        self.assertIn("crate `b` (tier 0) depends on `a`", layering.analyse(self.program, layers)[0][0])
        del layers["tiers"]["b"]
        self.assertIn("member crate `b` has no entry", layering.analyse(self.program, layers)[0][0])


if __name__ == "__main__":
    unittest.main()
