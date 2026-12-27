#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Per-node host-table limit from measurements (design note docs/design/hams-net-host-tables.md, to-do 6).

Run `measure` on a lab AREDN node: for each table size it writes a canonical hosts file, sends dnsmasq the reload
signal and times how long until dnsmasq answers for the last name, and records dnsmasq's resident memory. One JSON
line per size goes to stdout. With `--hostsdir` it then also times, with that table loaded, how long dnsmasq takes to
read a new small file in a hostsdir by inotify, the path every arednlink update takes on AREDN. `limit` reads those lines (from any number of nodes, also replayed later) and prints
the per-model name limit under a budget. No record for a model means the default of D10 (8,000 names).

  node_limits.py measure --hosts /tmp/hams-hosts.d/hosts --pid 1234 --server <node>:53 --model hap-ac-lite
  node_limits.py measure ... --hostsdir /var/run/arednlink/hosts [--hostsdir-lines 100]
  node_limits.py limit records.jsonl [--reload-s 5] [--rss-frac 0.1]

Budget (a design choice, change in place): one reload, and one hostsdir update when measured, may take at most `reload_s` seconds (the node renders and
reloads at most once a minute, so 5 s leaves the CPU free for routing) and dnsmasq may hold at most `rss_frac` of
the node's RAM. The limit is the largest size whose measured reload and memory are inside the budget; between
measured sizes the numbers are interpolated linearly, and the limit never goes past the largest size measured.
"""

import argparse
import ipaddress
import json
import math
import os
import random
import signal
import socket
import struct
import sys
import time

DEFAULT_NAMES = 8000  # D10, until a node is measured
DEFAULT_SIZES = (1000, 2000, 4000, 8000, 16000, 32000)


def canonical_table(n, seed=1):
    """Synthetic hosts file text of n names, as in note section 8: 80% one IPv4 address, 20% two, half also one IPv6."""
    rng = random.Random(seed)  # audit-ignore-weak-random: reproducible synthetic test tables, not security
    lines = []
    for i in range(n):
        name = f"gw{i}.k{i % 997}x.ham"
        v4 = [str(ipaddress.IPv4Address(0x0A000000 + rng.randrange(1, 1 << 24)))]
        if rng.random() < 0.2:
            v4.append(str(ipaddress.IPv4Address(0x0A000000 + rng.randrange(1, 1 << 24))))
        addrs = v4
        if rng.random() < 0.5:
            addrs = v4 + [str(ipaddress.IPv6Address((0x2602F0E0 << 96) | rng.randrange(1, 1 << 64)))]
        lines.extend(f"{a} {name}" for a in addrs)
    return "\n".join(sorted(lines)) + "\n"


def dns_query(name, qid=0x4851):
    """A wire-format DNS A query for name."""
    head = struct.pack("!HHHHHH", qid, 0x0100, 1, 0, 0, 0)
    q = b"".join(bytes([len(p)]) + p.encode() for p in name.rstrip(".").split(".")) + b"\0"
    return head + q + struct.pack("!HH", 1, 1)


def dns_answers(data):
    """(rcode, answer count) of a DNS reply."""
    if len(data) < 12:
        return None
    flags, _, an = struct.unpack("!HHH", data[2:8])
    return flags & 0xF, an


def answers(server, name, timeout=0.2):
    """True when the server at (host, port) answers name with at least one record."""
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.settimeout(timeout)
    try:
        s.sendto(dns_query(name), server)
        r = dns_answers(s.recvfrom(4096)[0])
        return r is not None and r[0] == 0 and r[1] > 0
    except OSError:
        return False
    finally:
        s.close()


def rss_kb(pid):
    """Resident set of a process in kB from /proc, or None."""
    try:
        with open(f"/proc/{pid}/status") as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    return int(line.split()[1])
    except OSError:
        return None
    return None


def mem_total_kb():
    with open("/proc/meminfo") as f:
        for line in f:
            if line.startswith("MemTotal:"):
                return int(line.split()[1])
    return None


def sighup(pid):
    os.kill(pid, signal.SIGHUP)


def measure_size(n, write, reload, ask, rss, clock=time.monotonic, limit_s=60.0):
    """One size: write the table, reload, time until `ask(last_name)` is true. Returns (reload_s or None, rss_kb)."""
    text = canonical_table(n)
    write(text)
    last = text.splitlines()[-1].split()[1]
    t0 = clock()
    reload()
    while not ask(last):
        if clock() - t0 > limit_s:
            return None, rss()
        time.sleep(0.01)
    return clock() - t0, rss()


def measure_hostsdir(directory, lines, tag, ask, clock=time.monotonic, limit_s=60.0):
    """Put a new file of `lines` names in a hostsdir (no signal) and time until `ask(last_name)` is true; None on timeout.

    `tag` must differ on every call: dnsmasq may keep the names of a removed file in its cache. The file is removed after.
    """
    names = [f"u{i}.{tag}.ham" for i in range(lines)]
    path = os.path.join(directory, "hams-probe-" + tag)
    tmp = os.path.join(directory, ".hams-probe-" + tag)  # dnsmasq ignores dotfiles, so it reads only the renamed file
    with open(tmp, "w") as f:
        f.write("".join(f"10.255.{i // 256 % 256}.{i % 256} {nm}\n" for i, nm in enumerate(names)))
    try:
        t0 = clock()
        os.replace(tmp, path)
        while not ask(names[-1]):
            if clock() - t0 > limit_s:
                return None
            time.sleep(0.01)
        return clock() - t0
    finally:
        for p in (tmp, path):
            if os.path.exists(p):
                os.remove(p)


def record(model, names, reload_s, rss, ram_kb, source="lab", **extra):
    return {"model": model, "names": names, "reload_s": reload_s, "rss_kb": rss, "ram_kb": ram_kb, "source": source, **extra}


def parse_records(lines):
    """Records from JSON lines; blank lines are skipped, a malformed line raises ValueError with its number."""
    out = []
    for no, line in enumerate(lines, 1):
        line = line.strip()
        if not line:
            continue
        try:
            r = json.loads(line)
            if not all(r[k] is None or math.isfinite(float(r[k])) for k in ("reload_s", "rss_kb", "ram_kb", "names")):
                raise ValueError("non-finite number")
            extra = {}
            if "hostsdir_s" in r:  # only records measured with --hostsdir carry it; null is a timeout
                extra["hostsdir_s"] = None if r["hostsdir_s"] is None else float(r["hostsdir_s"])
                if extra["hostsdir_s"] is not None and not math.isfinite(extra["hostsdir_s"]):
                    raise ValueError("non-finite number")
            out.append({**extra, "model": str(r["model"]), "names": int(r["names"]),
                        "reload_s": None if r["reload_s"] is None else float(r["reload_s"]),
                        "rss_kb": None if r["rss_kb"] is None else int(r["rss_kb"]),
                        "ram_kb": int(r["ram_kb"])})
        except (KeyError, TypeError, ValueError) as e:
            raise ValueError(f"line {no}: {e!r}") from e
    return out


def _crossing(points, budget):
    """Largest n with the interpolated value <= budget, over sorted (n, value) points; None value (timeout) is infinite."""
    best = 0
    for i, (n, v) in enumerate(points):
        v = float("inf") if v is None else v
        if v <= budget:
            best = n
            continue
        if i > 0 and points[i - 1][1] is not None and points[i - 1][1] <= budget:
            n0, v0 = points[i - 1]
            if v != float("inf"):
                best = int(n0 + (n - n0) * (budget - v0) / (v - v0))
        break
    return best


def limits(records, reload_s=5.0, rss_frac=0.10):
    """{model: names limit}. A model with no usable record is absent (callers use DEFAULT_NAMES)."""
    out = {}
    for model in sorted({r["model"] for r in records}):
        rs = sorted((r for r in records if r["model"] == model), key=lambda r: r["names"])
        ram = rs[-1]["ram_kb"]
        by_time = _crossing([(r["names"], r["reload_s"]) for r in rs], reload_s)
        by_mem = _crossing([(r["names"], r["rss_kb"]) for r in rs], ram * rss_frac)
        updates = [(r["names"], r["hostsdir_s"]) for r in rs if "hostsdir_s" in r]
        by_update = _crossing(updates, reload_s) if updates else by_time
        out[model] = min(by_time, by_mem, by_update)
    return out


def cmd_measure(a):
    host, port = a.server.rsplit(":", 1)
    ram = mem_total_kb()

    def write(text):
        tmp = a.hosts + ".new"
        with open(tmp, "w") as f:
            f.write(text)
        os.replace(tmp, a.hosts)

    for n in a.sizes:
        t, rss = measure_size(n, write, lambda: sighup(a.pid), lambda nm: answers((host, int(port)), nm),
                              lambda: rss_kb(a.pid))
        extra = {}
        if a.hostsdir:
            # a table that never finished loading has no meaningful update time: it is a timeout too
            extra["hostsdir_s"] = None if t is None else measure_hostsdir(
                a.hostsdir, a.hostsdir_lines, f"p{os.getpid()}n{n}", lambda nm: answers((host, int(port)), nm))
        print(json.dumps(record(a.model, n, t, rss, ram, **extra)), flush=True)


def cmd_limit(a):
    with open(a.records) as f:
        recs = parse_records(f)
    print(json.dumps({"default": DEFAULT_NAMES, "models": limits(recs, a.reload_s, a.rss_frac)}, indent=1))


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = p.add_subparsers(dest="cmd", required=True)
    m = sub.add_parser("measure")
    m.add_argument("--hosts", required=True)
    m.add_argument("--pid", type=int, required=True)
    m.add_argument("--server", required=True, help="host:port of the node's dnsmasq")
    m.add_argument("--model", required=True)
    m.add_argument("--sizes", type=int, nargs="+", default=list(DEFAULT_SIZES))
    m.add_argument("--hostsdir", help="also time a new file in this dnsmasq hostsdir (arednlink's on AREDN)")
    m.add_argument("--hostsdir-lines", type=int, default=100, help="names in that file")
    m.set_defaults(fn=cmd_measure)
    l = sub.add_parser("limit")
    l.add_argument("records")
    l.add_argument("--reload-s", type=float, default=5.0)
    l.add_argument("--rss-frac", type=float, default=0.10)
    l.set_defaults(fn=cmd_limit)
    a = p.parse_args(argv)
    a.fn(a)


if __name__ == "__main__":
    sys.exit(main())
