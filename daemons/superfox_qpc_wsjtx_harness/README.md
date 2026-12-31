# WSJT-X oracle and benchmark for `superfox_qpc` (test only)

GPL-3.0-or-later, because `sfqpc_enc` is linked with WSJT-X code. Nothing here is linked into or shipped with any
product, and nothing here goes into the CC0 crate.

* `build_wsjtx_oracle.sh <wsjtx-source> <out>`: compiles WSJT-X's `sfrx`, `sftx`, `sfoxsim` and our `sfqpc_enc`
  from the official source (v3.3.0-beta11, commit d3603460ce6b92aa5e7c4968caf6ab897572f129) **without displaying
  it** (compiler output is discarded because diagnostics quote source).
* `sfqpc_enc.f90`: driver around their compiled encoder; the input of `superfox_qpc/tools/recover.py`.
* `bench.py`, `heldout.sh`, `cross_sfoxsim.sh`: the measurements in `superfox_qpc/README.md`.

## Reference

### `run(cmd, cwd) -> (stdout, cpu_seconds)` (bench.py)

[@ANCHOR: superfox_bench_run]

Runs one program to completion in `cwd`, returning what it printed and its user plus system CPU time from `wait4`. Raises `RuntimeError` on a nonzero exit, so a broken decoder is never counted as a miss.

### `lines_of(text) -> list of str` (bench.py)

[@ANCHOR: superfox_bench_lines_of]

Takes the output of `sfrx` and returns, sorted, the message text of each decoded line (everything after the tilde), dropping time, level and frequency columns, which differ between runs of the same message.

### `trial(args, seed, snr) -> dict` (bench.py)

[@ANCHOR: superfox_bench_trial]

One paired trial in its own temporary directory: makes the period (with any `--sim-arg` impairments), runs both decoders one after the other on it, ours first on odd seeds and second on even ones, and returns success, false decode and CPU time for each. Raises if `sfrx` cannot decode the unimpaired message.

### `wilson(k, n) -> str` (bench.py)

[@ANCHOR: superfox_bench_wilson]

Formats the proportion `k / n` with its 95 percent Wilson score interval, which stays sensible at 0 and 1. `n` must be positive.

### `main()` (bench.py)

[@ANCHOR: superfox_bench_main]

Parses the options, runs the trials for each SNR on a thread pool and prints one line per SNR with both decoders' success rates, false decodes, mean CPU time, discordant pair counts the first seeds only WSJT-X decoded, and the machine's load average.
