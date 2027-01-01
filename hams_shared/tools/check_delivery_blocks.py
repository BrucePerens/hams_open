#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""
Command receivers declare how they treat late, repeated, reordered, after-restart, lost and stop commands.

    python3 hams_shared/tools/check_delivery_blocks.py <repo_root>

A program opts in with `<program>/docs/delivery.json`: `{"checked_types": ["CheckedCommand"]}`, the types whose value proves a
command was looked at. In each such program's Rust sources (test files and `#[cfg(test)]` items left out):

  - every function that makes such a value (a constructor in the type's `impl`) or takes one as a parameter is marked with a
    `[@RECEIVER]` comment above it;
  - every marked function has an `[@ANCHOR: name]` in the same comment block, and that anchor's documentation entry (a `.md`
    file of the program) carries a `Delivery:` block.

The block (one per entry, or several as `Delivery (label):`):

    Delivery:
      late: refuse after KEY_AGE_LIMIT [test: src/x_tests.rs::a_test]
      repeated: refuse [test: src/x_tests.rs::a_test]
      reordered: refuse [test: src/x_tests.rs::a_test]
      after-restart: refuse [test: src/x_tests.rs::a_test]
      lost: sender-reports [test: src/x_tests.rs::a_test]
      stop: always-obey [test: src/x_tests.rs::a_test]

All six lines, in this order, only the words of `VOCABULARY`; a named limit must be a `const` of the program; a test reference is
a path relative to the program and a test function (or a quoted test title) in that file. Two one-line forms:
`Delivery: passes-through` (a function handed an already checked value, not for a constructor) and
`Delivery: undeclared -- reason` (accepted, and listed on every run).
"""
import json
import os
import re
import sys

import check_target

CONFIG = os.path.join("docs", "delivery.json")
SKIP_DIRS = {".git", "target", "node_modules", "vendor", "venv", "__pycache__"}
MARKER = "[@RECEIVER]"
ANCHOR = re.compile(r"\[@ANCHOR:\s*(?:[\w-]+:)?([\w:.-]+)\]")
KEYS = ("late", "repeated", "reordered", "after-restart", "lost", "stop")
VOCABULARY = {
    "late": ("accept", "refuse", "refuse after NAME"),
    "repeated": ("accept", "refuse"),
    "reordered": ("accept", "refuse"),
    "after-restart": ("accept", "refuse"),
    "lost": ("sender-reports", "sender-silent"),
    "stop": ("always-obey", "not-applicable"),
}
HEADER = re.compile(r"^\s*Delivery(?:\s*\(([\w-]+)\))?:\s*(.*?)\s*$")
LINE = re.compile(r"^\s+([a-z-]+):\s+(.*?)\s+\[test:\s*([^\]\s]+?)::([^\]]+?)\]\s*$")
FN = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+(\w+)")
TEST_FILE = re.compile(r"(^|/)tests?(/|\.rs$)|_tests?\.rs$|_test_support\.rs$")


# [@ANCHOR: delivery_blocks:find_programs]
def find_programs(root):
    """The directories under `root` that hold `docs/delivery.json`."""
    found = []
    for here, dirs, _files in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d not in SKIP_DIRS and not d.startswith("."))
        if os.path.isfile(os.path.join(here, CONFIG)):
            found.append(here)
    return found


def _files(program, suffix):
    for here, dirs, files in os.walk(program):
        dirs[:] = sorted(d for d in dirs if d not in SKIP_DIRS and not d.startswith("."))
        for name in sorted(files):
            if name.endswith(suffix):
                yield os.path.join(here, name)


def _read(path):
    with open(path, encoding="utf-8", errors="replace") as handle:
        return handle.read()


def _signature(lines, i):
    """The signature of the `fn` starting at line `i`, up to its body or `;`, comments removed."""
    out = []
    for line in lines[i:]:
        code = line.split("//", 1)[0]
        out.append(code)
        if "{" in code or code.rstrip().endswith(";"):
            break
    return " ".join(out).split("{", 1)[0]


# [@ANCHOR: delivery_blocks:functions]
def functions(text, types):
    """Each production function of one Rust file that matters: `{"name", "line", "kind", "marked", "anchors"}`, `kind` being
    "constructor" (returns a checked value from the type's `impl`), "consumer" (takes one) or "other" (only marked). Items under
    `#[cfg(test)]` are left out."""
    lines = text.splitlines()
    found, comments, test_only = [], [], False
    depth, impl_depth, skip_above = 0, None, None
    for i, line in enumerate(lines):
        stripped = line.strip()
        code = line.split("//", 1)[0]
        if stripped.startswith("//"):
            comments.append(stripped)
            continue
        if stripped.startswith("#["):
            test_only = test_only or bool(re.match(r"#\[\s*(cfg\(test\)|cfg\(all\(test|test\]|tokio::test)", stripped))
            continue
        match = FN.match(line)
        if match and skip_above is None and not test_only:
            signature = _signature(lines, i)
            params, _, result = signature.partition("->")
            kind = "other"
            if any(re.search(rf":\s*&?(?:'\w+\s+)?(?:\w+::)*{t}\b", params) for t in types):
                kind = "consumer"
            elif impl_depth is not None and any(re.search(rf"\b(Self|{t})\b", result) for t in types) and "self" not in params:
                kind = "constructor"
            marked = any(MARKER in c for c in comments)
            if marked or kind != "other":
                anchors = [a for c in comments for a in ANCHOR.findall(c)]
                found.append({"name": match[1], "line": i + 1, "kind": kind, "marked": marked, "anchors": anchors})
        if any(re.match(rf"\s*impl\s+(?:\w+::)*{t}\s*\{{", code) for t in types):
            impl_depth = depth
        if test_only and skip_above is None and "{" in code:
            skip_above = depth
        depth += code.count("{") - code.count("}")
        if skip_above is not None and depth <= skip_above:
            skip_above = None
        if impl_depth is not None and depth <= impl_depth and "}" in code:
            impl_depth = None
        if stripped:
            comments = []
            if "{" in code or code.rstrip().endswith(";"):
                test_only = False
    return found


# [@ANCHOR: delivery_blocks:entries]
def entries(text):
    """`{anchor: entry text}` of one markdown file. An entry runs from its anchor's line to the next line that carries an anchor or
    a heading, so a block stays with the anchor above it; anchors on one line share it."""
    found, current, body = {}, [], []
    for line in text.splitlines() + ["#"]:
        ids = ANCHOR.findall(line)
        if ids or line.startswith("#"):
            for anchor in current:
                found[anchor] = found.get(anchor, "") + "\n".join(body) + "\n"
            current, body = ids, []
        body.append(line)
    return found


# [@ANCHOR: delivery_blocks:parse]
def parse_blocks(entry):
    """The `Delivery` blocks of one entry: a list of `(label, form, rows, errors)`. `form` is "full", "passes-through" or
    "undeclared"; `rows` maps each key of a full block to `(value, test file, test name)`."""
    lines = entry.splitlines()
    blocks = []
    for i, line in enumerate(lines):
        header = HEADER.match(line)
        if not header:
            continue
        label, rest = header[1] or "", header[2]
        if rest == "passes-through":
            blocks.append((label, "passes-through", {}, []))
            continue
        if re.match(r"undeclared -- \S", rest):
            blocks.append((label, "undeclared", {}, []))
            continue
        rows, errors = {}, []
        if rest:
            errors.append(f"unknown form 'Delivery: {rest}'")
        for n, key in enumerate(KEYS):
            row = LINE.match(lines[i + 1 + n]) if i + 1 + n < len(lines) else None
            if not row or row[1] != key:
                errors.append(f"line {n + 1} of the block must be '{key}: <word> [test: file::name]'")
                break
            value = row[2]
            word = re.sub(r"^refuse after [A-Z][A-Z0-9_]*$", "refuse after NAME", value)
            if word not in VOCABULARY[key]:
                errors.append(f"'{key}: {value}' is not one of: {', '.join(VOCABULARY[key])}")
            rows[key] = (value, row[3], row[4].strip())
        blocks.append((label, "full", rows, errors))
    return blocks


def _test_exists(program, rel, name):
    path = os.path.join(program, rel)
    if not os.path.isfile(path):
        return False
    escaped = re.escape(name)
    return bool(re.search(rf"""\b(?:fn|def|function)\s+{escaped}\b|(['"`]){escaped}\1""", _read(path)))


# [@ANCHOR: delivery_blocks:check_program]
def check_program(program):
    """`(findings, notes)` for one opted-in program."""
    findings, notes = [], []
    try:
        types = json.loads(_read(os.path.join(program, CONFIG)))["checked_types"]
    except (ValueError, KeyError, TypeError):
        return [f"{os.path.join(program, CONFIG)}: needs {{\"checked_types\": [...]}}"], notes
    docs = {}
    for path in _files(program, ".md"):
        for anchor, entry in entries(_read(path)).items():
            docs[anchor] = docs.get(anchor, "") + entry
    constants, marked = set(), []
    for path in _files(program, ".rs"):
        rel = os.path.relpath(path, program)
        text = _read(path)
        constants.update(re.findall(r"\bconst\s+([A-Z][A-Z0-9_]*)\s*:", text))
        if TEST_FILE.search(rel):
            continue
        for function in functions(text, types):
            where = f"{rel}:{function['line']} fn {function['name']}"
            if not function["marked"]:
                findings.append(f"{where} {'makes' if function['kind'] == 'constructor' else 'takes'} a checked command: mark it {MARKER}")
            else:
                marked.append((where, function))
    for where, function in marked:
        if not function["anchors"]:
            findings.append(f"{where} is marked {MARKER} but has no [@ANCHOR: ...] in the same comment")
            continue
        blocks = [b for anchor in function["anchors"] for b in parse_blocks(docs.get(anchor, ""))]
        if not blocks:
            findings.append(f"{where}: the documentation entry of {function['anchors'][0]} has no Delivery block")
        for label, form, rows, errors in blocks:
            tag = f"{where} Delivery{f' ({label})' if label else ''}"
            findings += [f"{tag}: {error}" for error in errors]
            if form == "passes-through" and function["kind"] == "constructor":
                findings.append(f"{tag}: a constructor is a receiver of its own and cannot pass through")
            if form == "undeclared":
                notes.append(f"{tag}: undeclared")
            for key, (value, test_file, test_name) in rows.items():
                if value.startswith("refuse after ") and value.split()[-1] not in constants:
                    findings.append(f"{tag}: {key}: no const {value.split()[-1]} in the program")
                if not _test_exists(program, test_file, test_name):
                    findings.append(f"{tag}: {key}: no test {test_name} in {test_file}")
    return findings, notes


# [@ANCHOR: delivery_blocks:main]
def main(argv):
    """Exit 0 clean (a repository with no opted-in program is clean), 1 findings, 2 bad usage."""
    if len(argv) != 2:
        print("usage: check_delivery_blocks.py <repo_root>", file=sys.stderr)
        return 2
    root = check_target.require_directory(argv[1], "check_delivery_blocks.py")
    findings, notes = [], []
    for program in find_programs(root):
        found, noted = check_program(program)
        name = os.path.relpath(program, root)
        findings += [f"{name}: {f}" for f in found]
        notes += [f"{name}: {n}" for n in noted]
    for note in notes:
        print(f"[note] {note}")
    for finding in findings:
        print(f"[!] {finding}")
    if findings:
        print(f"check_delivery_blocks: {len(findings)} finding(s). The format is in the script's docstring.")
        return 1
    print("check_delivery_blocks: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
