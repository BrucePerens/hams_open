#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""
Standalone check script for a `pager.check` record of type "synthetic": reports when the installed Odoo build is old, or a newer
nightly build is available.

Odoo's package is on hold and upgraded by hand (`odoo_upgrade.py`), and `unattended-upgrades` covers Debian origins only, so nothing
else says how old the running Odoo core is, or that a newer nightly (which carries upstream security fixes) is waiting. The Odoo
nightly package version ends in its build date (19.0.20261107 is the build of 2026-11-07); the age comes from that and the candidate
version comes from `apt-cache policy odoo`.

Fails with severity `low` (recorded, does not page; the ladder of check_auth_cert_expiry.py) when the installed build is older than
`--max-age-days` (default 30; Bruce's call, 2026-12-04 to-do) or the candidate is a newer build. Read Odoo's security advisories at each
upgrade. A package that cannot be queried is `high`: a host that reports nothing is not a host that is
current. The message is on stderr after `SEVERITY:`; only its first 100 characters reach the monitor.

Usage (the pager.check "script" field): check_odoo_build_age.py [--max-age-days 30] [--package odoo]
"""

import argparse
import datetime
import re
import subprocess
import sys

DEFAULT_MAX_AGE_DAYS = 30
_BUILD_DATE = re.compile(r"\.(\d{8})(?:[^0-9]|$)")


# [@ANCHOR: pager_duty:odoo_build_date]
def build_date(version):
    """The date a nightly package version names (`19.0.20261107` -> 2026-11-07), or None when it names none."""
    found = _BUILD_DATE.search(version or "")
    if not found:
        return None
    try:
        return datetime.datetime.strptime(found.group(1), "%Y%m%d").date()
    except ValueError:
        return None


# [@ANCHOR: pager_duty:odoo_build_versions]
def package_versions(package):
    """(installed, candidate) from `apt-cache policy`; either is None when apt says "(none)" or the package is unknown."""
    out = subprocess.run(["apt-cache", "policy", package], capture_output=True, text=True, timeout=30, check=True).stdout
    found = {}
    for line in out.splitlines():
        key, _, value = line.strip().partition(":")
        if key in ("Installed", "Candidate"):
            found[key] = None if value.strip() == "(none)" else value.strip()
    return found.get("Installed"), found.get("Candidate")


# [@ANCHOR: pager_duty:odoo_build_problem]
def problem(installed, candidate, today, max_age_days=DEFAULT_MAX_AGE_DAYS):
    """None when the installed build is recent and current; else (severity, message)."""
    built = build_date(installed)
    if built is None:
        return "high", f"cannot read an Odoo build date from installed version {installed!r}"
    age = (today - built).days
    newer = build_date(candidate)
    if newer and newer > built:
        return "low", f"newer Odoo build available: {candidate} (installed {installed}, {age} days old)"
    if age > max_age_days:
        return "low", f"Odoo build {installed} is {age} days old (limit {max_age_days})"
    return None


# [@ANCHOR: pager_duty:odoo_build_main]
def main(argv=None, today=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--max-age-days", type=int, default=DEFAULT_MAX_AGE_DAYS)
    parser.add_argument("--package", default="odoo")
    args = parser.parse_args(argv)
    try:
        installed, candidate = package_versions(args.package)
    except (OSError, subprocess.SubprocessError) as e:
        print("SEVERITY:high", file=sys.stderr)
        print(f"cannot query the {args.package} package: {e}", file=sys.stderr)
        return 1
    if not installed:
        print("SEVERITY:high", file=sys.stderr)
        print(f"{args.package} is not installed", file=sys.stderr)
        return 1
    found = problem(installed, candidate, today or datetime.date.today(), args.max_age_days)
    if found:
        print(f"SEVERITY:{found[0]}", file=sys.stderr)
        print(found[1], file=sys.stderr)
        return 1
    print(f"Odoo build {installed} is current and under {args.max_age_days} days old")
    return 0


if __name__ == "__main__":
    sys.exit(main())
