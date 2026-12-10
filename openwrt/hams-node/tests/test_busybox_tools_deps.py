# SPDX-License-Identifier: GPL-2.0-or-later
"""Stock OpenWrt busybox (24.10/25.12 defaults) has no od, base64, timeout or stat, and its nc has no -u or -w.
Every package whose shipped shell script calls one of them must depend, itself or through a hams-node dependency, on the package that provides it."""

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
# command pattern -> the package that provides it (nc -u: socat)
NEEDS = {
    r"(^|[|;&(`]|\$\(|\s)od\s+-": "coreutils-od",
    r"(^|[|;&(`]|\$\(|\s)(?<!openssl )base64\s+-d": "coreutils-base64",
    r"(^|[|;&(`]|\$\(|\s)timeout\s+[0-9]": "coreutils-timeout",
    r"(^|[|;&(`]|\$\(|\s)stat\s+-[cf]": "coreutils-stat",
    r"(^|[|;&(`]|\$\(|\s)nc\s+-u": "socat",
}


def packages():
    out = {}
    for mk in (ROOT / "pkg").glob("*.mk"):
        text = mk.read_text()
        name = re.search(r"define Package/(\S+)\n", text).group(1)
        deps = set(re.findall(r"\+([\w-]+)", re.search(r"DEPENDS:=(.*)", text).group(1))) if "DEPENDS:=" in text else set()
        files = re.findall(r"\./(files/\S+)", text)
        out[name] = (deps, files)
    return out


def closure(pkgs, name, seen=None):
    seen = seen if seen is not None else set()
    for d in pkgs.get(name, (set(), []))[0]:
        if d not in seen:
            seen.add(d)
            closure(pkgs, d, seen)
    return seen


class BusyboxTools(unittest.TestCase):
    maxDiff = None

    def test_shipped_scripts_depend_on_what_stock_busybox_lacks(self):
        pkgs = packages()
        bad = []
        for name, (_, files) in pkgs.items():
            have = closure(pkgs, name)
            for f in files:
                p = ROOT / f
                if not p.is_file():
                    continue
                for line in p.read_text(errors="replace").splitlines():
                    if line.lstrip().startswith("#"):
                        continue
                    for pat, pkg in NEEDS.items():
                        if re.search(pat, line) and pkg not in have:
                            bad.append(f"{name}: {f} needs {pkg}: {line.strip()[:80]}")
        self.assertEqual(sorted(set(bad)), [])


if __name__ == "__main__":
    unittest.main()
