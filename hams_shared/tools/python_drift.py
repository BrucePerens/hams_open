#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""List where the Python packages Odoo can import differ between this host and another (production).

    python_drift.py list                    name==version, one per line, as /usr/bin/python3 -s imports them
    python_drift.py compare HOST            this host against HOST, read over ssh (nothing is written there)
    python_drift.py compare --file LIST     this host against a saved `list`

`compare` exits 1 when anything differs. -s leaves out the developer's ~/.local, which the Odoo service never sees.
When two copies of a package are installed, the first on sys.path is listed: that is the one imported.
ssh options go in --ssh, for example --ssh "ssh -i KEY".
"""
import argparse
import importlib.metadata
import re
import shlex
import subprocess
import sys

PYTHON = "/usr/bin/python3"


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
    args = parser.parse_args(argv)
    if args.command == "list":
        print("\n".join("%s==%s" % item for item in sorted(installed().items())))
        return 0
    if bool(args.host) == bool(args.file):
        parser.error("compare takes a HOST or --file, not both or neither")
    if args.file:
        with open(args.file, encoding="utf-8") as handle:
            there = parse(handle.read())
    else:
        there = parse(remote_list(args.host, args.ssh))
    if not there:
        raise RuntimeError("the other side listed no packages")
    here = parse(subprocess.run([PYTHON, "-s", __file__, "list"], check=True, capture_output=True, text=True).stdout)
    lines = differences(here, there)
    print("\n".join(lines) if lines else "no differences")
    print("%d of %d packages differ" % (len(lines), len(set(here) | set(there))))
    return 1 if lines else 0


if __name__ == "__main__":
    sys.exit(main())
