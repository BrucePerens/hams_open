#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""
Cross-file claims: a claim about a fact that spans files (two lists in separate places agree, a list is
complete, a model stands for a piece of code). The claim-file front matter is:

    kind: cross-file
    files: path@sha256:HEX, path#anchor@sha256:HEX, hams_open:path@sha256:HEX
    test: path::test name
    boundary: console, relay
    review_tier: 1

`files` names every file the claim depends on, the test among them. The claim is stale when ANY of them
changes. A path is relative to the claim's repository; `hams_open:` or `hams_com:` reaches the sibling
checkout (HAMS_OPEN_TREE / HAMS_COM_TREE, else the directory beside this repository). `#anchor` narrows
an entry to one anchored item. Hashes ignore comments and formatting where `claim_normalizers.py` knows
the language. `test` is the test that fails when the claim stops being true; this check verifies that
the file holds that name, not that the test is a good one.

`boundary` names the sides of each language or process boundary the fact crosses, or `none`. For every side
named, the body has a line `<side> assumes:` followed by what that side takes on trust from the other, which
no test checks. Keep it apart from what the test does check.

    cross_file_claims.py stamp CLAIM.md --root REPO    write the current hashes into CLAIM.md

check_claims_freshness.py checks these claims and lists the ones a change touches (`--touching`).
"""
import argparse
import hashlib
import os
import re
import sys

import claim_normalizers as cn  # noqa: E402
import verify_anchors as va  # noqa: E402

KIND = "cross-file"
SIBLING_REPOS = ("hams_com", "hams_open", "hams_shared")
FILES_LINE_RE = re.compile(r"^files:.*$", re.MULTILINE)


# [@ANCHOR: cross_file_claims:parse_entries]
def parse_entries(value):
    """`files:` value -> [(repo or "", relative path, anchor or "", recorded hex or "")]."""
    entries = []
    for item in value.split(","):
        item = item.strip()
        if not item:
            continue
        spec, _, recorded = item.partition("@")
        spec, _, anchor = spec.partition("#")
        repo, sep, path = spec.partition(":")
        if not sep or repo not in SIBLING_REPOS:
            repo, path = "", spec
        entries.append((repo, path, anchor, recorded.removeprefix("sha256:")))
    return entries


# [@ANCHOR: cross_file_claims:resolve]
def resolve(repo, path, repo_root):
    """The absolute path of one entry."""
    if not repo:
        return os.path.join(repo_root, path)
    base = os.environ.get(f"{repo.upper()}_TREE") or os.path.join(os.path.dirname(os.path.abspath(repo_root)), repo)
    return os.path.join(base, path)


# [@ANCHOR: cross_file_claims:current_hash]
def current_hash(full_path, anchor, anchor_hashes):
    """The hash of a whole file, or of its anchored item `anchor` (`anchor_hashes(text, path)` gives
    `{name: hex}`). None when the file or the anchor is not there."""
    try:
        with open(full_path, "r", encoding="utf-8") as handle:
            text = handle.read()
    except (OSError, UnicodeDecodeError):
        return None
    if anchor:
        return anchor_hashes(text, full_path).get(va._clean(anchor))
    language = cn.language_for_path(full_path)
    if language is not None:
        try:
            return cn.normalized_hash(text, language)
        except (cn.NormalizeError, SyntaxError):
            pass  # an unparsable file is still hashed, as its raw text
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _label(repo, path, anchor):
    return (f"{repo}:" if repo else "") + path + (f"#{anchor}" if anchor else "")


# [@ANCHOR: cross_file_claims:boundary_problems]
def boundary_problems(fields, content):
    """A missing `boundary:`, or a named side with no `<side> assumes:` line followed by text."""
    boundary = fields.get("boundary", "")
    if not boundary:
        return ["a cross-file claim needs 'boundary:' (the sides it crosses, or 'none')"]
    if boundary == "none":
        return []
    missing = []
    for side in (part.strip() for part in boundary.split(",")):
        if not re.search(rf"^{re.escape(side)} assumes:[ \t]*\n?[ \t]*\S", content, re.MULTILINE):
            missing.append(f"no '{side} assumes:' list: say what {side} takes on trust across the boundary")
    return missing


# [@ANCHOR: cross_file_claims:problems]
def problems(fields, content, repo_root, anchor_hashes):
    """Every reason this cross-file claim is not fresh, as a list of strings."""
    entries = parse_entries(fields.get("files", ""))
    test_path, sep, test_name = fields.get("test", "").partition("::")
    if len(entries) < 2 or not sep:
        return ["a cross-file claim needs 'files:' with at least two entries and 'test: path::name'"]
    found = boundary_problems(fields, content)
    tests = [(repo, path) for repo, path, _a, _h in entries if _label(repo, path, "") == test_path]
    if not tests:
        found.append(f"the test file {test_path} is not named in 'files:'")
    else:
        try:
            with open(resolve(*tests[0], repo_root), "r", encoding="utf-8") as handle:
                if test_name not in handle.read():
                    found.append(f"test '{test_name}' is not in {test_path}: nothing fails when the claim stops being true")
        except (OSError, UnicodeDecodeError):
            found.append(f"test file {test_path} cannot be read")
    for repo, path, anchor, recorded in entries:
        now = current_hash(resolve(repo, path, repo_root), anchor, anchor_hashes)
        label = _label(repo, path, anchor)
        if now is None:
            found.append(f"orphaned claim: {label} not found")
        elif now != recorded:
            found.append(f"code_hash mismatch: {label} changed since this claim was confirmed")
    return found


# [@ANCHOR: cross_file_claims:touches]
def touches(fields, changed):
    """The entries of a cross-file claim among `changed` (repository-relative paths, `hams_open:path`
    for the sibling's)."""
    wanted = set(changed)
    return sorted({_label(repo, path, "") for repo, path, _a, _h in parse_entries(fields.get("files", ""))} & wanted)


# [@ANCHOR: cross_file_claims:stamp]
def stamp(claim_path, repo_root, anchor_hashes):
    """Rewrites the `files:` line of `claim_path` with the current hashes; returns the entries that
    could not be hashed (nothing is written then)."""
    with open(claim_path, "r", encoding="utf-8") as handle:
        text = handle.read()
    line = FILES_LINE_RE.search(text)
    if line is None:
        return ["no 'files:' line"]
    out, missing = [], []
    for repo, path, anchor, _old in parse_entries(line.group(0)[len("files:"):]):
        now = current_hash(resolve(repo, path, repo_root), anchor, anchor_hashes)
        if now is None:
            missing.append(_label(repo, path, anchor))
        out.append(f"{_label(repo, path, anchor)}@sha256:{now}")
    if not missing:
        with open(claim_path, "w", encoding="utf-8") as handle:
            handle.write(text[: line.start()] + "files: " + ", ".join(out) + text[line.end():])
    return missing


def main(argv=None):
    import check_claims_freshness as ccf  # here, not at the top: it imports this module

    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("stamp",))
    parser.add_argument("claim")
    parser.add_argument("--root", default=".")
    args = parser.parse_args(argv)
    missing = stamp(args.claim, os.path.abspath(args.root), ccf.v2_anchor_hashes)
    for item in missing:
        print(f"[!] not found: {item}")
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main())
