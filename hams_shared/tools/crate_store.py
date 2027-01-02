#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""
A store of built crates on the disk, shared by every build directory: cargo's `RUSTC_WRAPPER`.

    crate_store.py RUSTC ARG...        the wrapper (cargo calls it for every rustc invocation)
    crate_store.py --stats             what the store holds and what the wrapper did

Bruce, 2026-12-29: "Can we also work out some scheme to save built crates and just symlink to them if they are unchanged?"

Every lint slot, worktree and warm overlay has a Cargo target directory of its own, and each compiled the same several hundred
registry crates. sccache copied its results into each directory, and its server could not see into a private mount (the relay's
warm overlay, test.py's sandbox). This wrapper needs no server: it runs inside whatever mount and network namespace the build
runs in, and the store is plain files under one directory.

What is stored: the `.rlib` and `.rmeta` of a library crate whose sources are an unpacked registry crate
(`.../registry/src/<index>/<crate>-<version>/`), with its dep-info and what rustc printed. Registry sources never change, a registry
crate's command line does not name the checkout, and its outputs are the same wherever it is built. On a hit the `.rlib` is a
SYMLINK into the store and the `.rmeta` is a file of the build directory that shares the stored file's data (a clone: on btrfs no
data is written; inside an overlay it is a copy), the small dep-info file is written with this build directory's paths, and
rustc's messages are replayed (cargo waits for the "artifact" lines). On a miss rustc runs as usual; its `.rlib` is then moved into
the store and linked back, and its `.rmeta` is cloned into the store. The `.rmeta` is not a link because cargo calls a crate stale
when a dependency's output is newer than all of its own: proc macros, build scripts and unstored crates are made anew in every
build directory, and a link would show the time of the stored file, made at an earlier build.

What is not stored (rustc runs as before): the workspace's own crates (their paths differ per checkout and are compiled into
them, and cargo already keeps them fresh in one directory), binaries, tests, proc-macro crates and other linked outputs,
incremental builds, a crate that reads a file outside its own source directory and its `OUT_DIR`, or whose command line names a
path of the build directory other than the output and dependency directories (`-L native=...`: a library its build script made).

A crate that includes a file its build script wrote into `OUT_DIR` (serde, thiserror) is stored too. rustc is told to write a fixed
word in place of that directory (`--remap-path-prefix`), so the crate comes out the same in every build directory; the generated
files it read are recorded by name and content, and an entry is used when this build's script wrote the same files.

The key. First key: the compiler (`rustc -vV` and its path), the command line with the output and dependency directories
replaced by a fixed word, the working directory, and each `--extern`: the store entry it links to, or the hash of its content
(a proc macro's `.so`). Under the first key the store keeps what each earlier compile read: the source files (size and mtime;
registry sources do not change), the generated files (content) and the environment variables rustc reported (`# env-dep` in dep-info). An entry is used when all
of those still match.

test.py's sandbox runs the wrapper as root: whatever it makes under a directory another user owns is given to that user (`give`), so
the store's owner can still use and clean it.

Entries are read-only and are published by one rename of a finished directory. Nothing here deletes an entry; a disk under its
free floor stops additions (the build goes on, unsaved) and says so. `HAMS_CRATE_STORE` names the store; there is no default:
unset, the wrapper stops with a message.
"""

import fcntl
import hashlib
import json
import math
import os
import re
import shutil
import subprocess
import sys
import time

STORE_ENV = "HAMS_CRATE_STORE"
FLOOR_ENV = "HAMS_CRATE_STORE_FREE_FLOOR_GB"
OUT_WORD = "<out>"
GEN_WORD = "<generated>"  # stands for the crate's OUT_DIR in stored text
GEN_REMAP = "/hams-crate-store/generated"  # what rustc is told to write in place of OUT_DIR
COUNTS_MAX_BYTES = 4 * 1024 * 1024
FICLONE = 0x40049409  # ioctl: make the file share the data of another file on the same file system (btrfs, XFS)
REGISTRY_RE = re.compile(r"^(.*/registry/src/[^/]+/[^/]+)/")
STORED_TYPES = {"lib", "rlib"}
STORED_EMITS = ({"dep-info", "metadata", "link"}, {"dep-info", "metadata"}, {"dep-info", "link"})
# Read by rustc without a dep-info record: part of the first key.
RUSTC_ENV = ("RUSTC_BOOTSTRAP", "SOURCE_DATE_EPOCH", "RUSTC_FORCE_RUSTC_VERSION", "RUSTC_FORCE_INCR_COMP_ARTIFACT_HEADER", "CARGO_ENCODED_RUSTFLAGS")


# [@ANCHOR: crate_store:StoreError]
class StoreError(Exception):
    """The store cannot be used at all (no HAMS_CRATE_STORE): the wrapper stops, it does not build without one."""


# [@ANCHOR: crate_store:give]
def give(path):
    """Run as root (test.py's sandbox): give `path` to the owner of the directory it is in. The store's owner can then touch, change
    and delete it; in a build directory of root's own it changes nothing. Any other user: nothing to do."""
    if os.geteuid() == 0:
        parent = os.stat(os.path.dirname(path))
        os.chown(path, parent.st_uid, parent.st_gid, follow_symlinks=False)


def _new_file(path):
    """Make `path`, empty and owned as `give` says, when it is missing. Never truncates one that another build just made."""
    if not os.path.exists(path):
        tmp = "%s.%d.%d" % (path, os.getpid(), time.monotonic_ns())
        with open(tmp, "w", encoding="utf-8"):
            pass
        give(tmp)
        try:
            os.link(tmp, path)
        except FileExistsError:
            pass
        os.unlink(tmp)


# [@ANCHOR: crate_store:store_root]
def store_root(environ=None):
    """The store directory named by HAMS_CRATE_STORE (made when missing). Raises StoreError when the variable is unset or empty or is
    not an absolute path: there is no default location."""
    environ = os.environ if environ is None else environ
    root = environ.get(STORE_ENV, "")
    if not root or not os.path.isabs(root):
        raise StoreError("crate_store: %s is not set to an absolute path. Set it where the wrapper is set (the [env] table of cargo's config.toml)." % STORE_ENV)
    for part in ("objects", "manifests", "used", "builds", "tmp"):
        path = os.path.join(root, part)
        if not os.path.isdir(path):
            os.makedirs(path, exist_ok=True)
            give(path)
    return root


def _digest(*parts):
    h = hashlib.blake2b(digest_size=20)
    for part in parts:
        data = part if isinstance(part, bytes) else str(part).encode()
        h.update(len(data).to_bytes(8, "little"))
        h.update(data)
    return h.hexdigest()


def _stat_word(path):
    st = os.stat(path)
    return "%d:%d" % (st.st_size, st.st_mtime_ns)


def _file_hash(path, root):
    """The content hash of `path`, remembered under `<root>/tmp/hash-<path, size, mtime>` so that a large proc macro is read once."""
    note = os.path.join(root, "tmp", "hash-" + _digest(os.path.realpath(path), _stat_word(path)))
    try:
        with open(note, encoding="ascii") as handle:
            return handle.read().strip()
    except OSError:
        pass
    h = hashlib.blake2b(digest_size=20)
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            h.update(block)
    _write_atomic(note, h.hexdigest())
    return h.hexdigest()


def _write_atomic(path, text):
    tmp = "%s.%d.%d" % (path, os.getpid(), time.monotonic_ns())
    with open(tmp, "w", encoding="utf-8") as handle:
        handle.write(text)
    give(tmp)
    os.replace(tmp, path)


def compiler_id(rustc, root):
    """`rustc -vV` of the compiler `rustc` (a path or a name on PATH), remembered per binary (path, size, mtime)."""
    full = shutil.which(rustc) or rustc
    note = os.path.join(root, "tmp", "rustc-" + _digest(os.path.realpath(full), _stat_word(full)))
    try:
        with open(note, encoding="utf-8") as handle:
            return handle.read()
    except OSError:
        pass
    done = subprocess.run([rustc, "-vV"], capture_output=True, text=True)
    if done.returncode != 0:
        return None
    text = os.path.realpath(full) + "\n" + done.stdout
    _write_atomic(note, text)
    return text


# [@ANCHOR: crate_store:parse]
def parse(args):
    """What the wrapper needs from a rustc command line, or None when this invocation is not one the store handles (it then runs
    rustc untouched). Returns {"name", "extra", "out", "emit", "source", "externs": [(name, path)], "deps": [dependency dirs]}.
    Handled: one registry source file, `--crate-type lib` or `rlib`, an `--out-dir`, `--emit` of dep-info with metadata and/or link,
    no `--test`, no incremental directory, and no other mention of the output directory's parent (the build directory)."""
    info = {"externs": [], "deps": [], "types": set(), "emit": set(), "source": None, "name": None, "extra": "", "out": None}
    index = 0
    while index < len(args):
        arg = args[index]
        value = args[index + 1] if index + 1 < len(args) else ""
        if arg == "--crate-name":
            info["name"], index = value, index + 1
        elif arg == "--crate-type":
            info["types"].add(value)
            index += 1
        elif arg == "--out-dir":
            info["out"], index = value, index + 1
        elif arg.startswith("--emit="):
            info["emit"] = set(arg[len("--emit="):].split(","))
        elif arg == "--extern":
            name, _, path = value.partition("=")
            info["externs"].append((name, path))
            index += 1
        elif arg == "-L":
            if value.startswith("dependency="):
                info["deps"].append(value[len("dependency="):])
            index += 1
        elif arg == "-C":
            if value.startswith("extra-filename="):
                info["extra"] = value[len("extra-filename="):]
            if value.startswith("incremental="):
                return None
            index += 1
        elif arg.startswith("-Cincremental=") or arg == "--test" or arg == "-":
            return None
        elif not arg.startswith("-") and arg.endswith(".rs"):
            if info["source"]:
                return None
            info["source"] = arg
        index += 1
    if not (info["name"] and info["out"] and info["source"] and info["types"] and info["types"] <= STORED_TYPES and info["emit"] in STORED_EMITS):
        return None
    if not REGISTRY_RE.match(os.path.abspath(info["source"])):
        return None
    return info


def _normal_args(args, info):
    """The command line with the output directory and the dependency directories replaced by OUT_WORD and each `--extern` path
    dropped (the externs enter the key by content). None when the build directory is named anywhere else: such a crate is not stored."""
    places = sorted({os.path.abspath(info["out"])} | {os.path.abspath(d) for d in info["deps"]}, key=len, reverse=True)
    build_dir = os.path.dirname(os.path.dirname(os.path.abspath(info["out"])))  # <target>/<profile>/deps -> <target>
    out, index = [], 0
    while index < len(args):
        arg = args[index]
        if arg == "--extern":
            out.append("--extern " + args[index + 1].partition("=")[0])
            index += 2
            continue
        if arg.startswith(("--color", "--diagnostic-width")):  # how messages are drawn; their format (--error-format, --json) stays in the key: the messages are replayed
            index += 1
            continue
        word = arg
        for place in places:
            word = word.replace(place, OUT_WORD)
        if build_dir in word:
            return None
        out.append(word)
        index += 1
    return out


def _extern_word(path, root):
    """What an `--extern` file contributes to the key: the store entry a link points into, else the hash of the file's content."""
    real = os.path.realpath(path)
    objects = os.path.join(os.path.realpath(root), "objects") + os.sep
    if real.startswith(objects):
        return "store:" + real[len(objects):]
    return "file:" + _file_hash(real, root)


# [@ANCHOR: crate_store:first_key]
def first_key(rustc, args, info, root, environ, cwd):
    """The first key of an invocation (see the module text), or None when it cannot be stored (the compiler does not answer `-vV`,
    the build directory is named in an argument, or an `--extern` file is missing)."""
    compiler = compiler_id(rustc, root)
    normal = _normal_args(args, info)
    if compiler is None or normal is None:
        return None
    try:
        externs = sorted("%s=%s" % (name, _extern_word(path, root)) for name, path in info["externs"] if path)
    except OSError:
        return None
    return _digest("v2", compiler, "\0".join(normal), cwd, "\0".join(externs), "\0".join("%s=%s" % (n, environ.get(n, "")) for n in RUSTC_ENV))


# [@ANCHOR: crate_store:read_dep_info]
def read_dep_info(path):
    """(files, envs) of a rustc dep-info file: the files the compile read (from the first rule, with `\\ ` unescaped) and the
    environment variables it read ({name: value, or None when it was unset}) from the `# env-dep:` lines."""
    files, envs = [], {}
    with open(path, encoding="utf-8") as handle:
        lines = handle.read().splitlines()
    for line in lines:
        if line.startswith("# env-dep:"):
            name, eq, value = line[len("# env-dep:"):].partition("=")
            envs[name] = value.replace("\\n", "\n").replace("\\\\", "\\") if eq else None
    for line in lines:
        if line and not line.startswith("#") and ": " in line:
            rest = line.split(": ", 1)[1]
            files = [part.replace("\0", " ") for part in rest.replace("\\ ", "\0").split()]
            break
    return files, envs


def _output_names(info):
    stem = info["name"] + info["extra"]
    names = {"d": stem + ".d"}
    if "link" in info["emit"]:
        names["rlib"] = "lib%s.rlib" % stem
    if "metadata" in info["emit"]:
        names["rmeta"] = "lib%s.rmeta" % stem
    return names


# [@ANCHOR: crate_store:generated_dir]
def generated_dir(info, environ):
    """The crate's OUT_DIR (where its build script wrote) when it is set and lies in this build directory, else None."""
    out_dir = environ.get("OUT_DIR", "")
    build = os.path.dirname(os.path.dirname(os.path.abspath(info["out"])))
    return out_dir if out_dir and os.path.abspath(out_dir).startswith(build + os.sep) else None


def _input_word(path, gen, root):
    """What an input file contributes to an entry: size and mtime for a registry source (they do not change), the content hash for a
    file under GEN_WORD (the build script writes it anew in every build directory)."""
    if path.startswith(GEN_WORD + os.sep):
        return "hash:" + _file_hash(os.path.join(gen, path[len(GEN_WORD) + 1:]), root)
    return _stat_word(path)


def _matches(entry, environ, gen, root):
    try:
        if any(path.startswith(GEN_WORD + os.sep) for path in entry["files"]) and not gen:
            return False
        return all(_input_word(path, gen, root) == word for path, word in entry["files"].items()) and all(environ.get(name) == value for name, value in entry["envs"].items())
    except OSError:
        return False


# [@ANCHOR: crate_store:lookup]
def lookup(root, key, environ, gen=None):
    """The entry directory for `key` whose recorded files and environment still match, or None. `gen` is this build's OUT_DIR
    (`generated_dir`): an entry that read generated files matches when the files of the same names there have the same content."""
    try:
        with open(os.path.join(root, "manifests", key + ".json"), encoding="utf-8") as handle:
            entries = json.load(handle)
    except (OSError, ValueError):
        return None
    for entry in entries:
        directory = os.path.join(root, "objects", entry["object"])
        if _matches(entry, environ, gen, root) and os.path.isfile(os.path.join(directory, "meta.json")):
            return directory
    return None


# [@ANCHOR: crate_store:register]
def register(root, directory):
    """Tell the store that `directory` holds (or will hold) links into it: one file per directory in `<root>/builds/`, which the
    cleaner reads. Idempotent. The wrapper registers each build directory itself; a tool that moves linked files elsewhere (the warm
    overlay, when it keeps a run's upper directory as a layer) registers the new place."""
    directory = os.path.abspath(directory)
    note = os.path.join(root, "builds", _digest(directory))
    if not os.path.exists(note):
        _write_atomic(note, directory + "\n")


def _note_build(root, out):
    """Register the build directory of the output directory `out` (`<build>/<profile>/deps`)."""
    register(root, os.path.dirname(os.path.dirname(os.path.abspath(out))))


# [@ANCHOR: crate_store:own_copy]
def own_copy(source, target, mode=0o644):
    """Make `target` a file of its own with the content of `source` and the time of now, replacing what is there. On a file system
    that can share data between files (btrfs, where the store and the build directories are) nothing but metadata is written; across
    file systems (a build inside an overlay) the content is copied. Raises OSError when it cannot be written."""
    tmp = "%s.%d.%d" % (target, os.getpid(), time.monotonic_ns())
    try:
        with open(source, "rb") as src, open(tmp, "wb") as dst:
            try:
                fcntl.ioctl(dst.fileno(), FICLONE, src.fileno())
            except OSError:
                shutil.copyfileobj(src, dst, 1 << 20)
        os.chmod(tmp, mode)
        give(tmp)
        os.replace(tmp, target)
    except OSError:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def _own_kind(names):
    """Which output is this build directory's own file and not a link: the rmeta, or the rlib of a compile that makes no rmeta.
    cargo calls a crate stale when a dependency's output is newer than every output of the crate. A proc macro, a build script and
    each crate that is not stored are made anew in every build directory, so a crate that depends on one needs an output as new
    as this build; a link shows the time of the stored file, made at some earlier build."""
    return "rmeta" if "rmeta" in names else "rlib"


def _replace_link(target, link):
    tmp = "%s.%d.%d" % (link, os.getpid(), time.monotonic_ns())
    os.symlink(target, tmp)
    os.replace(tmp, link)


# [@ANCHOR: crate_store:use_entry]
def use_entry(root, directory, info, stdout=None, stderr=None, environ=None):
    """A hit: link the entry's outputs into the output directory, write the dep-info file with this directory's paths, replay what
    rustc printed, and note the use. Returns 0."""
    stdout, stderr = stdout or sys.stdout, stderr or sys.stderr
    out = os.path.abspath(info["out"])
    environ = os.environ if environ is None else environ
    gen = generated_dir(info, environ) or GEN_WORD
    _note_build(root, out)  # registered and marked used BEFORE the links are made: the cleaner never sees an unregistered link
    _touch(os.path.join(root, "used", os.path.basename(directory)))
    names = _output_names(info)
    for kind, name in names.items():
        if kind == "d":
            with open(os.path.join(directory, "dep-info"), encoding="utf-8") as handle:
                _write_atomic(os.path.join(out, name), handle.read().replace(OUT_WORD, out).replace(GEN_WORD, gen))
        elif kind == _own_kind(names):
            own_copy(os.path.join(directory, kind), os.path.join(out, name))
        else:
            _replace_link(os.path.join(directory, kind), os.path.join(out, name))
    with open(os.path.join(directory, "meta.json"), encoding="utf-8") as handle:
        meta = json.load(handle)
    stdout.write(meta["stdout"].replace(OUT_WORD, out).replace(GEN_WORD, gen))
    stderr.write(meta["stderr"].replace(OUT_WORD, out).replace(GEN_WORD, gen))
    return 0


def _touch(path):
    _new_file(path)
    with open(path, "a", encoding="utf-8"):
        pass
    os.utime(path)


def _floor_gb(environ):
    """The free-space floor in GB from HAMS_CRATE_STORE_FREE_FLOOR_GB. Raises StoreError when it is unset or is not a finite number of zero or more."""
    try:
        value = float(environ.get(FLOOR_ENV, ""))
    except ValueError:
        value = math.nan
    if math.isfinite(value) and value >= 0:
        return value
    raise StoreError("crate_store: %s is not set to a number of GB, zero or more (the free space below which nothing is added to the store)." % FLOOR_ENV)


# [@ANCHOR: crate_store:add_entry]
def add_entry(root, key, info, text_out, text_err, environ):
    """After a successful compile: move the outputs into a new read-only entry (a rename, or one copy when the output directory is
    on another file system) and link them back. Returns the entry directory, or
    None with nothing changed when the crate cannot be stored (it read a file outside its registry directory and its OUT_DIR), the disk is
    under its floor (a line in `<root>/ALERT` and on standard error), or another build published the same entry first."""
    out = os.path.abspath(info["out"])
    names = _output_names(info)
    files, envs = read_dep_info(os.path.join(out, names["d"]))
    crate_dir = REGISTRY_RE.match(os.path.abspath(info["source"])).group(1) + os.sep
    gen = generated_dir(info, environ)
    sources = {}
    for path in files:
        full = os.path.abspath(path)
        if full.startswith(crate_dir):
            sources[full] = full
        elif gen and full.startswith(os.path.abspath(gen) + os.sep):
            sources[full] = os.path.join(GEN_WORD, os.path.relpath(full, os.path.abspath(gen)))
        elif full != os.path.join(out, names["d"]):
            return None
    if gen:
        envs.pop("OUT_DIR", None)  # differs per build directory; the generated files it led to are compared by content

    def stored(text):
        text = text.replace(out, OUT_WORD)
        return text.replace(os.path.abspath(gen), GEN_WORD) if gen else text
    usage = shutil.disk_usage(root)
    if usage.free < _floor_gb(environ) * 1024 ** 3:
        _alert(root, "%.0f GB free under %s is below the floor of %s GB: nothing is added, builds go on unsaved" % (usage.free / 1024 ** 3, root, environ[FLOOR_ENV]))
        return None
    entry = {"files": {name: ("hash:" + _file_hash(full, root) if name != full else _stat_word(full)) for full, name in sources.items()}, "envs": envs}
    entry["object"] = _digest(key, json.dumps(entry, sort_keys=True))
    final = os.path.join(root, "objects", entry["object"])
    if not os.path.isdir(final):
        tmp = os.path.join(root, "tmp", "entry-%d-%d" % (os.getpid(), time.monotonic_ns()))
        moved = []
        try:
            os.makedirs(tmp)
            give(tmp)
            for kind, name in names.items():
                if kind == "d":
                    with open(os.path.join(out, name), encoding="utf-8") as handle:
                        _write_atomic(os.path.join(tmp, "dep-info"), stored(handle.read()))
                elif kind == _own_kind(names):
                    own_copy(os.path.join(out, name), os.path.join(tmp, kind))  # the build directory keeps the compiler's file
                else:
                    try:
                        os.rename(os.path.join(out, name), os.path.join(tmp, kind))  # same file system: no data is written
                        moved.append((os.path.join(tmp, kind), os.path.join(out, name)))
                    except OSError:  # the output directory is on another file system (an overlay): one copy
                        shutil.copy2(os.path.join(out, name), os.path.join(tmp, kind))
            _write_atomic(os.path.join(tmp, "meta.json"), json.dumps({
                "crate": info["name"], "source": crate_dir.rstrip(os.sep), "stdout": stored(text_out), "stderr": stored(text_err),
                "made": time.strftime("%Y-%m-%dT%H:%M:%S")}))
            for name in os.listdir(tmp):
                os.chmod(os.path.join(tmp, name), 0o444)
                give(os.path.join(tmp, name))  # a moved or copied output is still the builder's
            os.rename(tmp, final)  # the directory is made read-only after the rename: a read-only directory cannot be moved to another parent
            os.chmod(final, 0o555)
        except OSError:
            if not os.path.isdir(final):  # not "another build published it first": give the build its outputs back, then report
                for kept, original in moved:
                    os.chmod(kept, 0o644)
                    os.rename(kept, original)
                shutil.rmtree(tmp, ignore_errors=True)
                raise
            shutil.rmtree(tmp, ignore_errors=True)
    _note_build(root, out)
    _touch(os.path.join(root, "used", entry["object"]))
    for kind, name in names.items():
        if kind not in ("d", _own_kind(names)):
            _replace_link(os.path.join(final, kind), os.path.join(out, name))
    manifest = os.path.join(root, "manifests", key + ".json")
    try:
        with open(manifest, encoding="utf-8") as handle:
            entries = json.load(handle)
    except (OSError, ValueError):
        entries = []
    if not any(item["object"] == entry["object"] for item in entries):
        _write_atomic(manifest, json.dumps(entries + [entry]))
    return final


def _alert(root, text):
    """One dated line in `<root>/ALERT` and, as a warning, on standard error (cargo shows it only when the compile fails)."""
    line = "%s crate_store: %s\n" % (time.strftime("%Y-%m-%dT%H:%M:%S"), text)
    try:
        _new_file(os.path.join(root, "ALERT"))
        with open(os.path.join(root, "ALERT"), "a", encoding="utf-8") as handle:
            handle.write(line)
    except OSError:
        pass
    sys.stderr.write("warning: " + line)


def _count(root, word):
    """One word per invocation in `<root>/counts.log`; at COUNTS_MAX_BYTES the file becomes `counts.log.1` and a new one starts."""
    path = os.path.join(root, "counts.log")
    try:
        if os.path.getsize(path) >= COUNTS_MAX_BYTES:
            os.replace(path, path + ".1")
    except OSError:
        pass
    _new_file(path)
    with open(path, "a", encoding="utf-8") as handle:
        handle.write(word + "\n")


# [@ANCHOR: crate_store:wrap]
def wrap(argv, environ=None, cwd=None):
    """The wrapper: `argv` is the compiler and its arguments. Returns the exit code. An invocation the store does not handle runs
    the compiler in place of this process. Before a compile the outputs that are links into the store are removed (rustc refuses
    to replace a read-only file, and must never write through a link)."""
    environ = os.environ if environ is None else environ
    cwd = cwd or os.getcwd()
    root = store_root(environ)
    _floor_gb(environ)  # unset: stop now, not after a compile
    rustc, args = argv[0], argv[1:]
    info = parse(args)
    key = first_key(rustc, args, info, root, environ, cwd) if info else None
    gen = generated_dir(info, environ) if info else None
    if gen:
        # The path of a generated file goes into the crate (debug information, panic messages). Told to write a fixed word for
        # OUT_DIR, rustc makes the same crate in every build directory, so the crate can be shared and its dependents get hits.
        args = args + ["--remap-path-prefix=%s=%s" % (os.path.abspath(gen), GEN_REMAP)]
        key = key and _digest(key, "generated")
    if info:
        out = os.path.abspath(info["out"])
        for name in _output_names(info).values():
            if os.path.islink(os.path.join(out, name)):
                os.unlink(os.path.join(out, name))
    if not key:
        _count(root, "passed" if not info else "unkeyed")
        os.execvp(rustc, [rustc] + args)
    found = lookup(root, key, environ, gen)
    if found:
        _count(root, "hit")
        return use_entry(root, found, info, environ=environ)
    # close_fds=False: rustc takes cargo's jobserver pipe from this process. Its messages are passed on only after the outputs are in
    # the store and linked back: cargo starts the dependents when it reads the "artifact" lines, and the files must be there then.
    done = subprocess.run([rustc] + args, capture_output=True, text=True, close_fds=False)
    word = "failed"
    try:
        if done.returncode == 0:
            word = "stored" if add_entry(root, key, info, done.stdout, done.stderr, environ) else "not-stored"
    except OSError as error:  # the store could not be written: the outputs are back in place and the build goes on unsaved
        word = "store-error"
        _alert(root, "could not store %s: %s" % (info["name"], error))
    finally:
        sys.stdout.write(done.stdout)
        sys.stderr.write(done.stderr)
    _count(root, word)
    return done.returncode


def stats(root):
    counts = {}
    try:
        with open(os.path.join(root, "counts.log"), encoding="utf-8") as handle:
            for line in handle:
                counts[line.strip()] = counts.get(line.strip(), 0) + 1
    except OSError:
        pass
    objects = os.listdir(os.path.join(root, "objects"))
    size = sum(os.lstat(os.path.join(root, "objects", name, part)).st_size for name in objects for part in os.listdir(os.path.join(root, "objects", name)))
    return "crate store %s: %d entries, %.2f GB; wrapper: %s" % (root, len(objects), size / 1024 ** 3, ", ".join("%s %d" % item for item in sorted(counts.items())) or "no runs")


def main(argv):
    try:
        if argv == ["--stats"]:
            print(stats(store_root()))
            return 0
        if not argv:
            print(__doc__.strip().split("\n\n")[0], file=sys.stderr)
            return 2
        return wrap(argv)
    except StoreError as error:
        print("error: %s" % error, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
