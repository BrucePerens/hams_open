#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""
Advisory warnings against creeping monoliths (hams_shared/docs/ARCHITECTURE_GROWTH_POLICY.md, rules 3 and 4). Reads text only; needs git.

    check_program_growth.py REPO_ROOT [--base REF]      warn (exit 1) about files and programs that grew too far
    check_program_growth.py REPO_ROOT --record PROGRAM  record today's line count as PROGRAM's last architecture review

REPO_ROOT/docs/programs.json (no file: nothing to check) holds `file_lines` (limit per source file), `review_growth_percent` and `programs`:
{directory: {"lines": N, "date": "YYYY-MM-DD", "commit": sha}}, the size at the last recorded review. A file warns when it is over the limit
and longer than at the merge base with REF (default origin/main): a large file that is not growing says nothing.
"""

import argparse
import datetime
import json
import os
import subprocess
import sys

import check_target

CONFIG_REL = os.path.join("docs", "programs.json")
SUFFIXES = (".rs", ".py", ".js", ".mjs", ".cjs")
SKIP_DIRS = frozenset({"vendor", "external", "third_party", "node_modules", "lib", "target", "reference"})


class GitError(Exception):
    pass


def _git(repo, *args):
    done = subprocess.run(["git", "-C", repo, *args], capture_output=True)
    if done.returncode != 0:
        raise GitError(f"git {' '.join(args)}: {done.stderr.decode(errors='replace').strip()}")
    return done.stdout


def _names(output):
    return [name for name in output.decode(errors="surrogateescape").split("\0") if name]


# [@ANCHOR: check_program_growth:counted]
def counted(path):
    """Whether `path` (relative to the repository) is a source file of ours. `lib/` under `static/` is vendored JavaScript; a Rust `src/lib.rs` is a file, not a directory."""
    parts = path.split("/")
    if not parts[-1].endswith(SUFFIXES):
        return False
    directories = parts[:-1]
    skip = SKIP_DIRS if "static" in directories else SKIP_DIRS - {"lib"}
    return not skip.intersection(directories)


def _lines_of(repo, path):
    try:
        with open(os.path.join(repo, path), "rb") as handle:
            return handle.read().count(b"\n")
    except (FileNotFoundError, IsADirectoryError):
        return 0


# [@ANCHOR: check_program_growth:program_lines]
def program_lines(repo, program):
    """Lines of the source files under `program` in the work tree (tracked, and untracked ones git does not ignore)."""
    listed = _names(_git(repo, "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", program))
    return sum(_lines_of(repo, path) for path in set(listed) if counted(path))


# [@ANCHOR: check_program_growth:grown_files]
def grown_files(repo, base, limit):
    """[(path, lines before, lines now)] of the changed source files that are over `limit` lines and longer than at the merge base with `base`."""
    merge_base = _git(repo, "merge-base", base, "HEAD").decode().strip()
    changed = _names(_git(repo, "diff", "--name-only", "-z", "--no-renames", "--ignore-submodules=all", merge_base))
    changed += _names(_git(repo, "ls-files", "-z", "--others", "--exclude-standard"))
    found = []
    for path in sorted(set(changed)):
        if not counted(path):
            continue
        now = _lines_of(repo, path)
        if now <= limit:
            continue
        try:
            before = _git(repo, "show", f"{merge_base}:{path}").count(b"\n")
        except GitError:
            before = 0  # a new file
        if now > before:
            found.append((path, before, now))
    return found


# [@ANCHOR: check_program_growth:warnings]
def warnings(repo, config, base):
    """The warning lines, the ones about programs first."""
    found = []
    percent = config["review_growth_percent"]
    for program, review in sorted(config["programs"].items()):
        lines = program_lines(repo, program)
        if not lines:
            found.append(f"{program}: listed in docs/programs.json but has no source files; correct the entry")
        elif lines * 100 > review["lines"] * (100 + percent):
            found.append(
                f"{program}: {lines} lines, {round(100 * lines / review['lines'] - 100)}% more than the {review['lines']} recorded {review['date']}: "
                f"review its architecture, then run check_program_growth.py <repo> --record {program}"
            )
    for path, before, now in grown_files(repo, base, config["file_lines"]):
        found.append(f"{path}: {now} lines (was {before}), over {config['file_lines']}: put new code in its own module")
    return found


# [@ANCHOR: check_program_growth:record]
def record(repo, config, program):
    """Store today's size of `program` as its last review and write docs/programs.json."""
    config["programs"][program] = {
        "lines": program_lines(repo, program),
        "date": datetime.date.today().isoformat(),
        "commit": _git(repo, "rev-parse", "HEAD").decode().strip(),
    }
    with open(os.path.join(repo, CONFIG_REL), "w", encoding="utf-8") as handle:
        json.dump(config, handle, indent=1, sort_keys=True)
        handle.write("\n")


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__.strip().split("\n")[0])
    parser.add_argument("repo")
    parser.add_argument("--base", default="origin/main")
    parser.add_argument("--record", metavar="PROGRAM")
    options = parser.parse_args(argv)
    # No require_scanned: a repository with no docs/programs.json has nothing to check.
    repo = os.path.realpath(check_target.require_directory(options.repo, "check_program_growth.py"))
    config_path = os.path.join(repo, CONFIG_REL)
    if not os.path.isfile(config_path):
        print(f"program growth: no {CONFIG_REL}, nothing to check")
        return 0
    try:
        with open(config_path, encoding="utf-8") as handle:
            config = json.load(handle)
        if options.record:
            program = options.record.rstrip("/")
            if not program_lines(repo, program):
                print(f"program growth: no source files under {program}")
                return 2
            record(repo, config, program)
            print(f"program growth: recorded {program} at {config['programs'][program]['lines']} lines")
            return 0
        found = warnings(repo, config, options.base)
    except (GitError, OSError, ValueError, KeyError) as error:
        print(f"program growth: cannot check: {error!r}")
        return 1
    for line in found:
        print(f"program growth: {line}")
    if not found:
        print("program growth: nothing to report")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
