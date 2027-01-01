#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""
The cleaner of the built-crate store (crate_store.py).

    crate_store_clean.py            list what would be deleted
    crate_store_clean.py --delete   delete it

Bruce's rule, 2026-12-29. An entry is deleted only when ALL of these hold:
  1. no symlink in any registered build directory points into it;
  2. no checkout still needs it: no `Cargo.lock` under the trees named by HAMS_CRATE_STORE_TREES lists its crate and version;
  3. it has not been used (linked or made) for one day.
Nothing is ever deleted for space; a disk under its floor stops additions in the wrapper instead.

Build directories register themselves with the store (`builds/`). A registered directory that no longer exists is forgotten. One that
exists and cannot be read in full (a permission error, an I/O error) stops the whole run: nothing is deleted. The same for a tree
of HAMS_CRATE_STORE_TREES that is missing or unreadable. Neither HAMS_CRATE_STORE nor HAMS_CRATE_STORE_TREES has a default.
"""

import json
import os
import re
import shutil
import sys
import time

import crate_store

TREES_ENV = "HAMS_CRATE_STORE_TREES"
GRACE_SECONDS = 24 * 3600  # Bruce, 2026-12-29: one day
SKIP_DIRS = {".git", "node_modules", "target", "__pycache__"}
LOCK_RE = re.compile(r'^name = "([^"]+)"\nversion = "([^"]+)"', re.M)


# [@ANCHOR: crate_store_clean:Unreadable]
class Unreadable(Exception):
    """Something the cleaner must read could not be read: nothing is deleted."""


def _raise(error):
    raise Unreadable("%s: %s" % (error.filename, error.strerror))


def _raise_unless_overlay_work(error):
    """For the walk of a tree or a build directory: an overlay file system's own work directory (`.../work/work`, mode 000, made by the kernel for each
    overlay worktree of devbox_tools/wt.py) can be read by nobody and never holds a checkout, so it is passed over. Any other
    directory that cannot be read stops the run."""
    path = (error.filename or "").rstrip(os.sep)
    if os.path.basename(path) == "work" and os.path.basename(os.path.dirname(path)) == "work":
        return
    _raise(error)


# [@ANCHOR: crate_store_clean:linked_entries]
def linked_entries(root):
    """The names of the entries some registered build directory links to. A registration whose directory is gone is removed. Raises
    Unreadable when a registered directory exists and any part of it cannot be listed or a link in it cannot be read."""
    objects = os.path.join(os.path.realpath(root), "objects") + os.sep
    linked = set()
    for note in os.listdir(os.path.join(root, "builds")):
        note_path = os.path.join(root, "builds", note)
        with open(note_path, encoding="utf-8") as handle:
            build = handle.read().rstrip("\n")
        try:
            os.stat(build)
        except FileNotFoundError:
            os.unlink(note_path)
            continue
        except OSError as error:
            _raise(error)
        for directory, _dirs, files in os.walk(build, onerror=_raise_unless_overlay_work):
            for name in files:
                path = os.path.join(directory, name)
                if os.path.islink(path):
                    try:
                        target = os.path.realpath(os.path.join(directory, os.readlink(path)))
                    except OSError as error:
                        _raise(error)
                    if target.startswith(objects):
                        linked.add(target[len(objects):].split(os.sep)[0])
    return linked


# [@ANCHOR: crate_store_clean:needed_crates]
def needed_crates(environ=None):
    """The `<crate>-<version>` names in every `Cargo.lock` under the trees of HAMS_CRATE_STORE_TREES (absolute directories joined by
    `:`), not looking inside .git, node_modules, target or __pycache__, and passing over an overlay's unreadable `work/work`. Raises crate_store.StoreError when the variable is unset or
    empty or holds a path that is not absolute, Unreadable when a tree is missing or part of it cannot be read."""
    environ = os.environ if environ is None else environ
    trees = [tree for tree in environ.get(TREES_ENV, "").split(os.pathsep) if tree]
    if not trees or not all(os.path.isabs(tree) for tree in trees):
        raise crate_store.StoreError("crate_store_clean: %s is not set to absolute directories joined by ':' (the checkouts whose Cargo.lock files say which crates are still needed)." % TREES_ENV)
    needed = set()
    for tree in trees:
        if not os.path.isdir(tree):
            raise Unreadable("%s: not a directory" % tree)
        for directory, dirs, files in os.walk(tree, onerror=_raise_unless_overlay_work):
            dirs[:] = [name for name in dirs if name not in SKIP_DIRS]
            if "Cargo.lock" in files:
                try:
                    with open(os.path.join(directory, "Cargo.lock"), encoding="utf-8") as handle:
                        needed.update("%s-%s" % pair for pair in LOCK_RE.findall(handle.read()))
                except OSError as error:
                    _raise(error)
    return needed


# [@ANCHOR: crate_store_clean:deletable]
def deletable(root, environ=None, now=None):
    """The entry names all three conditions allow to delete, sorted. Raises Unreadable or crate_store.StoreError (see the two
    functions above); the caller then deletes nothing."""
    now = time.time() if now is None else now
    needed = needed_crates(environ)
    linked = linked_entries(root)
    out = []
    for name in sorted(os.listdir(os.path.join(root, "objects"))):
        directory = os.path.join(root, "objects", name)
        try:
            with open(os.path.join(directory, "meta.json"), encoding="utf-8") as handle:
                crate = os.path.basename(json.load(handle)["source"])
            used = max(os.stat(directory).st_mtime, os.stat(os.path.join(root, "used", name)).st_mtime)
        except (OSError, ValueError, KeyError) as error:
            raise Unreadable("%s: %s" % (directory, error))
        if name not in linked and crate not in needed and now - used >= GRACE_SECONDS:
            out.append(name)
    return out


# [@ANCHOR: crate_store_clean:delete]
def delete(root, names):
    """Delete the entries `names`: each is first renamed out of `objects/` (so no build can link half of one), then removed with its
    `used/` mark. Manifests that name it are left: the wrapper ignores a manifest line whose entry is gone."""
    for name in names:
        directory = os.path.join(root, "objects", name)
        os.chmod(directory, 0o755)
        gone = os.path.join(root, "tmp", "gone-%s-%d" % (name, os.getpid()))
        os.rename(directory, gone)
        shutil.rmtree(gone)
        os.unlink(os.path.join(root, "used", name))


# [@ANCHOR: crate_store_clean:drop_stale_work_files]
def drop_stale_work_files(root, now=None):
    """Remove what is in the store's `tmp/` and older than GRACE_SECONDS: the wrapper's remembered file hashes and compiler
    versions (made again when needed) and a half-made entry a killed wrapper left. Returns how many were removed. Entries are not
    touched here. Never raises: a file that cannot be removed is left for the next run."""
    now = time.time() if now is None else now
    count = 0
    for name in os.listdir(os.path.join(root, "tmp")):
        path = os.path.join(root, "tmp", name)
        try:
            if now - os.lstat(path).st_mtime < GRACE_SECONDS:
                continue
            if os.path.isdir(path) and not os.path.islink(path):
                os.chmod(path, 0o755)
                shutil.rmtree(path)
            else:
                os.unlink(path)
            count += 1
        except OSError:
            pass
    return count


def main(argv):
    try:
        root = crate_store.store_root()
        names = deletable(root)
    except (crate_store.StoreError, Unreadable) as error:
        print("crate_store_clean: nothing deleted: %s" % error, file=sys.stderr)
        return 1
    total = len(os.listdir(os.path.join(root, "objects")))
    if argv == ["--delete"]:
        delete(root, names)
        drop_stale_work_files(root)
    print("crate_store_clean: %s %d of %d entries" % ("deleted" if argv == ["--delete"] else "would delete", len(names), total))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
