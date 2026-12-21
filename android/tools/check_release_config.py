#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. All Rights Reserved.
"""Checks the Android release configuration: signing material comes only from the environment, nothing secret is committed, the manifest asks for
no permission the store form does not justify. Usage: check_release_config.py [android_dir]. Exit 0 = fine."""
import pathlib
import re
import sys

ALLOWED_PERMISSIONS = {
    "android.permission.INTERNET", "android.permission.ACCESS_NETWORK_STATE", "android.permission.FOREGROUND_SERVICE", "android.permission.BLUETOOTH_CONNECT",
}


def check(android):
    android = pathlib.Path(android)
    problems = []
    gradle = (android / "app/build.gradle.kts").read_text()
    for key in ("storePassword", "keyPassword", "keyAlias", "storeFile"):
        line = re.search(r"%s\s*=\s*(.*)" % key, gradle)
        if not line:
            problems.append("release signing does not set %s" % key)
        elif key != "storeFile" and "environmentVariable" not in line.group(1):
            problems.append("%s must come from the environment, not the file" % key)
    for path in android.rglob("*"):
        if path.is_file() and path.suffix in (".jks", ".keystore", ".p12", ".pfx", ".pem", ".key") and "build" not in path.parts:
            problems.append("key material committed: %s" % path)
    manifest = (android / "app/src/main/AndroidManifest.xml").read_text()
    found = set(re.findall(r'uses-permission android:name="([^"]+)"', manifest))
    for extra in sorted(found - ALLOWED_PERMISSIONS):
        problems.append("permission %s has no store justification (docs/runbooks/PHONE_STORES.md in hams_com)" % extra)
    return problems


def main(argv=None):
    args = sys.argv[1:] if argv is None else argv
    problems = check(args[0] if args else pathlib.Path(__file__).resolve().parents[1])
    for p in problems:
        sys.stderr.write("check_release_config: %s\n" % p)
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
