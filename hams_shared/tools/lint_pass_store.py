#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. All Rights Reserved.
"""
A record of lint step passes keyed by the content each step reads, and a log of every step run (hams_com
docs/proposals/CHANGE_PROCESSING_REDESIGN.md, migration steps 2 and 3). Nothing skips a step because of it: it only measures what such a
store would have skipped.

A key is a hash of the step's command, directory and added environment (the checkout paths replaced by the repository's name), the git blob
of every file under the step's roots that has one of its suffixes, the same for the tool directory, and the tool versions. It is the same in
every worktree with the same files. A root with uncommitted or untracked files, or outside git, gives no key.

PASS_DIR/<2 hex>/<key> exists for each key that has passed; files older than KEEP_DAYS are removed. Each run appends one JSON line to LOG:
time, repository, run priority, seconds waited for the lint place, and per step: n name, s seconds, rc exit code, keyed, hit (the key had
passed before: a store would have skipped the step), cached (run_linters' own cache answered). A line with "hit": true and rc != 0 is a key
that is too narrow, or a test that is not repeatable.
"""
import hashlib
import json
import os
import subprocess
import time

BASE = os.path.expanduser("~/.cache/hams")
PASS_DIR = os.path.join(BASE, "lint_pass_store")
LOG = os.path.join(BASE, "lint_steps.log")
KEEP_DAYS = 14
TOOL_SUFFIXES = frozenset({".py", ".cjs", ".js", ".json", ".sh", ".rs", ".toml", ".lock", ".txt"})


def _git(path, *args):
    done = subprocess.run(["git", "-C", path, *args], capture_output=True, text=True, timeout=60)
    return done.stdout if done.returncode == 0 else None


# [@ANCHOR: lint_pass_store:content]
# Verified by [@ANCHOR: test_a_key_is_the_same_in_two_checkouts_and_changes_with_an_input]
class Content:
    """The committed files of each git checkout a run's roots lie in, read once per checkout."""

    def __init__(self):
        self.tops = {}  # top level -> (sorted [(path, blob)], dirty paths), or None

    def repository(self, path):
        here = path if os.path.isdir(path) else os.path.dirname(path)
        top = _git(here, "rev-parse", "--show-toplevel")
        if top is None:
            return None, None
        top = top.strip()
        if top not in self.tops:
            listed = _git(top, "ls-tree", "-r", "-z", "--full-tree", "HEAD")
            status = _git(top, "status", "--porcelain", "-z", "--untracked-files=all", "--no-renames", "--ignore-submodules=all")
            if listed is None or status is None:
                self.tops[top] = None
            else:
                files = [(entry.partition("\t")[2], entry.partition("\t")[0].split()[2]) for entry in listed.split("\0") if entry]
                self.tops[top] = (files, [entry[3:] for entry in status.split("\0") if entry])
        return top, self.tops[top]

    def digest(self, root, suffixes):
        """A hash of the committed files under `root` with one of `suffixes` (None: all), or None when they are not all committed."""
        root = os.path.realpath(root)
        top, known = self.repository(root)
        if known is None:
            return None
        below = os.path.relpath(root, top)
        below = "" if below == "." else below

        def wanted(path):
            if below and path != below and not path.startswith(below + "/"):
                return False
            return suffixes is None or os.path.splitext(path)[1].lower() in suffixes

        files, dirty = known
        if any(wanted(path) for path in dirty):
            return None
        digest = hashlib.sha256()
        for path, blob in files:
            if wanted(path):
                digest.update(("%s\0%s\n" % (path[len(below):].lstrip("/"), blob)).encode())
        return digest.hexdigest()


# [@ANCHOR: lint_pass_store:step_key]
# Verified by [@ANCHOR: test_a_key_is_the_same_in_two_checkouts_and_changes_with_an_input]
def step_key(step, content, places, tools_dir, versions, environ=None):
    """The key of `step`, or None when it has none. `places` is [(directory, name)]: each directory is written as <name> in the command."""
    if step.argv is None or not step.cacheable or not step.roots:
        return None
    environ = os.environ if environ is None else environ
    added = sorted((name, value) for name, value in (step.env or {}).items() if environ.get(name) != value)
    text = json.dumps([step.name, step.argv, str(step.cwd), added])
    for directory, name in sorted(places, key=lambda place: -len(place[0])):
        text = text.replace(directory, "<%s>" % name)
    parts = [text, versions]
    for root, suffixes in [(root, step.suffixes) for root in step.roots] + [(tools_dir, TOOL_SUFFIXES)]:
        found = content.digest(root, suffixes)
        if found is None:
            return None
        parts.append(found)
    return hashlib.sha256("\0".join(parts).encode()).hexdigest()


def keys_for(steps, places, tools_dir, versions):
    """{step name: key} of the steps that have one. Call before the steps run: a step may write into the tree."""
    content = Content()
    keys = {step.name: step_key(step, content, places, tools_dir, versions) for step in steps}
    return {name: key for name, key in keys.items() if key}


# [@ANCHOR: lint_pass_store:passed]
# Verified by [@ANCHOR: test_a_stored_pass_is_used_only_when_reading_is_switched_on]
def passed(keys, environ=None, pass_dir=None):
    """The names of the steps of `keys` whose key has passed before, only when HAMS_LINT_PASS_STORE_READ is "on"; else none."""
    environ = os.environ if environ is None else environ
    if environ.get("HAMS_LINT_PASS_STORE_READ", "") != "on" or environ.get("HAMS_LINT_NO_CACHE"):
        return set()
    pass_dir = pass_dir or PASS_DIR
    return {name for name, key in keys.items() if os.path.exists(os.path.join(pass_dir, key[:2], key))}


# [@ANCHOR: lint_pass_store:record]
# Verified by [@ANCHOR: test_a_pass_is_stored_and_the_next_run_logs_the_hit]
def record(keys, results, repo, waited, priority="", pass_dir=None, log=None, now=time.time):
    """Log one line for this run and store each new pass."""
    pass_dir, log = pass_dir or PASS_DIR, log or LOG
    steps = []
    for result in results:
        key = keys.get(result.name)
        path = os.path.join(pass_dir, key[:2], key) if key else ""
        hit = bool(path) and os.path.exists(path)
        steps.append({"n": result.name, "s": round(result.seconds, 1), "rc": result.returncode, "keyed": bool(key), "hit": hit,
                      "cached": result.cached})
        if key and result.returncode == 0 and not result.skipped and not result.cached:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w", encoding="utf-8") as handle:
                handle.write("%s\n" % result.name)
            prune(os.path.dirname(path), now)  # one of 256 directories at a time
    os.makedirs(os.path.dirname(log), exist_ok=True)
    line = {"time": time.strftime("%Y-%m-%dT%H:%M:%S%z", time.localtime(now())), "repo": repo, "priority": priority,
            "waited": round(waited, 1), "steps": steps}
    with open(log, "a", encoding="utf-8") as handle:
        handle.write(json.dumps(line) + "\n")


def prune(directory, now=time.time):
    oldest = now() - KEEP_DAYS * 86400
    for name in os.listdir(directory):
        path = os.path.join(directory, name)
        try:
            if os.path.getmtime(path) < oldest:
                os.remove(path)
        except FileNotFoundError:
            continue  # another run removed it
