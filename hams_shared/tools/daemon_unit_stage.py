#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""Load each daemon's program under its own shipped systemd unit (sandbox_stage.py --daemons).

For every server unit of the MANIFEST whose ExecStart is a /usr/bin/python3 script under /opt/hams, the unit is installed
as shipped and one drop-in replaces what it runs with a load check: the script's top level is executed (imports and
module configuration, not `__main__`); a ReadWritePaths= directory the account cannot write is reported as a note. User, groups, sandbox,
environment and working directory are the unit's own. Dependencies on other units, Condition= and LoadCredential= (which
the nspawn test container cannot set up) are left out. The drop-in also takes the network away, so nothing can fetch from
a third party. The daemon's main loop is not run: that needs its provisioned secrets and services. Units that run a
compiled binary or another program are listed as not checked.
"""
import os
import re
import secrets
import shlex
import shutil
import subprocess

import infrastructure

UNIT_DIRECTORY = "/etc/systemd/system"
PREFIX = "/opt/hams/"
DROPIN = "zz-load-check.conf"
# Outside /opt/hams, which a unit whose capabilities are stripped may not be able to enter.
LOAD_CHECK_PATH = "/usr/local/lib/hams-load-check/daemon_load_check.py"
# [@ANCHOR: daemon_unit_stage:load_check]
LOAD_CHECK = """\
import os, runpy, sys
script, writable = sys.argv[1], sys.argv[2:]
sys.argv = [script]
sys.path.insert(0, os.path.dirname(script))
runpy.run_path(script, run_name="hams_load_check")
refused = [path for path in writable if not os.access(path, os.W_OK)]
if refused:
    # Not a failure: a unit may name a directory its program only reads.
    print("note: ReadWritePaths the unit's account cannot write: " + " ".join(refused))
print("load check ok")
"""


# Stand-ins for the files LoadCredential= would provide (the nspawn test container cannot set credentials up).
CREDENTIALS_DIRECTORY = os.path.join(os.path.dirname(LOAD_CHECK_PATH), "credentials")


def directive_values(content, key):
    """Every value of `key=` in the unit text, in order."""
    return [line.split("=", 1)[1].strip() for line in content.splitlines() if line.startswith(key + "=")]


# [@ANCHOR: daemon_unit_stage:server_units]
def server_units(manifest):
    """(checkable, skipped): {unit name: (content, script)} and {unit name: what it runs} for the server's units."""
    checkable, skipped = {}, {}
    for entry in manifest["static_files"]:
        path, content = entry.get("path", ""), entry.get("content") or ""
        if not path.endswith(".service") or not infrastructure._is_server_unit(entry):
            continue
        name = os.path.basename(path)
        command = (directive_values(content.replace("\\\n", " "), "ExecStart") or [""])[0].split()
        if command[:1] == ["/usr/bin/python3"] and len(command) > 1 and command[1].startswith(PREFIX) and command[1].endswith(".py"):
            checkable[name] = (content, command[1])
        else:
            skipped[name] = " ".join(command[:2])
    return checkable, skipped


# [@ANCHOR: daemon_unit_stage:load_check_dropin]
def load_check_dropin(content, script):
    """The drop-in: a one-shot load check without network in place of whatever the unit runs."""
    writable = [part.lstrip("-+") for value in directive_values(content, "ReadWritePaths") for part in shlex.split(value)
                if not part.startswith("-")]
    command = ["/usr/bin/python3", LOAD_CHECK_PATH, script] + writable
    credentials = "Environment=CREDENTIALS_DIRECTORY=%s\n" % CREDENTIALS_DIRECTORY if credential_names(content) else ""
    return ("[Unit]\nConditionPathExists=\nConditionDirectoryNotEmpty=\n[Service]\nType=oneshot\nRestart=no\nRemainAfterExit=no\n"
            "LoadCredential=\n%sPrivateNetwork=yes\nTimeoutStartSec=120\nExecStartPre=\nExecStartPost=\nExecStopPost=\nExecStart=\n"
            "ExecStart=%s\n" % (credentials, " ".join(command).replace("%", "%%")))


# Ordering and dependencies on other units are no part of the sandbox, and a drop-in cannot take them back.
DEPENDENCY_KEYS = ("Requires", "Requisite", "Wants", "BindsTo", "PartOf", "After", "Before", "OnFailure", "OnSuccess")


# [@ANCHOR: daemon_unit_stage:without_dependencies]
def without_dependencies(content):
    return "".join(line + "\n" for line in content.splitlines() if line.split("=", 1)[0] not in DEPENDENCY_KEYS)


def credential_names(content):
    return [value.split(":", 1)[0] for value in directive_values(content, "LoadCredential")]


# [@ANCHOR: daemon_unit_stage:placeholder_environment]
def placeholder_environment(path, manifest=None):
    """Stand-in settings for an environment file provisioning would write from secrets: every name of its MANIFEST
    env_group, with a value of the right shape and nothing secret."""
    names = (infrastructure.MANIFEST if manifest is None else manifest).get("env_groups", {}).get(os.path.basename(path), [])
    values = {"_URL": "http://127.0.0.1:9", "_HOST": "127.0.0.1", "_PORT": "9"}
    return "".join("%s=%s\n" % (name, next((v for end, v in values.items() if name.endswith(end)), "stage")) for name in names)


def environment_files(content):
    """The EnvironmentFile= paths the unit cannot start without."""
    return [value for value in directive_values(content, "EnvironmentFile") if not value.startswith("-")]


def copy_tree(source, target, run):
    if os.path.isdir(source):
        run(["rsync", "-a", "--exclude=.git", "--exclude=target", "--exclude=node_modules", source + "/", target + "/"])
    else:
        run(["cp", source, target])


def lay_out_code(trees, run):
    """/opt/hams as a deploy leaves it: every MANIFEST `src` entry under it, and the two checkouts under /opt/hams/src."""
    community, com = trees
    for entry in infrastructure.MANIFEST["static_files"]:
        source, path = entry.get("src", ""), entry["path"]
        if not source or not path.startswith(PREFIX) or "prod" not in entry.get("environments", ["prod"]):
            continue
        source = source.replace("{HAMS_COM_DIR}", com).replace("{HAMS_COMMUNITY_DIR}", community)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        copy_tree(source, path, run)
    os.makedirs(os.path.join(PREFIX, "src"), exist_ok=True)
    for tree in trees:
        copy_tree(tree, os.path.join(PREFIX, "src", os.path.basename(tree)), run)
    run(["chmod", "-R", "a+rX", PREFIX + "daemons", PREFIX + "src", PREFIX + "hams_shared"])


# [@ANCHOR: daemon_unit_stage:check_units]
def check_units(units, run_command=subprocess.run, unit_directory=UNIT_DIRECTORY, say=print):
    """Start every unit's load check; return one problem line per unit that failed."""
    problems, placed = [], []
    for name, (content, script) in sorted(units.items()):
        unit_path = os.path.join(unit_directory, name)
        dropin_directory = unit_path + ".d"
        os.makedirs(dropin_directory, exist_ok=True)
        for path, text in ((unit_path, without_dependencies(content)), (os.path.join(dropin_directory, DROPIN), load_check_dropin(content, script))):
            with open(path, "w", encoding="utf-8") as handle:
                handle.write(text)
        for credential in credential_names(content):
            os.makedirs(CREDENTIALS_DIRECTORY, mode=0o755, exist_ok=True)
            with open(os.path.join(CREDENTIALS_DIRECTORY, credential), "w", encoding="utf-8") as handle:
                handle.write(secrets.token_urlsafe(32) + "\n")
            # A daemon refuses a key file others can read.
            os.chmod(handle.name, 0o600)
            for user in directive_values(content, "User"):
                shutil.chown(handle.name, user)
        # A unit with a Condition= runs only once its setup has happened, which makes the directories it writes.
        if re.search(r"^Condition", content, re.MULTILINE):
            for value in directive_values(content, "ReadWritePaths"):
                for path in value.split():
                    if not path.startswith("-") and not os.path.exists(path):
                        os.makedirs(path)
                        placed.append(path)
        for path in environment_files(content):
            if not os.path.exists(path):
                os.makedirs(os.path.dirname(path), exist_ok=True)
                with open(path, "w", encoding="utf-8") as handle:
                    handle.write(placeholder_environment(path))
                placed.append(path)
    run_command(["systemctl", "daemon-reload"], check=True)
    for name in sorted(units):
        instance = name.replace("@.", "@loadcheck.")
        done = run_command(["systemctl", "start", instance], capture_output=True, text=True)
        log_command = ["journalctl", "-u", instance, "-n", "6", "--no-pager", "-o", "cat"]
        if done.returncode == 0:
            log = run_command(log_command, capture_output=True, text=True)
            for line in (log.stdout or "").splitlines():
                if line.startswith("note: "):
                    say("[*] daemon units: %s %s" % (name, line))
            say("[*] daemon units: %s ok" % name)
            continue
        log = run_command(log_command, capture_output=True, text=True)
        reason = (log.stdout or "").strip() or (done.stderr or "").strip()
        problems.append("daemon unit %s: %s" % (name, re.sub(r"\s*\n\s*", " | ", reason)))
        run_command(["systemctl", "reset-failed", instance], capture_output=True, text=True)
    for name in units:
        os.remove(os.path.join(unit_directory, name + ".d", DROPIN))
    for path in placed:
        if os.path.isdir(path):
            os.rmdir(path)
        else:
            os.remove(path)
    run_command(["systemctl", "daemon-reload"], check=True)
    return problems


def run_stage(trees, run, say=print):
    """Lay out the code, then check every unit; return the problems."""
    import provision_test_environment

    # Units of every host class are checked, so provision every class's accounts and directories.
    classes = {spec["host_class"] for spec in infrastructure.MANIFEST["static_files"] if spec.get("host_class")}
    os.environ["HAMS_HOST_CLASSES"] = ",".join(sorted(classes))
    provision_test_environment.provision_test_host_requirements(lambda command, **kwargs: run(command, **{k: v for k, v in kwargs.items() if k != "check"}), provision_test_environment.Report())
    lay_out_code(trees, run)
    os.makedirs(os.path.dirname(LOAD_CHECK_PATH), exist_ok=True)
    with open(LOAD_CHECK_PATH, "w", encoding="utf-8") as handle:
        handle.write(LOAD_CHECK)
    os.chmod(LOAD_CHECK_PATH, 0o644)
    checkable, skipped = server_units(infrastructure.MANIFEST)
    for name, command in sorted(skipped.items()):
        say("[*] daemon units: %s not checked (runs %s)" % (name, command or "nothing"))
    return check_units(checkable, say=say)
