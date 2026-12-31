# SPDX-License-Identifier: AGPL-3.0-or-later
"""Cross-file claims: stale when any named file changes, found by the files a change touches."""
import os
import subprocess
import sys

import pytest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import check_claims_freshness as ccf  # noqa: E402
import cross_file_claims as xf  # noqa: E402

A = "// [@ANCHOR: demo:names]\nexport const NAMES = ['a', 'b'];\nexport const OTHER = 1;\n"
B = 'const NAMES: &[&str] = &["a", "b"];\n'
TEST = "test('the lists agree', () => {});\n"
CLAIM = """---
kind: cross-file
files: a.js, sub/b.rs, t.js, hams_open:c.py
test: t.js::the lists agree
boundary: js, rust
review_tier: 1
---
The lists agree.
js assumes: rust reads the names.
rust assumes:
- js sends only these.
"""


@pytest.fixture
def tree(tmp_path, monkeypatch):
    root = tmp_path / "hams_com"
    sibling = tmp_path / "hams_open"
    (root / "sub").mkdir(parents=True)
    (root / "claims").mkdir()
    sibling.mkdir()
    monkeypatch.delenv("HAMS_OPEN_TREE", raising=False)
    for path, text in ((root / "a.js", A), (root / "sub" / "b.rs", B), (root / "t.js", TEST), (sibling / "c.py", "X = 1\n")):
        path.write_text(text, encoding="utf-8")
    claim = root / "claims" / "lists.md"
    claim.write_text(CLAIM, encoding="utf-8")
    assert xf.stamp(str(claim), str(root), ccf.v2_anchor_hashes) == []
    for args in (("init", "-q"), ("add", "-A")):
        subprocess.run(["git", "-C", str(root), *args], check=True)
    return root, sibling, claim


def _problems(root):
    return [text for _path, text in ccf.check_claims(str(root))]


# Tests [@ANCHOR: cross_file_claims:problems]
# Tests [@ANCHOR: check_claims_freshness:v2_anchor_hashes]
# Tests [@ANCHOR: cross_file_claims:stamp]
# Tests [@ANCHOR: cross_file_claims:parse_entries]
# Tests [@ANCHOR: cross_file_claims:resolve]
# Tests [@ANCHOR: cross_file_claims:current_hash]
@pytest.mark.parametrize("where,name", [(0, "a.js"), (0, "sub/b.rs"), (0, "t.js"), (1, "c.py")])
def test_a_change_to_any_named_file_makes_the_claim_stale(tree, where, name):
    root, sibling, _claim = tree
    assert _problems(root) == []
    path = (root, sibling)[where] / name
    path.write_text(path.read_text(encoding="utf-8") + ("\nY = 2\n" if name.endswith(".py") else "\nconst Y = 2;\n"), encoding="utf-8")
    found = _problems(root)
    assert len(found) == 1 and name in found[0] and "changed" in found[0]


def test_a_comment_does_not_make_it_stale_and_a_missing_file_orphans_it(tree):
    root, sibling, _claim = tree
    (root / "a.js").write_text("// a remark\n" + A, encoding="utf-8")
    assert _problems(root) == []
    (sibling / "c.py").unlink()
    assert "orphaned" in _problems(root)[0]


def test_an_anchor_entry_ignores_the_rest_of_its_file(tree):
    root, _sibling, claim = tree
    claim.write_text(CLAIM.replace("a.js,", "a.js#demo:names,"), encoding="utf-8")
    assert xf.stamp(str(claim), str(root), ccf.v2_anchor_hashes) == []
    (root / "a.js").write_text(A.replace("OTHER = 1", "OTHER = 2"), encoding="utf-8")
    assert _problems(root) == []
    (root / "a.js").write_text(A.replace("'b'", "'c'"), encoding="utf-8")
    assert "a.js#demo:names" in _problems(root)[0]


def test_a_claim_without_its_test_is_refused(tree):
    root, _sibling, claim = tree
    claim.write_text(claim.read_text(encoding="utf-8").replace("::the lists agree", "::no such test"), encoding="utf-8")
    assert "no such test" in _problems(root)[0]


# Tests [@ANCHOR: cross_file_claims:boundary_problems]
def test_each_side_of_a_boundary_lists_its_assumptions(tree):
    root, _sibling, claim = tree
    good = claim.read_text(encoding="utf-8")
    claim.write_text(good.replace("rust assumes:", "rust:"), encoding="utf-8")
    assert "rust assumes" in _problems(root)[0]
    claim.write_text(good.replace("boundary: js, rust\n", ""), encoding="utf-8")
    assert "boundary" in _problems(root)[0]
    claim.write_text(good.replace("js, rust\n", "none\n"), encoding="utf-8")
    assert _problems(root) == []


# Tests [@ANCHOR: cross_file_claims:touches]
# Tests [@ANCHOR: check_claims_freshness:claims_touching]
def test_a_delta_finds_the_claims_that_name_a_changed_file(tree):
    root, _sibling, _claim = tree
    assert ccf.claims_touching(str(root), ["sub/b.rs", "unrelated.py"]) == [("claims/lists.md", ["sub/b.rs"])]
    assert ccf.claims_touching(str(root), ["hams_open:c.py"]) == [("claims/lists.md", ["hams_open:c.py"])]
    assert ccf.claims_touching(str(root), ["unrelated.py"]) == []
