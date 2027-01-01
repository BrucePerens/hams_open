#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for check_delivery_blocks.py."""
# Tests [@ANCHOR: delivery_blocks:find_programs]
# Tests [@ANCHOR: delivery_blocks:functions]
# Tests [@ANCHOR: delivery_blocks:entries]
# Tests [@ANCHOR: delivery_blocks:parse]
# Tests [@ANCHOR: delivery_blocks:check_program]
# Tests [@ANCHOR: delivery_blocks:main]
import os
import tempfile
import unittest

import check_delivery_blocks as d

SOURCE = """
const AGE_LIMIT: u64 = 3;
pub struct Checked { _sealed: () }
impl Checked {
    // [@RECEIVER]
    // [@ANCHOR: from_port]
    pub fn from_port() -> Checked {
        Checked { _sealed: () }
    }
    #[cfg(test)]
    pub fn for_test() -> Checked {
        Checked { _sealed: () }
    }
}
// [@RECEIVER]
// [@ANCHOR: run]
pub fn run(_checked: &Checked) {}
#[cfg(test)]
mod tests {
    fn helper(_c: &Checked) {}
}
"""

BLOCK = """- [@ANCHOR: app:from_port] A port.

  Delivery:
    late: refuse after AGE_LIMIT [test: src/t_tests.rs::works]
    repeated: accept [test: src/t_tests.rs::works]
    reordered: accept [test: src/t_tests.rs::works]
    after-restart: refuse [test: src/t_tests.rs::works]
    lost: sender-reports [test: src/t_tests.rs::works]
    stop: always-obey [test: src/t_tests.rs::works]
- [@ANCHOR: app:run] Runs.
  Delivery: passes-through
"""


class DeliveryBlocks(unittest.TestCase):
    def program(self, source=SOURCE, doc=BLOCK):
        root = tempfile.mkdtemp()
        self.addCleanup(__import__("shutil").rmtree, root)
        for rel, text in (("docs/delivery.json", '{"checked_types": ["Checked"]}'), ("docs/a.md", doc),
                          ("src/a.rs", source), ("src/t_tests.rs", "fn works() {}\n")):
            os.makedirs(os.path.dirname(os.path.join(root, rel)), exist_ok=True)
            with open(os.path.join(root, rel), "w", encoding="utf-8") as handle:
                handle.write(text)
        return root

    def findings(self, **kwargs):
        return d.check_program(self.program(**kwargs))[0]

    def test_a_complete_program_passes(self):
        root = self.program()
        self.assertEqual(d.check_program(root), ([], []))
        self.assertEqual(d.find_programs(root), [root])
        self.assertEqual(d.main(["x", root]), 0)

    def test_an_unmarked_consumer_and_constructor_are_findings(self):
        found = self.findings(source=SOURCE.replace("// [@RECEIVER]\n", "").replace("    // [@RECEIVER]\n", ""))
        self.assertEqual(len(found), 2, found)

    def test_a_marked_receiver_without_a_block_is_a_finding(self):
        self.assertIn("no Delivery block", self.findings(doc="- [@ANCHOR: app:run] x\n  Delivery: passes-through\n")[0])

    def test_words_limits_tests_and_order_are_checked(self):
        for old, new, expect in (("repeated: accept", "repeated: maybe", "is not one of"),
                                 ("AGE_LIMIT [", "NO_LIMIT [", "no const NO_LIMIT"),
                                 ("t_tests.rs::works]\n    repeated", "t_tests.rs::gone]\n    repeated", "no test gone"),
                                 ("    reordered:", "    sorted:", "line 3")):
            found = self.findings(doc=BLOCK.replace(old, new, 1))
            self.assertTrue(any(expect in f for f in found), (expect, found))

    def test_a_constructor_cannot_pass_through_and_undeclared_is_only_noted(self):
        start = BLOCK.index("  Delivery:\n")
        end = BLOCK.index("- [@ANCHOR: app:run]")
        passing = BLOCK[:start] + "  Delivery: passes-through\n" + BLOCK[end:]
        self.assertIn("cannot pass through", self.findings(doc=passing)[0])
        noted = BLOCK[:start] + "  Delivery: undeclared -- not yet\n" + BLOCK[end:]
        found, notes = d.check_program(self.program(doc=noted))
        self.assertEqual((found, len(notes)), ([], 1))


if __name__ == "__main__":
    unittest.main()
