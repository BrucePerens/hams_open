#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""
The relay's layering check: keeps the module tangle of daemons/hams_local_relay from growing while it is split into crates
(hams_com docs/proposals/RELAY_MODULARIZATION.md, section 8). Reads source text only: no cargo, a few seconds.

    check_relay_layers.py REPO_ROOT              check against daemons/hams_local_relay/docs/layers.json (no file: nothing to check)
    check_relay_layers.py REPO_ROOT --shrink     drop from that file the baseline edges and module entries that no longer exist
    check_relay_layers.py REPO_ROOT --edges      print today's upward edges, one "from -> to" per line

layers.json holds `tiers` (crate name -> tier), `modules` (every top-level module still in src/ -> the crate it is headed for) and `baseline`
(the upward edges tolerated today). It fails on: a module with no entry or an entry with no module; a new edge from a module to a module (or
member crate) headed for the same or a higher tier; a baseline edge that no longer exists; a member crate that is missing from `tiers` or
depends on a relay crate that is not of a lower tier; a `#[path]` attribute that reaches into a member crate's src/ from outside it (or, in
fuzz/, names no file).

A dependency is a `crate::`, `super::` or `self::` path (in main.rs also a bare `module::` path, and anywhere a `relay_x::` path) in production
code: comments, strings and `#[cfg(test)]` items are removed first.
"""

import bisect
import json
import os
import re
import sys

try:
    import tomllib
except ImportError:  # Python before 3.11: run_linters' other checks still run; this one says it cannot
    tomllib = None

RELAY_REL = os.path.join("daemons", "hams_local_relay")
LAYERS_REL = os.path.join(RELAY_REL, "docs", "layers.json")
APP = "hams_local_relay"
ROOT = "(main)"  # items defined in main.rs itself: they belong to the application
DEPENDENCY_TABLES = ("dependencies", "dev-dependencies", "build-dependencies")

# A comment, a string (plain, byte or raw) or a character literal may start here.
SPECIAL = re.compile(r'//|/\*|"|\'|(?<![A-Za-z0-9_])(?:b?r#*"|b")')
MOD_DECL = re.compile(r"\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*([;{])")
PATH_ATTR = re.compile(r'#\[path\s*=\s*"([^"]*)"\]')
ATTR_RUN = re.compile(r"((?:#\[[^\n]*\]\s*)+)(?:pub(?:\([^)]*\))?\s*)?$")
CRATE_USE = re.compile(r"\buse\s+(relay_[a-z0-9_]+)\s*::")
PATHREF = re.compile(r"\b(crate|super|self)\s*::")
IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
CRATE_REF = re.compile(r"(?<![A-Za-z0-9_:])(relay_[a-z0-9_]+)\s*::")


# [@ANCHOR: check_relay_layers:strip]
def strip(src):
    """Replace comments and string/char literal contents with spaces, keep newlines."""
    out = []
    i, n = 0, len(src)
    while i < n:
        # Copy whole runs that cannot start a comment or a literal (a character at a time took most of the check's run time).
        special = SPECIAL.search(src, i)
        if special is None:
            out.append(src[i:])
            break
        out.append(src[i:special.start()])
        i = special.start()
        c = src[i]
        two = src[i:i + 2]
        if two == "//":
            j = src.find("\n", i)
            j = n if j < 0 else j
            out.append(" " * (j - i)); i = j
        elif two == "/*":
            depth, j = 1, i + 2
            while j < n and depth:
                if src[j:j + 2] == "/*": depth += 1; j += 2
                elif src[j:j + 2] == "*/": depth -= 1; j += 2
                else: j += 1
            out.append("".join(ch if ch == "\n" else " " for ch in src[i:j])); i = j
        elif c == '"' or (c in "rb" and re.match(r'(b?r#*"|b")', src[i:i + 12]) and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_"))):
            m = re.match(r'(b?r(#*)"|b?")', src[i:i + 12])
            if m.group(2) is not None and m.group(1).lstrip("b").startswith("r"):
                end = '"' + m.group(2)
                j = src.find(end, i + len(m.group(1)))
                j = n if j < 0 else j + len(end)
            else:
                j = i + len(m.group(1))
                while j < n and src[j] != '"':
                    j += 2 if src[j] == "\\" else 1
                j += 1
            out.append('"' + "".join(ch if ch == "\n" else " " for ch in src[i + 1:j - 1]) + '"'); i = j
        elif c == "'":
            m = re.match(r"'(\\.[^']*|[^\\'])'", src[i:i + 12])
            if m:
                out.append("'" + " " * (len(m.group(0)) - 2) + "'"); i += len(m.group(0))
            else:
                out.append(c); i += 1
        else:
            out.append(c); i += 1
    return "".join(out)


# [@ANCHOR: check_relay_layers:match_brace]
def match_brace(s, i):
    """s[i] == '{' -> index after matching '}'."""
    depth = 0
    n = len(s)
    while i < n:
        if s[i] == "{": depth += 1
        elif s[i] == "}":
            depth -= 1
            if depth == 0: return i + 1
        i += 1
    return n


def skip_attr(s, i):
    """s[i:i+2]=='#[' -> index after the matching ']'."""
    depth = 0
    while i < len(s):
        if s[i] == "[": depth += 1
        elif s[i] == "]":
            depth -= 1
            if depth == 0: return i + 1
        i += 1
    return i


def item_end(s, i):
    """End of the item starting at i: first ';' or matched '{...}' at depth 0 (parens/brackets tracked)."""
    depth = 0
    n = len(s)
    while i < n:
        c = s[i]
        if c in "([": depth += 1
        elif c in ")]": depth -= 1
        elif c == ";" and depth == 0: return i + 1
        elif c == "{" and depth == 0: return match_brace(s, i)
        i += 1
    return n


CFG_TEST = re.compile(r"#\[cfg\((?:test|all\([^\]]*\btest\b[^\]]*\)|any\(test[^\]]*\))\)\]")


# [@ANCHOR: check_relay_layers:test_regions]
def test_regions(s):
    regs = []
    for m in CFG_TEST.finditer(s):
        if "not(test" in m.group(0): continue
        i = m.end()
        while True:
            while i < len(s) and s[i].isspace(): i += 1
            if s[i:i + 2] == "#[": i = skip_attr(s, i)
            else: break
        regs.append((m.start(), item_end(s, i)))
    return regs


# A comment, a string (plain, byte or raw) or a character literal may start here.
SPECIAL = re.compile(r'//|/\*|"|\'|(?<![A-Za-z0-9_])(?:b?r#*"|b")')
MOD_DECL = re.compile(r"\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*([;{])")
PATH_ATTR = re.compile(r'#\[path\s*=\s*"([^"]*)"\]')


def expand(s, i):
    """Parse a use-tree/path starting at s[i]; return (list of segment-lists, end index)."""
    n = len(s)
    while i < n and s[i].isspace(): i += 1
    if i < n and s[i] == "{":
        end = match_brace(s, i)
        res = []
        j = i + 1
        while j < end - 1:
            sub, j2 = expand(s, j)
            res.extend(sub)
            j = j2
            while j < end - 1 and s[j] != ",":
                j += 1
            j += 1
        return res, end
    if i < n and s[i] == "*":
        return [["*"]], i + 1
    m = IDENT.match(s, i)
    if not m: return [[]], i
    seg = m.group(0)
    j = m.end()
    k = j
    while k < n and s[k].isspace(): k += 1
    if s[k:k + 2] == "::":
        k += 2
        # turbofish / generic: stop
        kk = k
        while kk < n and s[kk].isspace(): kk += 1
        if kk < n and s[kk] == "<":
            return [[seg]], j
        sub, e = expand(s, k)
        return [[seg] + x for x in sub], e
    return [[seg]], j


def _read(path):
    with open(path, encoding="utf-8", errors="replace") as handle:
        return handle.read()


# [@ANCHOR: check_relay_layers:load_tree]
def load_tree(src):
    """The module tree of the binary rooted at `src`/main.rs: {relative file: dict(modpath, is_test, text (stripped), tests, inline)}."""
    files = {}

    def load(rel, modpath, is_test, is_dir_owner):
        raw = _read(os.path.join(src, rel))
        text = strip(raw)
        tests = test_regions(text)
        inline = []
        files[rel] = dict(modpath=modpath, is_test=is_test, text=text, tests=tests, inline=inline)
        for match in MOD_DECL.finditer(text):
            name, kind = match.group(1), match.group(2)
            run = ATTR_RUN.search(raw[max(0, match.start() - 400):match.start()])
            attrs = run.group(1) if run else ""
            cfg_test = bool(re.search(r"cfg\((?:test|all\([^\]]*\btest\b)", attrs)) and "not(test" not in attrs
            child_test = (is_test or cfg_test or name.endswith("_tests") or name in ("tests", "test")
                          or any(a <= match.start() < b for a, b in tests))
            if kind == "{":
                inline.append((match.start(), match_brace(text, match.end() - 1), name))
                continue
            base = os.path.dirname(rel)
            stem = os.path.basename(rel)[:-3]
            owner = base if (is_dir_owner or stem in ("mod", "main")) else os.path.join(base, stem)
            attr = PATH_ATTR.search(attrs)
            candidates = ([os.path.normpath(os.path.join(base, attr.group(1)))] if attr
                          else [os.path.join(owner, name + ".rs"), os.path.join(owner, name, "mod.rs")])
            hit = next((c for c in candidates if os.path.exists(os.path.join(src, c))), None)
            if hit and hit not in files:
                load(hit, modpath + [name], child_test, hit.endswith("mod.rs"))

    load("main.rs", [], False, True)
    return files


# [@ANCHOR: check_relay_layers:top_modules]
def top_modules(files):
    """({production top-level module}, {every top-level module name}) of a load_tree() result."""
    every, production = set(), set()
    for info in files.values():
        if len(info["modpath"]) == 1:
            every.add(info["modpath"][0])
            if not info["is_test"]:
                production.add(info["modpath"][0])
    root = files["main.rs"]
    for start, _end, name in root["inline"]:
        every.add(name)
        if not (name.endswith("_tests") or name in ("tests", "test") or any(a <= start < b for a, b in root["tests"])):
            production.add(name)
    return production, every


def reexports(root_text):
    """{name: member crate} for every `use relay_x::name` / `use relay_x::{name, ...}` in main.rs: the modules that moved out, as the
    rest of src/ still names them (`crate::name`)."""
    found = {}
    for match in CRATE_USE.finditer(root_text):
        paths, _end = expand(root_text, match.end())
        for path in paths:
            if path and path[0] not in ("*", "self"):
                found[path[-1]] = match.group(1)
    return found


# [@ANCHOR: check_relay_layers:production_refs]
def production_refs(files, members):
    """The set of (top module, target) pairs in production code. `target` is another top-level module of src/, ROOT, or a member crate."""
    _production, every = top_modules(files)
    moved = reexports(files["main.rs"]["text"])
    names = sorted(every | set(moved), key=len, reverse=True)
    bare = re.compile(r"(?<![A-Za-z0-9_:])(" + "|".join(names) + r")\s*::") if names else None
    found = set()

    def add(source, name):
        if name in every:
            target = name
        elif name in moved:
            target = moved[name]
        elif name == "*":
            return
        else:
            target = ROOT
        if target != source:
            found.add((source, target))

    for info in files.values():
        if info["is_test"]:
            continue
        text = info["text"]
        top = info["modpath"][0] if info["modpath"] else ROOT

        def in_test(position):
            return any(a <= position < b for a, b in info["tests"])

        for match in PATHREF.finditer(text):
            if (match.start() and text[match.start() - 1] in "_$") or in_test(match.start()):
                continue
            keyword = match.group(1)
            here = info["modpath"] + [n for a, b, n in sorted(info["inline"]) if a <= match.start() < b]
            base, at = list(here), match.end()
            if keyword == "crate":
                base = []
            elif keyword == "super":
                base = base[:-1]
                while True:
                    more = re.match(r"\s*super\s*::", text[at:])
                    if not more:
                        break
                    base, at = base[:-1], at + more.end()
            paths, _end = expand(text, at)
            for path in paths:
                full = base + path
                if full:
                    add(top, full[0])
        for match in CRATE_REF.finditer(text):
            if match.group(1) in members and not in_test(match.start()) and top != ROOT:
                # `use relay_x::...` outside main.rs is a dependency of this module on that crate.
                found.add((top, match.group(1)))
        if top == ROOT and bare:
            for match in bare.finditer(text):
                if not in_test(match.start()):
                    add(ROOT, match.group(1))
    return found


# [@ANCHOR: check_relay_layers:member_crates]
def member_crates(relay_dir):
    """{package name: (directory, set of relay crate names it depends on)} for every library crate directly inside the relay directory."""
    found = {}
    for name in sorted(os.listdir(relay_dir)):
        directory = os.path.join(relay_dir, name)
        if os.path.isfile(os.path.join(directory, "Cargo.toml")) and os.path.isfile(os.path.join(directory, "src", "lib.rs")):
            with open(os.path.join(directory, "Cargo.toml"), "rb") as handle:
                manifest = tomllib.load(handle)
            tables = [manifest.get(table, {}) for table in DEPENDENCY_TABLES]
            for target in manifest.get("target", {}).values():
                tables += [target.get(table, {}) for table in DEPENDENCY_TABLES]
            wanted = set()
            for table in tables:
                for key, spec in table.items():
                    package = spec.get("package", key) if isinstance(spec, dict) else key
                    wanted.add(package.replace("-", "_"))
            found[manifest["package"]["name"].replace("-", "_")] = (directory, wanted)
    return {name: (directory, wanted & (set(found) | {APP})) for name, (directory, wanted) in found.items()}


# [@ANCHOR: check_relay_layers:path_reaches]
def path_reaches(relay_dir, members):
    """Problems with `#[path]` attributes: one that reaches into a member crate's src/ from outside it, or (under fuzz/) one naming no file."""
    problems = []
    for top, directories, names in os.walk(relay_dir):
        directories[:] = [d for d in directories if d not in ("target", "node_modules", "vendor", "venv") and not d.startswith(".")]
        for name in names:
            if not name.endswith(".rs"):
                continue
            source = os.path.join(top, name)
            for written in PATH_ATTR.findall(_read(source)):
                hit = os.path.normpath(os.path.join(top, written))
                where = os.path.relpath(source, relay_dir)
                for crate, (directory, _wanted) in members.items():
                    inside = os.path.join(directory, "src") + os.sep
                    if hit.startswith(inside) and not source.startswith(directory + os.sep):
                        problems.append(f"{where}: #[path] reaches into {crate}'s src/ ({written}); depend on the crate instead")
                if where.startswith("fuzz" + os.sep) and not os.path.isfile(hit):
                    problems.append(f"{where}: #[path] names no file ({written})")
    return problems


def _lines(files):
    """{top module: line count, its test lines included}"""
    counted = {}
    for info in files.values():
        top = info["modpath"][0] if info["modpath"] else ROOT
        counted[top] = counted.get(top, 0) + info["text"].count("\n")
    return counted


# [@ANCHOR: check_relay_layers:analyse]
def analyse(relay_dir, layers):
    """(problems, upward edges as "from -> to" strings, stale module entries, {crate: percent of lines rebuilt by an edit in it})."""
    tiers, modules = layers["tiers"], layers["modules"]
    files = load_tree(os.path.join(relay_dir, "src"))
    members = member_crates(relay_dir)
    production, every = top_modules(files)
    problems = []
    for name in sorted(production - set(modules)):
        problems.append(f"module `{name}` has no entry in layers.json `modules`: say which crate it is headed for")
    stale = sorted(set(modules) - every)
    for name in stale:
        problems.append(f"layers.json `modules` lists `{name}`, which is not a module of src/ any more: remove it (--shrink)")
    for name, crate in sorted(modules.items()):
        if crate not in tiers:
            problems.append(f"layers.json: module `{name}` is headed for `{crate}`, which has no tier")
    for crate, (_directory, wanted) in sorted(members.items()):
        if crate not in tiers:
            problems.append(f"member crate `{crate}` has no entry in layers.json `tiers`")
            continue
        for other in sorted(wanted):
            if other in tiers and tiers[other] >= tiers[crate]:
                problems.append(f"crate `{crate}` (tier {tiers[crate]}) depends on `{other}` (tier {tiers[other]}), which is not lower")
    home = dict(modules)
    home[ROOT] = APP
    home.update({crate: crate for crate in members})
    upward, uses = set(), {crate: set() for crate in tiers}
    for source, target in production_refs(files, set(members)):
        mine, theirs = home.get(source), home.get(target)
        if mine not in tiers or theirs not in tiers or mine == theirs:
            continue
        if tiers[theirs] >= tiers[mine]:
            upward.add(f"{source} -> {target}")
        else:
            uses[mine].add(theirs)
    for crate, (_directory, wanted) in members.items():
        uses.setdefault(crate, set()).update(wanted)
    baseline = set(layers["baseline"])
    for edge in sorted(upward - baseline):
        source, target = edge.split(" -> ")
        problems.append(f"new upward edge {edge}: {home[source]} (tier {tiers[home[source]]}) may not use {home[target]} (tier {tiers[home[target]]})")
    for edge in sorted(baseline - upward):
        problems.append(f"baseline edge {edge} no longer exists: remove it, so that the list only shrinks (--shrink)")
    problems += path_reaches(relay_dir, members)

    size = {crate: 0 for crate in tiers}
    for name, count in _lines(files).items():
        if home.get(name) in size:
            size[home[name]] += count
    for crate, (directory, _wanted) in members.items():
        if crate in size:
            for top, _directories, names in os.walk(os.path.join(directory, "src")):
                size[crate] += sum(_read(os.path.join(top, n)).count("\n") for n in names if n.endswith(".rs"))
    total = sum(size.values()) or 1
    rebuilt = {}
    for crate in tiers:
        above, todo = {crate}, [crate]
        while todo:
            low = todo.pop()
            for user, used in uses.items():
                if low in used and user not in above:
                    above.add(user)
                    todo.append(user)
        rebuilt[crate] = round(100 * sum(size.get(c, 0) for c in above) / total)
    return problems, upward, stale, rebuilt


def main(argv):
    if len(argv) < 1 or len(argv) > 2 or (len(argv) == 2 and argv[1] not in ("--shrink", "--edges")):
        print(__doc__)
        return 2
    repo = os.path.realpath(argv[0])
    layers_path = os.path.join(repo, LAYERS_REL)
    if not os.path.isfile(layers_path):
        print(f"relay layering: no {LAYERS_REL}, nothing to check")
        return 0
    if tomllib is None:
        print("relay layering: needs Python 3.11 or newer (tomllib)")
        return 1
    layers = json.loads(_read(layers_path))
    relay_dir = os.path.join(repo, RELAY_REL)
    problems, upward, stale, rebuilt = analyse(relay_dir, layers)
    if "--edges" in argv:
        print("\n".join(sorted(upward)))
        return 0
    if "--shrink" in argv:
        layers["baseline"] = sorted(set(layers["baseline"]) & upward)
        for name in stale:
            del layers["modules"][name]
        with open(layers_path, "w", encoding="utf-8") as handle:
            json.dump(layers, handle, indent=1, sort_keys=True)
            handle.write("\n")
        problems, upward, stale, rebuilt = analyse(relay_dir, layers)
    print("share of the relay's lines rebuilt by an edit in: "
          + ", ".join(f"{crate} {rebuilt[crate]}%" for crate in sorted(rebuilt, key=lambda c: (layers["tiers"][c], c))))
    for problem in problems:
        print(f"relay layering: {problem}")
    print(f"relay layering: {len(upward)} upward edges, {len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
