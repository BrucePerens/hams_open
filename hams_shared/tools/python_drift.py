#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""List where the Python packages Odoo can import differ between this host and another (production).

    python_drift.py list                    name==version, one per line, as /usr/bin/python3 -s imports them
    python_drift.py compare HOST            this host against HOST, read over ssh (nothing is written there)
    python_drift.py compare --file LIST     this host against a saved `list`
    python_drift.py pinned [HOST]           HOST (default: this one) against python_constraints.txt, the versions that
                                            passed the tests (python_constraints.py writes it)

`compare` exits 1 when anything differs. -s leaves out the developer's ~/.local, which the Odoo service never sees.
When two copies of a package are installed, the first on sys.path is listed: that is the one imported.
ssh options go in --ssh, for example --ssh "ssh -i KEY".
"""
import argparse
import importlib.metadata
import os
import re
import shlex
import subprocess
import sys

PYTHON = "/usr/bin/python3"
# Not __file__-relative when `list` is sent to another host on stdin, where only `list` runs.
CONSTRAINTS = os.path.join(os.path.dirname(os.path.abspath(globals().get("__file__", "."))), "python_constraints.txt")


def installed(distributions=None):
    """{normalized name: version}, the first copy on the path winning."""
    found = {}
    for distribution in distributions if distributions is not None else importlib.metadata.distributions():
        name = distribution.metadata["Name"]
        if name:
            found.setdefault(re.sub(r"[-_.]+", "-", name).lower(), distribution.version)
    return found


def parse(text):
    return dict(line.split("==", 1) for line in text.split() if "==" in line)


def differences(here, there):
    """One line per package that is not the same version on both."""
    return [
        "%-32s here %-20s there %s" % (name, here.get(name, "-"), there.get(name, "-"))
        for name in sorted(set(here) | set(there))
        if here.get(name) != there.get(name)
    ]


def off_pins(pins, there):
    """One line per pinned package that the host does not have at that version. Others it has are not listed."""
    return ["%-32s pinned %-20s has %s" % (name, version, there.get(name, "-"))
            for name, version in sorted(pins.items()) if there.get(name) != version]


def pinned(text):
    """{name: version} of a constraints file (comments and hashes left out)."""
    return dict(re.findall(r"^([a-z0-9][a-z0-9-]*)==(\S+)", text, re.MULTILINE))


def local_list():
    return subprocess.run([PYTHON, "-s", __file__, "list"], check=True, capture_output=True, text=True).stdout


def remote_list(host, ssh="ssh", run=subprocess.run):
    """`list` on `host`: this file is sent on stdin, so nothing has to be installed or written there."""
    with open(__file__, "rb") as handle:
        source = handle.read()
    done = run(shlex.split(ssh) + [host, "%s -s - list" % PYTHON], input=source, capture_output=True, timeout=120)
    if done.returncode != 0:
        raise RuntimeError("ssh to %s failed: %s" % (host, done.stderr.decode(errors="replace").strip()))
    return done.stdout.decode()


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("list")
    compare = commands.add_parser("compare")
    compare.add_argument("host", nargs="?")
    compare.add_argument("--file")
    compare.add_argument("--ssh", default="ssh")
    against = commands.add_parser("pinned")
    against.add_argument("host", nargs="?")
    against.add_argument("--ssh", default="ssh")
    args = parser.parse_args(argv)
    if args.command == "list":
        print("\n".join("%s==%s" % item for item in sorted(installed().items())))
        return 0
    if args.command == "pinned":
        with open(CONSTRAINTS, encoding="utf-8") as handle:
            pins = pinned(handle.read())
        if not pins:
            raise RuntimeError("%s pins nothing" % CONSTRAINTS)
        lines = off_pins(pins, parse(remote_list(args.host, args.ssh) if args.host else local_list()))
        print("\n".join(lines) if lines else "no differences")
        print("%d of %d pinned packages differ" % (len(lines), len(pins)))
        return 1 if lines else 0
    if bool(args.host) == bool(args.file):
        parser.error("compare takes a HOST or --file, not both or neither")
    if args.file:
        with open(args.file, encoding="utf-8") as handle:
            there = parse(handle.read())
    else:
        there = parse(remote_list(args.host, args.ssh))
    if not there:
        raise RuntimeError("the other side listed no packages")
    here = parse(local_list())
    lines = differences(here, there)
    print("\n".join(lines) if lines else "no differences")
    print("%d of %d packages differ" % (len(lines), len(set(here) | set(there))))
    return 1 if lines else 0


if __name__ == "__main__":
    sys.exit(main())
