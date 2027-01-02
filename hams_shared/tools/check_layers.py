#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""
The layering check for large programs: keeps a module tangle from growing. Reads source text only, a few seconds, no compiler.

    check_layers.py REPO_ROOT              check every program of the repository that has a docs/layers.json
    check_layers.py REPO_ROOT --shrink     drop from each file the baseline edges and map entries that no longer exist (never adds)
    check_layers.py REPO_ROOT --edges      print today's upward edges, one "program: from -> to" per line

A program is the directory that holds docs/layers.json:

    "language"  "rust" (default), "python" or "javascript"
    "tiers"     {group: tier}. A unit may use only units of a strictly lower tier, or of its own group.
    "modules"   {unit: group}. rust: the top-level modules of src/, by name. python and javascript: a source file, or a directory ("x/").
    "files"     rust only, {file or "dir/": group}: source files of src/ outside the module tree (other binaries).
    "root"      rust only: the group of the program's own crate (what main.rs itself defines).
    "entry"     rust only, optional: the crate root in src/ when it is not main.rs (a library: "lib.rs").
    "members_dir"  rust only, optional: the directory of the member crates (a workspace: "crates"). With no src/ of its own the program
                is only its crates ("modules" is {}), and a dev-dependency is not a dependency.
    "baseline"  the upward edges tolerated today, one line each.

It fails on: a source file or module the map does not list; a map entry that matches nothing; an upward edge that is not in the baseline; a
baseline line whose edge no longer exists (delete the line); a baseline line that origin/main's copy does not have, unless a real git rename
explains it; a program that had a baseline on origin/main and lost its layers.json. rust also fails on a member crate (a direct subdirectory
with src/lib.rs) that is missing from "tiers" or depends on one not lower, and on a `#[path]` attribute reaching into a member crate's src/
(or, under fuzz/, naming no file).

A dependency is read from production code only. rust: `crate::`, `super::`, `self::` paths (in main.rs also bare `module::` paths, anywhere
a member crate's `name::`), with comments, strings and `#[cfg(test)]` items removed. python: `import` statements. javascript: `import`,
`export ... from`, `import()` and `require()` of a relative path.
"""

import ast
import glob
import json
import os
import re
import subprocess
import sys

import check_target

try:
    import tomllib
except ImportError:  # Python before 3.11: run_linters' other checks still run; this one says it cannot
    tomllib = None

LAYERS_NAME = os.path.join("docs", "layers.json")
BASE_REF = "origin/main"
ROOT = "(main)"  # rust: items defined in main.rs itself
SKIP_DIRS = ("target", "node_modules", "vendor", "venv", "__pycache__")
SUFFIXES = {"python": (".py",), "javascript": (".js", ".mjs")}
TEST_FILE = re.compile(r"(^|/)(tests?|test_data|fixtures)/|(^|/)test_[^/]*$|[._-](test|spec)\.[a-z]+$|_tests?\.py$|(^|/)conftest\.py$")
JS_IMPORT = re.compile(r"""(?:\bfrom\s*|\bimport\s*\(?\s*|\brequire\s*\(\s*)["'](\.{1,2}/[^"'\n]+)["']""")
JS_COMMENT = re.compile(r"/\*.*?\*/|^\s*//[^\n]*", re.S | re.M)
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


# [@ANCHOR: check_layers:strip]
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


# [@ANCHOR: check_layers:match_brace]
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


# [@ANCHOR: check_layers:test_regions]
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


# [@ANCHOR: check_layers:load_tree]
def load_tree(src, entry="main.rs"):
    """The module tree of the crate rooted at `src`/`entry`: {relative file: dict(modpath, is_test, text (stripped), tests, inline)}."""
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
            owner = base if (is_dir_owner or stem in ("mod", "main", "lib")) else os.path.join(base, stem)
            attr = PATH_ATTR.search(attrs)
            candidates = ([os.path.normpath(os.path.join(base, attr.group(1)))] if attr
                          else [os.path.join(owner, name + ".rs"), os.path.join(owner, name, "mod.rs")])
            hit = next((c for c in candidates if os.path.exists(os.path.join(src, c))), None)
            if hit and hit not in files:
                load(hit, modpath + [name], child_test, hit.endswith("mod.rs"))

    load(entry, [], False, True)
    return files


def _root_file(files):
    """The load_tree() entry of the crate root."""
    return next(info for info in files.values() if not info["modpath"])


# [@ANCHOR: check_layers:top_modules]
def top_modules(files):
    """({production top-level module}, {every top-level module name}) of a load_tree() result."""
    every, production = set(), set()
    for info in files.values():
        if len(info["modpath"]) == 1:
            every.add(info["modpath"][0])
            if not info["is_test"]:
                production.add(info["modpath"][0])
    root = _root_file(files)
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
            if path and path[-1] not in ("*", "self"):  # a glob names no module; `x::{self}` is covered by its own path
                found[path[-1]] = match.group(1)
    return found


# [@ANCHOR: check_layers:production_refs]
def production_refs(files, members):
    """The set of (top module, target) pairs in production code. `target` is another top-level module of src/, ROOT, or a member crate."""
    _production, every = top_modules(files)
    moved = reexports(_root_file(files)["text"])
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


# [@ANCHOR: check_layers:member_crates]
def member_crates(program, root, tables_read=DEPENDENCY_TABLES):
    """{package name: (directory, set of relay crate names it depends on)} for every library crate directly inside the relay directory."""
    found = {}
    for name in sorted(os.listdir(program)):
        directory = os.path.join(program, name)
        if os.path.isfile(os.path.join(directory, "Cargo.toml")) and os.path.isfile(os.path.join(directory, "src", "lib.rs")):
            with open(os.path.join(directory, "Cargo.toml"), "rb") as handle:
                manifest = tomllib.load(handle)
            tables = [manifest.get(table, {}) for table in tables_read]
            for target in manifest.get("target", {}).values():
                tables += [target.get(table, {}) for table in tables_read]
            wanted = set()
            for table in tables:
                for key, spec in table.items():
                    package = spec.get("package", key) if isinstance(spec, dict) else key
                    wanted.add(package.replace("-", "_"))
            found[manifest["package"]["name"].replace("-", "_")] = (directory, wanted)
    return {name: (directory, wanted & (set(found) | {root})) for name, (directory, wanted) in found.items()}


# [@ANCHOR: check_layers:path_reaches]
def path_reaches(program, members):
    """Problems with `#[path]` attributes: one that reaches into a member crate's src/ from outside it, or (under fuzz/) one naming no file."""
    problems = []
    for top, directories, names in os.walk(program):
        directories[:] = [d for d in directories if d not in SKIP_DIRS and not d.startswith(".")]
        for name in names:
            if not name.endswith(".rs"):
                continue
            source = os.path.join(top, name)
            for written in PATH_ATTR.findall(_read(source)):
                hit = os.path.normpath(os.path.join(top, written))
                where = os.path.relpath(source, program)
                for crate, (directory, _wanted) in members.items():
                    inside = os.path.join(directory, "src") + os.sep
                    if hit.startswith(inside) and not source.startswith(directory + os.sep):
                        problems.append(f"{where}: #[path] reaches into {crate}'s src/ ({written}); depend on the crate instead")
                if where.startswith("fuzz" + os.sep) and not os.path.isfile(hit):
                    problems.append(f"{where}: #[path] names no file ({written})")
    return problems


def _sources(top, suffixes):
    """Source files under `top`, relative and sorted."""
    found = []
    for directory, subdirectories, names in os.walk(top):
        subdirectories[:] = [d for d in subdirectories if d not in SKIP_DIRS and not d.startswith(".")]
        found += [os.path.relpath(os.path.join(directory, n), top).replace(os.sep, "/") for n in names if n.endswith(suffixes)]
    return sorted(found)


def _entry_for(path, entries):
    """The group of `path` in a {file or "dir/": group} map (the longest entry wins), or None."""
    hits = [key for key in entries if path == key or (key.endswith("/") and path.startswith(key))]
    return entries[max(hits, key=len)] if hits else None


# [@ANCHOR: check_layers:rust_graph]
def rust_graph(program, layers):
    """(edges, home {unit: group}, problems, map entries that match nothing, {group: {groups it uses by manifest}}, {group: lines})."""
    modules, others, root = layers["modules"], layers.get("files", {}), layers["root"]
    source = os.path.join(program, "src")
    entry = layers.get("entry", "main.rs")
    own = os.path.isfile(os.path.join(source, entry)) or "members_dir" not in layers
    files = load_tree(source, entry) if own else {}
    members = _members(program, layers)
    production, every = top_modules(files) if own else (set(), set())
    problems = [f"module `{name}` has no entry in `modules`: say which group it belongs to" for name in sorted(production - set(modules))]
    outside = [path for path in _sources(source, (".rs",)) if path not in files]
    for path in outside:
        if _entry_for("src/" + path, others) is None:
            problems.append(f"source file src/{path} is in no module and not listed in `files`")
    stale = [("modules", name) for name in sorted(set(modules) - every)]
    stale += [("files", key) for key in sorted(others) if not any(_entry_for("src/" + p, {key: 1}) for p in outside)]
    tiers = layers["tiers"]
    for crate, (_directory, wanted) in sorted(members.items()):
        if crate not in tiers:
            problems.append(f"member crate `{crate}` has no entry in `tiers`")
            continue
        for other in sorted(wanted):
            if other in tiers and tiers[other] >= tiers[crate]:
                problems.append(f"crate `{crate}` (tier {tiers[crate]}) depends on `{other}` (tier {tiers[other]}), which is not lower")
    problems += path_reaches(program, members)
    home = dict(modules)
    home[ROOT] = root
    home.update({crate: crate for crate in members})
    size = {}
    for info in files.values():
        group = home.get(info["modpath"][0] if info["modpath"] else ROOT)
        size[group] = size.get(group, 0) + info["text"].count("\n")
    for crate, (directory, _wanted) in members.items():
        size[crate] = sum(_read(os.path.join(directory, "src", p)).count("\n") for p in _sources(os.path.join(directory, "src"), (".rs",)))
    manifest = {crate: wanted for crate, (_directory, wanted) in members.items()}
    return production_refs(files, set(members)) if own else set(), home, problems, stale, manifest, size


def _members(program, layers):
    """member_crates() of a program: its direct subdirectories, or those of "members_dir" without dev-dependencies."""
    if "members_dir" not in layers:
        return member_crates(program, layers["root"])
    return member_crates(os.path.join(program, layers["members_dir"]), layers["root"], ("dependencies", "build-dependencies"))


def _python_imports(path, text, known):
    """The files of `known` that the Python source `text` of `path` imports."""
    def resolve(parts):
        stem = "/".join(parts)
        return next((c for c in (stem + ".py", stem + "/__init__.py") if c in known), None) if parts else None

    here = path.split("/")[:-1]
    found = set()
    for node in ast.walk(ast.parse(text)):
        if isinstance(node, ast.Import):
            for alias in node.names:
                parts = alias.name.split(".")
                found.add(resolve(here + parts) or resolve(parts))
        elif isinstance(node, ast.ImportFrom):
            parts = node.module.split(".") if node.module else []
            bases = [here[:len(here) - node.level + 1] + parts] if node.level else [here + parts, parts]
            for base in bases:
                hits = [resolve(base + [alias.name]) or resolve(base) for alias in node.names]
                if any(hits):
                    found.update(hits)
                    break
    return found - {None, path}


def _javascript_imports(path, text, known):
    """The files of `known` that the JavaScript source `text` of `path` imports by a relative path."""
    found = set()
    for written in JS_IMPORT.findall(JS_COMMENT.sub("", text)):
        stem = os.path.normpath(os.path.join(os.path.dirname(path), written)).replace(os.sep, "/")
        found.add(next((c for c in (stem, stem + ".js", stem + ".mjs", stem + "/index.js") if c in known), None))
    return found - {None, path}


# [@ANCHOR: check_layers:file_graph]
def file_graph(program, layers):
    """rust_graph()'s result for a python or javascript program, whose unit is the source file."""
    language, modules = layers["language"], layers["modules"]
    imports = _python_imports if language == "python" else _javascript_imports
    everything = _sources(program, SUFFIXES[language])
    known = set(everything)
    edges, home, problems, size = set(), {}, [], {}
    production = [p for p in everything if not TEST_FILE.search(p)]
    for path in production:
        group = _entry_for(path, modules)
        if group is None:
            problems.append(f"source file {path} is not listed in `modules`: say which group it belongs to")
        home[path] = group
    for path in production:
        text = _read(os.path.join(program, path))
        size[home[path]] = size.get(home[path], 0) + text.count("\n")
        try:
            edges.update((path, target) for target in imports(path, text, known) if target in home)
        except SyntaxError as error:
            problems.append(f"{path} does not parse: {error.msg} (line {error.lineno})")
    stale = [("modules", key) for key in sorted(modules) if not any(_entry_for(p, {key: 1}) for p in everything)]
    return edges, home, problems, stale, {}, size


# [@ANCHOR: check_layers:analyse]
def analyse(program, layers):
    """(problems, upward edges as "from -> to", map entries that match nothing, {group: percent of lines rebuilt by an edit in it})."""
    graph = rust_graph if layers.get("language", "rust") == "rust" else file_graph
    references, home, problems, stale, manifest, size = graph(program, layers)
    tiers = layers["tiers"]
    problems += [f"`{unit}` is listed in group `{group}`, which has no tier"
                 for unit, group in sorted(layers["modules"].items()) if group not in tiers]
    problems += [f"`{section}` lists `{key}`, which matches nothing any more: remove it (--shrink)" for section, key in stale]
    upward, uses = set(), {group: set() for group in tiers}
    for source, target in references:
        mine, theirs = home.get(source), home.get(target)
        if mine not in tiers or theirs not in tiers or mine == theirs:
            continue
        if tiers[theirs] >= tiers[mine]:
            upward.add(f"{source} -> {target}")
        else:
            uses[mine].add(theirs)
    for group, wanted in manifest.items():
        uses.setdefault(group, set()).update(wanted)
    baseline = set(layers["baseline"])
    for edge in sorted(upward - baseline):
        source, target = edge.split(" -> ")
        problems.append(f"new upward edge {edge}: {home[source]} (tier {tiers[home[source]]}) may not use "
                        f"{home[target]} (tier {tiers[home[target]]})")
    for edge in sorted(baseline - upward):
        problems.append(f"baseline edge {edge} no longer exists: delete the line (--shrink)")
    total = sum(size.get(g, 0) for g in tiers) or 1
    rebuilt = {}
    for group in tiers:
        above, todo = {group}, [group]
        while todo:
            low = todo.pop()
            for user, used in uses.items():
                if low in used and user not in above:
                    above.add(user)
                    todo.append(user)
        rebuilt[group] = round(100 * sum(size.get(g, 0) for g in above) / total)
    return problems, upward, stale, rebuilt


def _git(repo, *arguments):
    """git's standard output, or None when it fails."""
    done = subprocess.run(["git", "-C", repo, *arguments], capture_output=True, text=True, check=False)
    return done.stdout if done.returncode == 0 else None


# [@ANCHOR: check_layers:base_state]
def base_state(repo):
    """(merge base with origin/main, {old path: new path} of git's renames since it), or None without that history. The work tree is what
    is compared, so a staged rename counts before it is committed."""
    base = (_git(repo, "merge-base", BASE_REF, "HEAD") or "").strip()
    if not base:
        return None
    renames = {}
    for line in (_git(repo, "diff", "-M", "--name-status", base) or "").splitlines():
        fields = line.split("\t")
        if fields[0].startswith("R"):
            renames[fields[1]] = fields[2]
    return base, renames


def _module_name(relative):
    """The top-level module a path under a program names (src/x.rs, src/x/mod.rs), or None."""
    match = re.fullmatch(r"src/([A-Za-z0-9_]+)(?:\.rs|/mod\.rs)", relative)
    return match.group(1) if match else None


# [@ANCHOR: check_layers:renamed_units]
def renamed_units(relative, language, renames):
    """{old unit name: new unit name} that git's renames give the program at `relative`. rust: a module renamed in src/, or moved into a
    member crate's src/ (its new name is then the crate's directory, matched by crate_names)."""
    prefix = relative + "/" if relative else ""
    units = {}
    for old, new in renames.items():
        if not (old.startswith(prefix) and new.startswith(prefix)):
            continue
        old, new = old[len(prefix):], new[len(prefix):]
        if language != "rust":
            units[old] = new
        elif _module_name(old):
            moved = re.match(r"([A-Za-z0-9_]+)/src/", new)
            if _module_name(new):
                units[_module_name(old)] = _module_name(new)
            elif moved and moved.group(1) != "src":
                units[_module_name(old)] = "member:" + moved.group(1)
    return units


# [@ANCHOR: check_layers:added_lines]
def added_lines(repo, program, layers, history):
    """Problems for the baseline lines that the merge base's copy of this program's layers.json does not have. A line renamed by a real
    git move is the same line. A program with no file there is new: its whole baseline is today's state."""
    base, renames = history
    relative = os.path.relpath(program, repo).replace(os.sep, "/")
    relative = "" if relative == "." else relative
    path = os.path.join(relative, LAYERS_NAME).replace(os.sep, "/")
    old_path = next((old for old, new in renames.items() if new == path), path)
    text = _git(repo, "show", f"{base}:{old_path}")
    if text is None:
        return []
    units = renamed_units(relative, layers.get("language", "rust"), renames)
    crates = {}
    if layers.get("language", "rust") == "rust":
        for name, (directory, _wanted) in _members(program, layers).items():
            crates["member:" + os.path.basename(directory)] = name
    before = set()
    for edge in json.loads(text)["baseline"]:
        ends = [units.get(end, end) for end in edge.split(" -> ")]
        before.add(" -> ".join(crates.get(end, end) for end in ends))
        before.add(edge)
    return [f"baseline line `{edge}` is not in {BASE_REF}: a change may not add one (only a git rename may rewrite one)"
            for edge in sorted(set(layers["baseline"]) - before)]


# [@ANCHOR: check_layers:find_programs]
def find_programs(repo):
    """The directories of the repository's programs that have a docs/layers.json."""
    pattern = "*" + LAYERS_NAME.replace(os.sep, "/")
    listed = _git(repo, "ls-files", "--cached", "--others", "--exclude-standard", "--", pattern)
    if listed is None:  # not a git work tree (a copied snapshot): the two places a program lives
        listed = "\n".join(os.path.relpath(p, repo) for p in glob.glob(os.path.join(repo, "*", LAYERS_NAME))
                           + glob.glob(os.path.join(repo, "*", "*", LAYERS_NAME)))
    return sorted({os.path.dirname(os.path.dirname(os.path.join(repo, line))) for line in listed.splitlines()
                   if os.path.isfile(os.path.join(repo, line))})


def removed_programs(repo, history):
    """Problems for a layers.json that origin/main has, with lines in its baseline, and this tree no longer has."""
    base, renames = history
    problems = []
    pattern = LAYERS_NAME.replace(os.sep, "/")
    for path in (_git(repo, "ls-tree", "-r", "--name-only", base) or "").splitlines():
        if path.endswith(pattern) and not os.path.isfile(os.path.join(repo, renames.get(path, path))):
            if json.loads(_git(repo, "show", f"{base}:{path}")).get("baseline"):
                problems.append(f"{path} is gone while its baseline still had lines")
    return problems


def main(argv):
    if len(argv) < 1 or len(argv) > 2 or (len(argv) == 2 and argv[1] not in ("--shrink", "--edges")):
        print(__doc__)
        return 2
    # No require_scanned: a repository with no docs/layers.json (hams_open) is normal and has nothing to check.
    repo = os.path.realpath(check_target.require_directory(argv[0], "check_layers.py"))
    programs = find_programs(repo)
    history = base_state(repo)
    failures = removed_programs(repo, history) if history else []
    for problem in failures:
        print(f"layering: {problem}")
    for program in programs:
        name = os.path.relpath(program, repo)
        layers_path = os.path.join(program, LAYERS_NAME)
        layers = json.loads(_read(layers_path))
        if tomllib is None and layers.get("language", "rust") == "rust":
            print(f"layering {name}: needs Python 3.11 or newer (tomllib)")
            return 1
        problems, upward, stale, rebuilt = analyse(program, layers)
        if "--edges" in argv:
            print("\n".join(f"{name}: {edge}" for edge in sorted(upward)))
            continue
        if "--shrink" in argv:
            layers["baseline"] = sorted(set(layers["baseline"]) & upward)
            for section, key in stale:
                del layers[section][key]
            with open(layers_path, "w", encoding="utf-8") as handle:
                json.dump(layers, handle, indent=1, sort_keys=True)
                handle.write("\n")
            problems, upward, stale, rebuilt = analyse(program, layers)
        if history:
            problems += added_lines(repo, program, layers, history)
        else:
            print(f"layering {name}: no {BASE_REF} history here, so added baseline lines were not looked for")
        print(f"layering {name}: share of its lines rebuilt by an edit in: "
              + ", ".join(f"{g} {rebuilt[g]}%" for g in sorted(rebuilt, key=lambda g: (layers["tiers"][g], g))))
        for problem in problems:
            print(f"layering {name}: {problem}")
        print(f"layering {name}: {len(upward)} upward edges, {len(problems)} problem(s)")
        failures += problems
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
