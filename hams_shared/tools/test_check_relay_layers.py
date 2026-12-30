#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""
Tests for check_relay_layers.py, the relay's layering check, on a small throwaway relay tree (no cargo).

Tests [@ANCHOR: check_relay_layers:strip]
Tests [@ANCHOR: check_relay_layers:match_brace]
Tests [@ANCHOR: check_relay_layers:test_regions]
Tests [@ANCHOR: check_relay_layers:load_tree]
Tests [@ANCHOR: check_relay_layers:top_modules]
Tests [@ANCHOR: check_relay_layers:production_refs]
Tests [@ANCHOR: check_relay_layers:member_crates]
Tests [@ANCHOR: check_relay_layers:path_reaches]
Tests [@ANCHOR: check_relay_layers:analyse]
"""

import contextlib
import io
import json
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.realpath(__file__))
sys.path.insert(0, HERE)

import check_relay_layers as layering  # noqa: E402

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
            "tiers": {"relay_leaf": 1, "relay_low": 2, "hams_local_relay": 8},
            "modules": {"low": "relay_low", "high": "hams_local_relay"},
            "baseline": ["low -> (main)"],
        }
        self.save()

    def write(self, relative, text):
        path = os.path.join(self.repo, layering.RELAY_REL, relative)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(text)

    def save(self):
        self.write("docs/layers.json", json.dumps(self.layers))

    def run_check(self, *flags):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = layering.main([self.repo, *flags])
        return code, out.getvalue()

    def test_passes_on_the_baseline_and_ignores_comments_strings_and_tests(self):
        code, out = self.run_check()
        self.assertEqual((code, "1 upward edges, 0 problem(s)" in out), (0, True), out)
        self.assertIn("relay_leaf 100%", out)
        self.assertEqual(self.run_check("--edges")[1].split("\n")[0], "low -> (main)")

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
        self.assertIn("baseline edge low -> high no longer exists", out)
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

    def test_no_layers_file_is_nothing_to_check(self):
        os.remove(os.path.join(self.repo, layering.LAYERS_REL))
        self.assertEqual(self.run_check()[0], 0)


if __name__ == "__main__":
    unittest.main()
