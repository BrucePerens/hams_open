#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Emergency-mode draw of the Macdoel site from an ammeter log (to-do install-ammeter-at-macdoel; HANDOVER.md "BMS current deadband").

  ammeter_draw.py emergency.csv [--volts 52] [--capacity-wh 5200] [--deadband-a 0.48] [--assumed-w 25]

The CSV has a header line `time,amps` or `time,amps,volts` (time: ISO 8601 UTC or seconds since the epoch; amps: the current
the ammeter shows out of the battery, positive = discharge; volts optional, else --volts). Take it with the site in the
emergency state (Pi, 48-12 V converter, relay box with its two relays energized, switch, Victron 48-6 standby, LEDs), at
least a few hours so the Pi's periodic work and the relay box are inside it. Prints the mean and peak draw, the energy per day
and its share of the battery, and says whether the BMS (0.00 A below `deadband-a`) could see it and how the figure compares with the
25 W upper bound the simulator assumes (`EMERGENCY_AMPS` in tests/snow.rs). Energy is the trapezoid sum over the samples; gaps over
five minutes are not integrated (they are listed), so a log with holes reports a lower mean-of-covered-time, not a guess.
"""

import argparse
import csv
import datetime
import math
import sys

GAP_S = 300.0


def parse_time(s):
    s = s.strip()
    try:
        t = float(s)
    except ValueError:
        t = None
    if t is not None:
        if not math.isfinite(t):
            raise ValueError(f"bad time {s!r}")
        return t
    d = datetime.datetime.fromisoformat(s.replace("Z", "+00:00"))
    return (d if d.tzinfo else d.replace(tzinfo=datetime.timezone.utc)).timestamp()


def read_log(lines, default_volts):
    """[(t, amps, volts)] sorted by time. ValueError names the line of a bad row."""
    rows = []
    rd = csv.reader(lines)
    head = [h.strip().lower() for h in next(rd, [])]
    if head[:2] != ["time", "amps"]:
        raise ValueError("header must start with time,amps")
    for n, row in enumerate(rd, 2):
        if not row or not "".join(row).strip():
            continue
        try:
            v = float(row[2]) if len(head) > 2 and len(row) > 2 and row[2].strip() else default_volts
            t, a = parse_time(row[0]), float(row[1])
            if not (math.isfinite(a) and math.isfinite(v)):
                raise ValueError("amps and volts must be finite numbers")
            rows.append((t, a, v))
        except (ValueError, IndexError) as e:
            raise ValueError(f"line {n}: {e}") from e
    rows.sort()
    if len(rows) < 2:
        raise ValueError("need at least two samples")
    return rows


def summarise(rows, capacity_wh, deadband_a, assumed_w):
    watts = [(t, a * v) for t, a, v in rows]
    covered, wh, gaps = 0.0, 0.0, []
    for (t0, w0), (t1, w1) in zip(watts, watts[1:]):
        dt = t1 - t0
        if dt > GAP_S:
            gaps.append((t0, t1))
            continue
        covered += dt
        wh += (w0 + w1) / 2 * dt / 3600
    mean_w = wh * 3600 / covered if covered else float("nan")
    amps = [a for _, a, _ in rows]
    mean_a = sum(amps) / len(amps)
    return {
        "samples": len(rows), "covered_h": covered / 3600, "gaps": gaps, "mean_w": mean_w, "peak_w": max(w for _, w in watts),
        "mean_a": mean_a, "peak_a": max(amps), "wh_per_day": mean_w * 24, "pct_of_battery_per_day": mean_w * 24 / capacity_wh * 100,
        "below_deadband": mean_a < deadband_a, "vs_assumed": mean_w / assumed_w,
    }


def report(s, deadband_a, assumed_w):
    out = [f"samples {s['samples']}, covered {s['covered_h']:.1f} h, gaps over 5 min: {len(s['gaps'])}",
           f"mean {s['mean_w']:.1f} W ({s['mean_a']:.3f} A), peak {s['peak_w']:.1f} W ({s['peak_a']:.3f} A)",
           f"per day {s['wh_per_day']:.0f} Wh = {s['pct_of_battery_per_day']:.1f}% of the battery",
           f"against the assumed {assumed_w:.0f} W upper bound: {s['vs_assumed'] * 100:.0f}%"]
    if s["below_deadband"]:
        out.append(f"the mean is under {deadband_a} A: the BMS reads 0.00 A for it, so its state of charge does not count this draw "
                   f"({s['pct_of_battery_per_day']:.1f}% a day of unseen discharge)")
    else:
        out.append(f"the mean is at or above {deadband_a} A: the BMS should show it; compare its current with the ammeter")
    if s["peak_a"] >= deadband_a > s["mean_a"]:
        out.append("peaks cross the deadband: the BMS sees some samples and misses others, so its counter is partly right")
    return "\n".join(out)


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("log")
    p.add_argument("--volts", type=float, default=52.0)
    p.add_argument("--capacity-wh", type=float, default=5200.0)
    p.add_argument("--deadband-a", type=float, default=0.48)
    p.add_argument("--assumed-w", type=float, default=25.0)
    a = p.parse_args(argv)
    try:
        with open(a.log, newline="") as f:
            rows = read_log(f, a.volts)
    except (OSError, ValueError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    print(report(summarise(rows, a.capacity_wh, a.deadband_a, a.assumed_w), a.deadband_a, a.assumed_w))
    return 0


if __name__ == "__main__":
    sys.exit(main())
