#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Benchmark: our sfdecode against WSJT-X's sfrx on identical WAV files, both as black boxes.

    bench.py --oracle DIR --ours DIR --work DIR --channel awgn --snr -17 -16 -15 --trials 500 --first-seed N

Each trial: `sfsim` (ours) writes one 15 s period; `sfrx 750 10` and `sfdecode` (f0 750, ftol 10) read the same file.
Success for sfrx: its message lines equal the lines it prints for the same message without impairment (-5 dB AWGN).
Success for sfdecode: the 50 information symbols equal the truth.  Anything else that is printed is a FALSE decode.
`--sim-arg=X` (repeatable) passes an impairment option to `sfsim` (not to the unimpaired reference).  The two
decoders run one after the other on each file, ours first on odd seeds and second on even ones.
Channels: awgn, "DELAY_MS,SPREAD_HZ" (two equal Rayleigh paths), noise, wrong (sync tones and random symbols).
SNR is signal mean power over noise power in 2500 Hz.  Intervals are 95% Wilson.  CPU is user+system of the
decoder process, whole receiver in both cases.  Both see exactly the same seeds (paired trials).
"""
import argparse
import concurrent.futures as futures
import math
import os
import shutil
import subprocess
import tempfile

WAV = "000000_000001.wav"


# [@ANCHOR: superfox_bench_run]
def run(cmd, cwd):
    with tempfile.TemporaryFile("w+") as out:
        p = subprocess.Popen(cmd, cwd=cwd, stdout=out, stderr=subprocess.DEVNULL)
        _, status, usage = os.wait4(p.pid, 0)
        p.returncode = os.waitstatus_to_exitcode(status)
        if p.returncode:
            raise RuntimeError(f"{cmd} exited {p.returncode}")
        out.seek(0)
        return out.read(), usage.ru_utime + usage.ru_stime


# [@ANCHOR: superfox_bench_lines_of]
def lines_of(text):
    return sorted(line.split("~", 1)[1].strip() for line in text.splitlines() if "~" in line)


# [@ANCHOR: superfox_bench_trial]
def trial(a, seed, snr):
    d = tempfile.mkdtemp(dir=a.work)
    try:
        sim = [f"{a.ours}/sfsim", "--seed", str(seed)]
        truth, _ = run(sim + ["--snr", str(snr), "--channel", a.channel, *[w for x in a.sim_arg for w in x.split("=", 1) if w], WAV], d)
        truth = truth.split()
        theirs = None
        if not a.no_wsjtx and seed % 2 == 0:
            theirs = run([f"{a.oracle}/sfrx", "750", "10", WAV], d)
        ours_text, ours_cpu = run([f"{a.ours}/sfdecode", *a.ours_arg, WAV], d)
        if not a.no_wsjtx and theirs is None:
            theirs = run([f"{a.oracle}/sfrx", "750", "10", WAV], d)
        ours_words = ours_text.split()
        ours = None if ours_words[0] == "none" else ours_words[1:51]
        result = {"ours_cpu": ours_cpu, "ours_ok": truth != ["none"] and ours == truth,
                  "ours_false": ours is not None and ours != truth}
        if not a.no_wsjtx:
            assert theirs is not None
            text, cpu = theirs
            got = lines_of(text)
            want = None
            if truth != ["none"]:
                run(sim + ["--snr", "-5", "--channel", "awgn", WAV], d)
                want = lines_of(run([f"{a.oracle}/sfrx", "750", "10", WAV], d)[0])
                if not want:
                    raise RuntimeError(f"seed {seed}: sfrx does not decode the unimpaired signal")
            result.update(wsjtx_cpu=cpu, wsjtx_ok=want is not None and got == want, wsjtx_false=bool(got) and got != want)
        return result
    finally:
        shutil.rmtree(d)


# [@ANCHOR: superfox_bench_wilson]
def wilson(k, n):
    z = 1.959964
    p = k / n
    mid = (p + z * z / (2 * n)) / (1 + z * z / n)
    half = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / (1 + z * z / n)
    return f"{p:.4f} [{max(0, mid - half):.4f},{min(1, mid + half):.4f}]"


# [@ANCHOR: superfox_bench_main]
def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--oracle", required=True)
    ap.add_argument("--ours", required=True)
    ap.add_argument("--work", required=True)
    ap.add_argument("--channel", default="awgn")
    ap.add_argument("--snr", type=float, nargs="+", required=True)
    ap.add_argument("--trials", type=int, default=200)
    ap.add_argument("--first-seed", type=int, default=1)
    ap.add_argument("--jobs", type=int, default=12)
    ap.add_argument("--no-wsjtx", action="store_true")
    ap.add_argument("--ours-arg", action="append", default=[])
    ap.add_argument("--sim-arg", action="append", default=[])
    a = ap.parse_args()
    a.oracle, a.ours, a.work = map(os.path.abspath, (a.oracle, a.ours, a.work))
    n = a.trials
    with futures.ThreadPoolExecutor(a.jobs) as pool:
        for snr in a.snr:
            r = list(pool.map(lambda s: trial(a, s, snr), range(a.first_seed, a.first_seed + n)))
            text = f"channel={a.channel} {' '.join(a.sim_arg)} snr={snr} n={n} seeds={a.first_seed}.."
            for who in ("ours",) if a.no_wsjtx else ("wsjtx", "ours"):
                ok = sum(x[f"{who}_ok"] for x in r)
                false = sum(x[f"{who}_false"] for x in r)
                cpu = sum(x[f"{who}_cpu"] for x in r) / n
                text += f" | {who} ok={wilson(ok, n)} false={false} cpu={cpu:.3f}s"
            if not a.no_wsjtx:
                only_ours = sum(x["ours_ok"] and not x["wsjtx_ok"] for x in r)
                only_wsjtx = sum(x["wsjtx_ok"] and not x["ours_ok"] for x in r)
                text += f" | only_ours={only_ours} only_wsjtx={only_wsjtx}"
                lost = [a.first_seed + i for i, x in enumerate(r) if x["wsjtx_ok"] and not x["ours_ok"]]
                if lost:
                    text += f" lost={','.join(map(str, lost[:8]))}"
            load = os.getloadavg()
            print(f"{text} | load after={load[0]:.0f} (5 min {load[1]:.0f}) jobs={a.jobs}", flush=True)


if __name__ == "__main__":
    main()
