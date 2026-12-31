#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""Choose the newest Python packages the project needs and record them in python_constraints.txt.

Run on a throwaway test host (hams_com devbox_tools/pkgtest_container.py), never a dev box or production:

    python_constraints.py roots                 the distributions the project asks for, one per line
    python_constraints.py resolve [--install]   write python_constraints.txt: the newest set that fits together and
                                                the holds in python_constraints.holds; with --install, install it too

The roots are what the Debian odoo package and the test-environment's apt list bring in as python3-* packages, plus the
pip lists in infrastructure.py and requirements-test.txt; `resolve` asks pip for their dependencies and records a
sha256 for every file. A package held back is a line in python_constraints.holds, `name<version  # why`.
"""
import argparse
import importlib.metadata
import json
import os
import re
import subprocess
import sys
import tempfile

import infrastructure

TOOLS = os.path.dirname(os.path.abspath(__file__))
CONSTRAINTS = os.path.join(TOOLS, "python_constraints.txt")
HOLDS = os.path.join(TOOLS, "python_constraints.holds")
NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*")
# Operating-system tools that happen to be Python: apt keeps these current.
OS_TOOLS = {"certbot-nginx", "stdeb"}
PYTHON_METADATA = re.compile(r"\.(?:dist|egg)-info(?:/(?:METADATA|PKG-INFO))?$")


def normalize(name):
    return re.sub(r"[-_.]+", "-", name).lower()


def requirement_names(lines):
    """The distribution names a requirement list or requirements file asks for."""
    found = set()
    for line in lines:
        match = NAME.match(line.strip())
        if match:
            found.add(normalize(match.group(0)))
    return found


def apt_python_packages(depends_field, manifest):
    """The python3-* package names in a Debian Depends field and in the manifest's apt lists."""
    names = set(re.findall(r"\bpython3-[a-z0-9.+-]+", depends_field))
    for key in ("apt_packages", "test_environment_apt_packages"):
        for spec in manifest.get(key, []):
            spec = spec if isinstance(spec, str) else spec.get("name", "")
            names.update(re.findall(r"^python3-[a-z0-9.+-]+", spec))
    return names


def closure(packages, table):
    """`packages` and every python3-* package they depend on, however far. `table` is
    `dpkg-query -W -f='${Package}\\t${Provides}\\t${Depends}\\n'`; a virtual name stands for whatever provides it."""
    depends, providers = {}, {}
    for line in table.splitlines():
        package, provides, needs = (line.split("\t") + ["", ""])[:3]
        depends[package] = re.findall(r"\bpython3-[a-z0-9.+-]+", needs)
        for name in re.findall(r"\bpython3-[a-z0-9.+-]+", provides):
            providers.setdefault(name, []).append(package)
    found, waiting = set(), list(packages)
    while waiting:
        name = waiting.pop()
        if name not in found:
            found.add(name)
            waiting += depends.get(name, []) + providers.get(name, [])
    return found


def distributions_of(apt_packages, run=subprocess.run):
    """{distribution} installed by those Debian packages, read from the metadata files they own."""
    found = set()
    for package in sorted(apt_packages):
        listed = run(["dpkg", "-L", package], capture_output=True, text=True)
        for path in listed.stdout.splitlines():
            if not PYTHON_METADATA.search(path) or "/dist-packages/" not in path:
                continue
            if os.path.isdir(path):
                path = os.path.join(path, "METADATA" if path.endswith(".dist-info") else "PKG-INFO")
            try:
                with open(path, encoding="utf-8", errors="replace") as handle:
                    header = re.search(r"^Name: (\S+)", handle.read(), re.MULTILINE)
            except OSError:
                continue
            if header:
                found.add(normalize(header.group(1)))
    return found


def roots():
    depends = subprocess.run(["dpkg-query", "-W", "-f=${Depends}, ${Recommends}", "odoo"],
                             check=True, capture_output=True, text=True).stdout
    packages = apt_python_packages(depends, infrastructure.MANIFEST)
    table = subprocess.run(["dpkg-query", "-W", "-f=${Package}\\t${Provides}\\t${Depends}\\n"],
                           check=True, capture_output=True, text=True).stdout
    names = distributions_of(closure(packages, table))
    # Imported by daemons and ham_onboarding; comes from apt or pip depending on the host, so no list above names it.
    names.add("pymupdf")
    names |= requirement_names(infrastructure.RUNTIME_PIP_PACKAGES + infrastructure.TEST_PIP_PACKAGES)
    with open(os.path.join(TOOLS, "requirements-test.txt"), encoding="utf-8") as handle:
        names |= requirement_names(handle.read().splitlines())
    return names - OS_TOOLS


def render(report, holds_text):
    """The constraints file for a `pip install --report` result."""
    lines = [
        "# Written by python_constraints.py resolve; do not edit. Held packages and the reasons: python_constraints.holds.",
        "# Install: python3 -m pip install --break-system-packages --ignore-installed --require-hashes -r THIS_FILE",
    ]
    lines += ["# held: " + line for line in holds_text.splitlines() if line.strip() and not line.startswith("#")]
    pins = {}
    for item in report["install"]:
        name = normalize(item["metadata"]["name"])
        digest = item["download_info"].get("archive_info", {}).get("hashes", {}).get("sha256")
        if not digest:
            raise RuntimeError("pip gave no sha256 for %s" % name)
        pins[name] = "%s==%s --hash=sha256:%s" % (name, item["metadata"]["version"], digest)
    return "\n".join(lines + [pins[name] for name in sorted(pins)]) + "\n"


def resolve(install):
    holds_text = ""
    if os.path.exists(HOLDS):
        with open(HOLDS, encoding="utf-8") as handle:
            holds_text = handle.read()
    index = {normalize(d.metadata["Name"]) for d in importlib.metadata.distributions() if d.metadata["Name"]}
    wanted = sorted(roots() & index)
    with tempfile.TemporaryDirectory() as scratch:
        report_path = os.path.join(scratch, "report.json")
        command = [sys.executable, "-m", "pip", "install", "--dry-run", "--ignore-installed", "--break-system-packages",
                   "--report", report_path]
        if holds_text:
            command += ["-c", HOLDS]
        subprocess.run(command + wanted, check=True)
        with open(report_path, encoding="utf-8") as handle:
            text = render(json.load(handle), holds_text)
    with open(CONSTRAINTS, "w", encoding="utf-8") as handle:
        handle.write(text)
    if install:
        subprocess.run([sys.executable, "-m", "pip", "install", "--break-system-packages", "--ignore-installed",
                        "--require-hashes", "-r", CONSTRAINTS], check=True)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("roots")
    commands.add_parser("resolve").add_argument("--install", action="store_true")
    args = parser.parse_args(argv)
    if args.command == "roots":
        print("\n".join(sorted(roots())))
    else:
        resolve(args.install)
    return 0


if __name__ == "__main__":
    sys.exit(main())
