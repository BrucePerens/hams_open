#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""Run prefork_stage's checks against Odoo started by systemd, as the shipped odoo.service with production's drop-in.

For a throwaway test host that has its own systemd (hams_com devbox_tools/pkgtest_container.py), as root:

    sandbox_stage.py --source DIR [--modules a,b] [--daemons-only]      DIR holds the hams_open and hams_com checkouts

Then each daemon's program is loaded under its own unit (daemon_unit_stage.py); --daemons-only does only that.

test.py serves its database from a private namespace that systemd cannot see, so this installs its own database
(`hams_sandbox`) into the host's PostgreSQL. The code is copied under /opt/hams as on hams1 (ProtectHome hides /home).
The unit is the Debian package's, plus the drop-in provisioning writes on hams1; one more drop-in changes only the
command line, to prefork_stage's. After the checks, the running service's mount namespace is probed: writes outside
ReadWritePaths must be refused and writes inside it must work. Refuses a production host.
"""
import argparse
import glob
import os
import secrets
import shlex
import subprocess
import sys
import time

import daemon_unit_stage
import infrastructure
import prefork_stage
import provision_test_environment

DATABASE = "hams_sandbox"
STAGE = "/opt/hams/stage"
LOG = "/var/log/odoo/sandbox-stage.log"
CONF = "/etc/odoo/odoo.conf"
ODOO = "/usr/bin/odoo"
UNIT = "odoo.service"
STAGE_DROPIN = "/etc/systemd/system/odoo.service.d/zz-sandbox-stage.conf"
PYCACHE_UNIT = "/etc/systemd/system/hams-pycache.service"
# The stage's own key file: /opt/hams/etc/core.env belongs to the host's provisioning and test.py.
STAGE_ENV = STAGE + "/stage.env"
MUST_REFUSE = ("/usr/probe", "/etc/probe", "/etc/odoo/probe", STAGE + "/probe", "/srv/probe")
MUST_ALLOW = ("/var/lib/odoo/probe", "/var/log/odoo/probe", "/opt/hams/spool/probe")


def run(command, **kwargs):
    print("+ " + shlex.join(command), flush=True)
    return subprocess.run(command, check=True, **kwargs)


def modules_in(trees):
    return sorted({os.path.basename(os.path.dirname(m)) for tree in trees
                   for m in glob.glob(os.path.join(tree, "*", "__manifest__.py"))})


def stage_dropin(command):
    """The last drop-in: only the command line differs from production's unit, and the stage's own key file."""
    quoted = " ".join(part.replace("%", "%%") for part in command)
    return "[Service]\nEnvironmentFile=%s\nExecStart=\nExecStart=%s\n" % (STAGE_ENV, quoted)


def copy_sources(source):
    os.makedirs(STAGE, exist_ok=True)
    for name in ("hams_open", "hams_com"):
        run(["rsync", "-a", "--delete", "--exclude=.git", "--exclude=target", "--exclude=node_modules",
             os.path.join(source, name) + "/", os.path.join(STAGE, name) + "/"])
    run(["rsync", "-a", "--delete", os.path.join(source, "hams_open", "hams_shared") + "/", "/opt/hams/hams_shared/"])
    run(["chmod", "-R", "a+rX", STAGE, "/opt/hams/hams_shared"])
    return [os.path.join(STAGE, "hams_open"), os.path.join(STAGE, "hams_com")]


def write_units():
    infrastructure.provision_odoo_systemd_override(lambda command, **_kwargs: run(command), {}, is_test=False)
    entries = [e for value in infrastructure.MANIFEST.values() if isinstance(value, list)
               for e in value if isinstance(e, dict)]
    content = next(e["content"] for e in entries if str(e.get("path", "")).endswith("/hams-pycache.service"))
    with open(PYCACHE_UNIT, "w", encoding="utf-8") as handle:
        handle.write(content)
    if not os.path.exists(STAGE_ENV):
        with open(STAGE_ENV, "w", encoding="utf-8") as handle:
            handle.write("HAMS_CRYPTO_KEY=%s\n" % secrets.token_urlsafe(32))
        os.chmod(STAGE_ENV, 0o600)


def install_database(addons, modules):
    run(["runuser", "-u", "postgres", "--", "dropdb", "--if-exists", "--force", DATABASE])
    with open(STAGE_ENV, encoding="utf-8") as handle:
        environment = dict(os.environ, **dict(line.strip().split("=", 1) for line in handle if "=" in line))
    run(["runuser", "-u", "odoo", "--", ODOO, "-c", CONF, "-d", DATABASE, "--addons-path", addons,
         "-i", ",".join(modules), "--stop-after-init", "--no-http"], env=environment)


def probe_sandbox(run_probe=subprocess.run, main_pid=None):
    """Problems found by writing, as root, inside the running service's mount namespace."""
    if main_pid is None:
        main_pid = int(run(["systemctl", "show", "-P", "MainPID", UNIT], capture_output=True, text=True).stdout)
    if not main_pid:
        return ["sandbox: %s is not running" % UNIT]
    problems = []
    for path, allowed in [(p, False) for p in MUST_REFUSE] + [(p, True) for p in MUST_ALLOW]:
        done = run_probe(["nsenter", "--target", str(main_pid), "--mount", "--", "sh", "-c",
                          'touch "$1" && rm "$1"', "probe", path], capture_output=True)
        if (done.returncode == 0) != allowed:
            problems.append("sandbox: writing %s was %s" % (path, "refused" if allowed else "allowed"))
        else:
            print("[*] sandbox: writing %s %s, as it should be" % (path, "allowed" if allowed else "refused"))
    return problems


def launch_unit(command, log_path):
    with open(STAGE_DROPIN, "w", encoding="utf-8") as handle:
        handle.write(stage_dropin(command + ["-c", CONF, "--logfile", log_path]))
    if os.path.exists(log_path):
        os.remove(log_path)
    run(["systemctl", "daemon-reload"])
    run(["systemctl", "start", UNIT])

    def stop():
        problems = probe_sandbox()
        run(["systemctl", "stop", UNIT])
        return problems

    return stop


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--source", required=True)
    parser.add_argument("--modules", help="comma-separated; default: every module in both checkouts")
    parser.add_argument("--daemons-only", action="store_true", help="only the daemons' units; no Odoo install")
    args = parser.parse_args(argv)
    provision_test_environment.refuse_production()
    started = time.monotonic()
    trees = copy_sources(args.source)
    problems = daemon_unit_stage.run_stage(trees, run)
    if not args.daemons_only:
        problems += check_odoo(trees, args.modules)
    for problem in problems:
        print("❌ sandbox stage: " + problem)
    print("[*] Sandbox stage %s after %ds" % ("FAILED" if problems else "passed", time.monotonic() - started))
    return 1 if problems else 0


# [@ANCHOR: sandbox_stage:check_odoo]
def check_odoo(trees, modules):
    """prefork_stage's checks against odoo.service; return the problems."""
    addons = ",".join(["/usr/lib/python3/dist-packages/odoo/addons"] + trees)
    write_units()
    install_database(addons, modules.split(",") if modules else modules_in(trees))
    try:
        problems = prefork_stage.run(ODOO, addons, DATABASE, LOG, launch=launch_unit)
    finally:
        if os.path.exists(STAGE_DROPIN):
            os.remove(STAGE_DROPIN)
            run(["systemctl", "daemon-reload"])
    return problems


if __name__ == "__main__":
    sys.exit(main())
