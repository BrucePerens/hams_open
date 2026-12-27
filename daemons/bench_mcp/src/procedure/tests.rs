// SPDX-License-Identifier: AGPL-3.0-or-later
//! Tests of the procedure runner. The mock bench is the production configuration path with `example` instruments whose
//! far end is a fake device on a local socket (`crate::example::testkit`); every call goes through `crate::call`, the
//! dispatcher an MCP client reaches, and every procedure is a real `python3 -I` process.

use super::*;
use crate::config;
use crate::example::testkit::{FakeDevice, Sim};
use serde_json::json;
use std::time::{Duration, Instant};

// [@ANCHOR: bench_mcp_procedure_tests_bench]
pub struct Bench {
    pub insts: Vec<Instrument>,
    pub dir: PathBuf,
    pub gen: FakeDevice,
    pub dmm: FakeDevice,
    /// More fake devices that must outlive the bench (the coupled mock bench's).
    pub _extra: Vec<FakeDevice>,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A bench with a generator-like instrument `gen` (full tier), a read-only one `dmm`, and the runner `procs` (settings from
/// `procs_extra`, a JSON object body such as `"max_runs":1`).
pub fn bench_with(runner_tier: &str, procs_extra: &str) -> Bench {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = crate::testdir::scratch(&format!("bench_proc_test__{n}"));
    let gen = FakeDevice::sim(Sim::default());
    let dmm = FakeDevice::sim(Sim::default());
    // A test may set its own grace_s (cleanup under load needs more than the 1 s default).
    let grace = if procs_extra.contains("grace_s") {
        ""
    } else {
        r#","grace_s":1.0"#
    };
    let sep = if procs_extra.is_empty() { "" } else { "," };
    let text = format!(
        r#"{{"instruments":{{
        "gen":{{"driver":"example","tier":"full","host":"127.0.0.1","port":{}}},
        "dmm":{{"driver":"example","tier":"read_only","host":"127.0.0.1","port":{}}},
        "procs":{{"driver":"procedure","tier":"{runner_tier}","dir":"{}"{grace}{sep}{procs_extra}}}}}}}"#,
        gen.port(),
        dmm.port(),
        dir.display()
    );
    Bench {
        insts: config::parse(&text).expect("the mock bench configuration parses"),
        dir,
        gen,
        dmm,
        _extra: Vec::new(),
    }
}

pub fn bench() -> Bench {
    bench_with("full", "")
}

pub fn tool(b: &Bench, name: &str, args: Value) -> Result<Value, String> {
    crate::call(&b.insts, name, &args)
}

/// Starts a run of `source`; `extra` is merged into the arguments of `bench_proc_run`.
pub fn start(b: &Bench, source: &str, extra: Value) -> String {
    let mut args = json!({"source": source});
    if let Value::Object(m) = extra {
        args.as_object_mut().unwrap().extend(m);
    }
    let r = tool(b, "bench_proc_run", args).expect("bench_proc_run");
    r["run"].as_str().unwrap().to_string()
}

/// Waits until the run has ended and returns its result.
pub fn finish(b: &Bench, id: &str) -> Value {
    let t = Instant::now();
    loop {
        let st = tool(b, "bench_proc_status", json!({"run": id})).unwrap();
        if st["finished"] == json!(true) {
            return tool(b, "bench_proc_result", json!({"run": id})).unwrap();
        }
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "run {id} did not end: {st}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Starts, waits, returns the result.
pub fn run(b: &Bench, source: &str, extra: Value) -> Value {
    let id = start(b, source, extra);
    finish(b, &id)
}

// Tests [@ANCHOR: proc_config]
#[test]
fn the_runner_entry_is_read_with_defaults_and_bad_values_are_refused() {
    let c = parse_config(&json!({})).unwrap();
    assert_eq!(c, Config::default());
    assert_eq!(
        (c.max_runs, c.grace_s, c.wrapper.as_str()),
        (2, 5.0, "none")
    );
    let c = parse_config(&json!({"dir": "/var/tmp/p", "max_runs": 3, "retention_days": 1, "keep_runs": 5, "wrapper": "systemd-run", "python": "/usr/bin/python3"})).unwrap();
    assert_eq!((c.max_runs, c.wrapper.as_str()), (3, "systemd-run"));
    for bad in [
        json!({"dir": "relative"}),
        json!({"max_runs": 0}),
        json!({"max_runs": 99}),
        json!({"grace_s": "x"}),
        json!({"wrapper": "docker"}),
        json!({"python": "python3"}),
    ] {
        assert!(parse_config(&bad).is_err(), "{bad}");
    }
    let v =
        config::parse(r#"{"instruments":{"p":{"driver":"procedure","tier":"full","max_runs":5}}}"#)
            .unwrap();
    assert_eq!((v[0].kind, v[0].procedure.max_runs), (Kind::Procedure, 5));
    assert!(
        config::parse(r#"{"instruments":{"p":{"driver":"procedure","wrapper":"x"}}}"#).is_err()
    );
}

// Tests [@ANCHOR: proc_version_arg]
#[test]
fn the_version_argument_is_absent_or_a_whole_number() {
    assert_eq!(version_arg(&json!({})), Ok(None));
    assert_eq!(version_arg(&json!({"version": null})), Ok(None));
    assert_eq!(version_arg(&json!({"version": 3})), Ok(Some(3)));
    assert!(version_arg(&json!({"version": "2"})).is_err());
    assert!(version_arg(&json!({"version": 1.5})).is_err());
}

// Tests [@ANCHOR: proc_tool_defs]
// Tests [@ANCHOR: proc_instrument]
// Tests [@ANCHOR: proc_call]
// Tests [@ANCHOR: proc_flag_arg]
// Tests [@ANCHOR: proc_number_arg]
// Tests [@ANCHOR: bench_mcp_procedure_tiers_tool_index]
// Tests [@ANCHOR: bench_mcp_procedure_tiers_tool_info]
#[test]
fn tools_are_listed_by_tier_and_refused_above_it() {
    let names = |b: &Bench| {
        tool_defs(&b.insts)
            .iter()
            .map(|t| t.name.to_string())
            .collect::<Vec<_>>()
    };
    let full = bench();
    assert_eq!(names(&full).len(), SPECS.len());
    let low = bench_with("read_only", "");
    let n = names(&low);
    assert!(
        n.contains(&"bench_proc_status".to_string())
            && n.contains(&"bench_proc_cancel".to_string())
    );
    assert!(!n.contains(&"bench_proc_run".to_string()));
    let e = tool(&low, "bench_proc_run", json!({"source": "pass"})).unwrap_err();
    assert!(e.contains("needs tier"), "{e}");
    let none =
        config::parse(r#"{"instruments":{"x":{"driver":"example","host":"127.0.0.1"}}}"#).unwrap();
    assert!(call(&none, "bench_proc_list", &json!({}))
        .unwrap_err()
        .contains("no procedure runner"));
    let e = tool(
        &full,
        "bench_proc_status",
        json!({"instrument": "gen", "run": "r"}),
    )
    .unwrap_err();
    assert!(e.contains("no procedure runner named"), "{e}");
    assert!(tool(&full, "bench_proc_status", json!({}))
        .unwrap_err()
        .contains("run is required"));
    let e = tool(
        &full,
        "bench_proc_run",
        json!({"source": "pass", "wall_s": "soon"}),
    )
    .unwrap_err();
    assert!(e.contains("wall_s must be a number"), "{e}");
    let e = tool(
        &full,
        "bench_proc_run",
        json!({"source": "pass", "trace": "yes"}),
    )
    .unwrap_err();
    assert!(e.contains("trace must be true or false"), "{e}");
    let e = tool(
        &full,
        "bench_proc_run",
        json!({"source": "pass", "tier": "full"}),
    )
    .unwrap_err();
    assert!(e.contains("confirm_full_tier"), "{e}");
    let two =
        config::parse(r#"{"instruments":{"a":{"driver":"procedure"},"b":{"driver":"procedure"}}}"#)
            .unwrap();
    assert!(call(&two, "bench_proc_list", &json!({}))
        .unwrap_err()
        .contains("name the instrument"));
}

// Tests [@ANCHOR: proc_run_params]
// Tests [@ANCHOR: bench_mcp_procedure_run_params]
#[test]
fn run_arguments_are_checked_against_the_runner_before_anything_starts() {
    let b = bench_with("read_config", "");
    let inst = b.insts.iter().find(|i| i.name == "procs").unwrap();
    let p = run_params(inst, &json!({"source": "pass"})).unwrap();
    assert_eq!(
        (p.cap, p.wall_s, p.max_calls, p.limits.memory_mb),
        (Tier::ReadConfig, 600.0, 1000, 2048)
    );
    let bad = |a: Value| run_params(inst, &a).err().unwrap();
    assert!(bad(json!({})).contains("source (or the name"));
    assert!(bad(json!({"source": "  "})).contains("1 byte"));
    assert!(bad(json!({"source": "pass", "language": "lisp"})).contains("not available"));
    assert!(bad(json!({"source": "pass", "args": [1]})).contains("JSON object"));
    assert!(
        bad(json!({"source": "pass", "tier": "full", "confirm_full_tier": true})).contains("above")
    );
    assert!(bad(json!({"source": "pass", "tier": "root"})).contains("not one of"));
    assert!(bad(json!({"source": "pass", "memory_mb": 10})).contains("memory_mb"));
    assert!(bad(json!({"source": "pass", "max_calls": 0})).contains("max_calls"));
    let p = run_params(
        inst,
        &json!({"source": "pass", "tier": "read_only", "wall_s": 5, "label": "x"}),
    )
    .unwrap();
    assert_eq!(
        (p.cap, p.wall_s, p.label.as_str(), p.limits.cpu_s),
        (Tier::ReadOnly, 5.0, "x", 15)
    );
}

// Tests [@ANCHOR: proc_tier_name]
// Tests [@ANCHOR: proc_tier_parse]
#[test]
fn tier_names_round_trip() {
    for t in [Tier::ReadOnly, Tier::ReadConfig, Tier::Full] {
        assert_eq!(tiers::parse_tier(tiers::tier_name(t)).unwrap(), t);
    }
    assert!(tiers::parse_tier("").is_err());
}

// Tests [@ANCHOR: proc_run_tool]
// Tests [@ANCHOR: proc_run_active_in]
// Tests [@ANCHOR: proc_run_count_error]
// Tests [@ANCHOR: proc_view_list]
// Tests [@ANCHOR: proc_store_event_dropped]
// Tests [@ANCHOR: proc_run_start]
// Tests [@ANCHOR: proc_run_supervise]
// Tests [@ANCHOR: proc_run_handle]
// Tests [@ANCHOR: proc_run_exec_call]
// Tests [@ANCHOR: proc_run_finish]
// Tests [@ANCHOR: proc_run_event]
// Tests [@ANCHOR: proc_run_persist]
// Tests [@ANCHOR: proc_run_set_state]
// Tests [@ANCHOR: proc_run_registry]
// Tests [@ANCHOR: proc_run_lookup]
// Tests [@ANCHOR: proc_run_is_active]
// Tests [@ANCHOR: proc_run_clip]
// Tests [@ANCHOR: proc_backend_for]
// Tests [@ANCHOR: proc_cpython_start]
// Tests [@ANCHOR: proc_cpython_send]
// Tests [@ANCHOR: proc_cpython_recv]
// Tests [@ANCHOR: proc_cpython_pump]
// Tests [@ANCHOR: proc_cpython_env]
// Tests [@ANCHOR: proc_cpython_pid]
// Tests [@ANCHOR: proc_cpython_exit_status]
// Tests [@ANCHOR: proc_cpython_command_line]
// Tests [@ANCHOR: proc_tool_index]
// Tests [@ANCHOR: proc_tool_index_json]
// Tests [@ANCHOR: proc_py_main]
// Tests [@ANCHOR: proc_py_wire]
// Tests [@ANCHOR: proc_py_bench_error_init]
// Tests [@ANCHOR: proc_py_failure_init]
// Tests [@ANCHOR: proc_py_wire_init]
// Tests [@ANCHOR: proc_py_output_init]
// Tests [@ANCHOR: proc_py_wire_send]
// Tests [@ANCHOR: proc_py_wire_request]
// Tests [@ANCHOR: proc_py_wire_reader]
// Tests [@ANCHOR: proc_py_host_input]
// Tests [@ANCHOR: proc_py_call]
// Tests [@ANCHOR: proc_py_emit]
// Tests [@ANCHOR: proc_py_log]
// Tests [@ANCHOR: proc_py_step]
// Tests [@ANCHOR: proc_py_result]
// Tests [@ANCHOR: proc_py_execute]
// Tests [@ANCHOR: proc_py_make_bench]
// Tests [@ANCHOR: proc_py_output_write]
// Tests [@ANCHOR: proc_py_output_flush]
// Tests [@ANCHOR: proc_py_output_isatty]
// Tests [@ANCHOR: proc_py_jsonable]
// Tests [@ANCHOR: proc_py_check_cancel]
// Tests [@ANCHOR: proc_py_tools]
// Tests [@ANCHOR: proc_py_deadline]
// Tests [@ANCHOR: proc_store_new_run_dir]
// Tests [@ANCHOR: proc_store_run_dir]
// Tests [@ANCHOR: proc_store_write_json]
// Tests [@ANCHOR: proc_store_read_json]
// Tests [@ANCHOR: proc_store_root]
// Tests [@ANCHOR: proc_store_now]
// Tests [@ANCHOR: proc_store_event_open]
// Tests [@ANCHOR: proc_store_event_append]
// Tests [@ANCHOR: proc_store_event_count]
// Tests [@ANCHOR: proc_store_read_events]
// Tests [@ANCHOR: proc_store_append_stream]
// Tests [@ANCHOR: proc_store_read_stream]
// Tests [@ANCHOR: proc_view_status]
// Tests [@ANCHOR: proc_view_output]
// Tests [@ANCHOR: proc_view_result]
// Tests [@ANCHOR: proc_view_terminal]
// Tests [@ANCHOR: bench_mcp_procedure_tests_bench]
// Tests [@ANCHOR: bench_mcp_procedure_store_event_log]
// Tests [@ANCHOR: bench_mcp_procedure_run_internal]
// Tests [@ANCHOR: bench_mcp_procedure_run_run_ctx]
// Tests [@ANCHOR: bench_mcp_procedure_cpython_py_session]
// Tests [@ANCHOR: bench_mcp_procedure_backend_spawn_spec]
// Tests [@ANCHOR: proc_py_wire_class]
// Tests [@ANCHOR: proc_py_output_class]
#[test]
fn a_procedure_runs_to_the_end_and_everything_it_did_can_be_read_back() {
    let b = bench();
    let source = r#"
import numpy as np
bench.step("measure")
reading = bench.call("bench_example_measure", instrument="gen", count=3)
bench.emit("reading", reading)
bench.call("bench_example_status", instrument="dmm")
bench.log("hello from the procedure")
print("printed " + str(bench.args["n"]))
assert bench.deadline() > 0
assert "bench_example_measure" in bench.tools()
bench.emit("array", np.arange(3) * 1.5)
bench.result({"mean": float(np.mean([1, 2, 3])), "n": bench.args["n"], "tools": len(bench.tools()) > 3})
"#;
    let id = start(&b, source, json!({"args": {"n": 7}, "label": "first"}));
    let r = finish(&b, &id);
    assert_eq!(r["state"], "succeeded", "{r}");
    assert_eq!(r["ok"], json!(true));
    assert_eq!(r["value"]["mean"], json!(2.0));
    assert_eq!(r["value"]["n"], json!(7));
    assert_eq!(r["emitted"]["reading"]["readings"], json!(3));
    assert_eq!(r["emitted"]["array"], json!([0.0, 1.5, 3.0]));
    assert_eq!(r["calls"], json!(2));
    let st = tool(&b, "bench_proc_status", json!({"run": id})).unwrap();
    assert_eq!(
        (
            st["state"].as_str().unwrap(),
            st["label"].as_str().unwrap(),
            st["step"].as_str().unwrap()
        ),
        ("succeeded", "first", "measure")
    );
    assert_eq!(st["last_call"]["tool"], "bench_example_status");
    assert_eq!(st["events_dropped"], json!(0));
    assert!(st["elapsed_s"].as_f64().unwrap() > 0.0 && st["pid"].as_u64().unwrap() > 1);
    let out = tool(&b, "bench_proc_output", json!({"run": id})).unwrap();
    assert!(
        out["stdout"]["text"]
            .as_str()
            .unwrap()
            .contains("printed 7"),
        "{out}"
    );
    let kinds: Vec<&str> = out["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    for want in ["state", "step", "call", "emit", "log"] {
        assert!(kinds.contains(&want), "{want} in {kinds:?}");
    }
    // The cursor continues where the last read stopped, and a large output is bounded.
    let cursor = out["cursor"].as_u64().unwrap();
    let again = tool(
        &b,
        "bench_proc_output",
        json!({"run": id, "cursor": cursor}),
    )
    .unwrap();
    assert_eq!(again["events"], json!([]));
    let small = tool(
        &b,
        "bench_proc_output",
        json!({"run": id, "max_bytes": 100}),
    )
    .unwrap();
    assert_eq!(small["more_events"], json!(true));
    assert!(small["events"].as_array().unwrap().len() < out["events"].as_array().unwrap().len());
    let l = tool(&b, "bench_proc_list", json!({})).unwrap();
    assert_eq!(l["runs"][0]["run"], json!(id));
    assert_eq!(l["active_here"], json!(0));
    // The calls really reached the fake devices through the dispatcher.
    assert!(
        b.gen.received().contains(&"MEAS:VOLT?".to_string())
            && b.dmm.received().contains(&"OUTP?".to_string())
    );
    assert!(tool(&b, "bench_proc_status", json!({"run": "../etc"}))
        .unwrap_err()
        .contains("not a run id"));
    assert!(
        tool(&b, "bench_proc_status", json!({"run": "r00000000000000"}))
            .unwrap_err()
            .contains("no run")
    );
}

// Tests [@ANCHOR: proc_tool_allow]
#[test]
fn a_procedure_cannot_exceed_its_tier_cap_or_the_instruments_tier_or_start_procedures() {
    let b = bench();
    let source = r#"
seen = {}
def attempt(label, tool, **args):
    try:
        bench.call(tool, **args)
        seen[label] = "ok"
    except bench.BenchError as error:
        seen[label] = [error.kind, error.message]
attempt("read", "bench_example_status", instrument="gen")
attempt("full_tool", "bench_example_pulse", instrument="gen", level_v=0.1, pulse_s=0.1, dry_run=True)
attempt("safe_state", "bench_example_safe_state", instrument="gen")
attempt("nested", "bench_proc_run", source="pass")
attempt("unknown", "bench_does_not_exist")
bench.result(seen)
"#;
    let r = run(&b, source, json!({"tier": "read_only"}));
    let seen = &r["value"];
    assert_eq!(seen["read"], "ok", "{r}");
    assert_eq!(seen["full_tool"][0], "tier", "{r}");
    assert!(seen["full_tool"][1]
        .as_str()
        .unwrap()
        .contains("needs tier full; this run's tier cap is read_only"));
    assert_eq!(seen["safe_state"][0], "tier");
    assert_eq!(seen["nested"][0], "policy");
    assert_eq!(seen["unknown"][0], "tool");
    // A cap of read_config lets the read_config tool through to the dispatcher, which applies the instrument's own tier.
    let source = r#"
seen = {}
for instrument in ("gen", "dmm"):
    try:
        bench.call("bench_example_safe_state", instrument=instrument)
        seen[instrument] = "ok"
    except bench.BenchError as error:
        seen[instrument] = error.message
bench.result(seen)
"#;
    let r = run(&b, source, json!({"tier": "read_config"}));
    assert_eq!(r["value"]["gen"], "ok", "{r}");
    assert!(
        r["value"]["dmm"]
            .as_str()
            .unwrap()
            .contains("configured at ReadOnly"),
        "{r}"
    );
    // With confirm_full_tier the full tool is reached, and its own dry_run and confirm rules apply to the procedure too.
    let source = r#"
plan = bench.call("bench_example_pulse", instrument="gen", level_v=0.1, pulse_s=0.1, dry_run=True)
try:
    bench.call("bench_example_pulse", instrument="gen", level_v=0.1, pulse_s=0.1)
    refused = None
except bench.BenchError as error:
    refused = error.message
bench.result({"dry": plan["dry_run"], "refused": refused})
"#;
    let r = run(
        &b,
        source,
        json!({"tier": "full", "confirm_full_tier": true}),
    );
    assert_eq!(r["value"]["dry"], json!(true), "{r}");
    assert!(
        r["value"]["refused"].as_str().unwrap().contains("confirm"),
        "{r}"
    );
}

// Tests [@ANCHOR: proc_py_failure_report]
// Tests [@ANCHOR: proc_py_frame_report]
// Tests [@ANCHOR: proc_py_short]
// Tests [@ANCHOR: proc_py_expect]
// Tests [@ANCHOR: proc_py_bench_error_class]
// Tests [@ANCHOR: proc_py_procedure_failure_class]
#[test]
fn an_uncaught_error_gives_a_report_with_the_locals_of_the_procedures_own_frames_and_the_last_calls(
) {
    let b = bench();
    let source = r#"
def inner(level, big):
    shaped = [level] * 3
    secret_count = len(big)
    bench.expect(level < 1, "level too high", level=level, shaped=shaped)

def outer():
    first = bench.call("bench_example_status", instrument="gen")
    bench.emit("seen", "status")
    bench.call("bench_example_measure", instrument="gen")
    inner(2.5, "x" * 5000)

outer()
"#;
    let r = run(&b, source, json!({}));
    assert_eq!(
        (r["state"].as_str().unwrap(), r["ok"].clone()),
        ("failed", json!(false)),
        "{r}"
    );
    let f = &r["failure"];
    assert_eq!(f["kind"], "exception");
    assert_eq!(f["type"], "ProcedureFailure");
    assert_eq!(f["message"], "level too high");
    assert_eq!(f["context"]["level"], json!(2.5));
    assert!(
        f["traceback"]
            .as_str()
            .unwrap()
            .contains("bench.expect(level < 1"),
        "source line in the traceback: {f}"
    );
    let frames = f["frames"].as_array().unwrap();
    let names: Vec<&str> = frames
        .iter()
        .map(|x| x["function"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["<module>", "outer", "inner"],
        "only the procedure's own frames"
    );
    let inner = &frames[2];
    assert_eq!(inner["locals"]["level"], "2.5");
    assert_eq!(inner["locals"]["shaped"], "[2.5, 2.5, 2.5]");
    assert_eq!(inner["locals"]["secret_count"], "5000");
    assert!(
        inner["locals"]["big"]
            .as_str()
            .unwrap()
            .contains("(5002 characters)"),
        "long values are cut: {inner}"
    );
    assert!(frames[1]["locals"]["first"]
        .as_str()
        .unwrap()
        .contains("EXAMPLE-1000"));
    assert!(!frames[1]["locals"]
        .as_object()
        .unwrap()
        .contains_key("bench"));
    let calls = f["last_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["tool"], "bench_example_status");
    assert_eq!(calls[1]["args"]["instrument"], "gen");
    assert_eq!(f["emitted"]["seen"], "status");
    assert_eq!(
        r["emitted"]["seen"], "status",
        "emitted values survive a failure"
    );
    // A syntax error is reported with its line, before anything runs.
    let r = run(&b, "x = 1\nif x:\ny = 2\n", json!({}));
    assert_eq!(r["state"], "failed", "{r}");
    assert_eq!(r["failure"]["type"], "IndentationError");
    assert_eq!(r["failure"]["line"], json!(3));
    // A failed tool call surfaces as a BenchError with the tool and the reason.
    let r = run(
        &b,
        "bench.call('bench_example_measure', instrument='gen', count=99)",
        json!({}),
    );
    assert_eq!(r["failure"]["type"], "BenchError", "{r}");
    assert_eq!(r["failure"]["tool"], "bench_example_measure");
    assert!(
        r["failure"]["message"].as_str().unwrap().contains("count"),
        "{r}"
    );
    assert_eq!(r["call_errors"], json!(1));
}

// Tests [@ANCHOR: proc_py_sleep]
// Tests [@ANCHOR: proc_py_cleanup]
// Tests [@ANCHOR: proc_py_run_cleanups]
// Tests [@ANCHOR: proc_run_request_cancel]
// Tests [@ANCHOR: proc_run_cancel_reason]
// Tests [@ANCHOR: proc_view_cancel]
// Tests [@ANCHOR: proc_cpython_kill]
// Tests [@ANCHOR: proc_cpython_drop]
// Tests [@ANCHOR: proc_py_bench_cancelled_class]
#[test]
fn cancel_ends_a_run_after_its_cleanup_handlers_have_made_their_tool_calls() {
    // The cleanup handler makes a tool call; on a loaded box it can take longer than the 1 s default grace.
    let b = bench_with("full", r#""grace_s":60"#);
    let source = r#"
def leave_safe():
    bench.call("bench_example_safe_state", instrument="gen")
    bench.emit("cleanup", "ran")
bench.cleanup(leave_safe)
bench.emit("started", True)
while True:
    bench.sleep(0.05)
"#;
    let id = start(&b, source, json!({"tier": "read_config"}));
    let mut polls = 0;
    while tool(&b, "bench_proc_output", json!({"run": id})).unwrap()["emitted"]["started"]
        != json!(true)
    {
        polls += 1;
        assert!(polls < 3000, "gave up after 3000 polls");
        std::thread::sleep(Duration::from_millis(20));
    }
    let st = tool(&b, "bench_proc_cancel", json!({"run": id, "wait_s": 60})).unwrap();
    assert_eq!(st["state"], "cancelled", "{st}");
    let r = tool(&b, "bench_proc_result", json!({"run": id})).unwrap();
    assert_eq!(r["emitted"]["cleanup"], "ran", "{r}");
    assert_eq!(r["failure"]["kind"], "cancelled");
    assert_eq!(r["failure"]["reason"], "cancel");
    assert_eq!(
        r["calls"],
        json!(1),
        "the cleanup handler's call went through the dispatcher"
    );
    // A second cancel of a finished run changes nothing.
    assert_eq!(
        tool(&b, "bench_proc_cancel", json!({"run": id})).unwrap()["state"],
        "cancelled"
    );
}

// Tests [@ANCHOR: bench_mcp_procedure_backend_incoming]
#[test]
fn the_wall_clock_budget_stops_a_run_and_a_program_that_ignores_the_request_is_killed_after_the_grace_time(
) {
    let b = bench();
    let polite = run(
        &b,
        "while True:\n    bench.sleep(0.05)\n",
        json!({"wall_s": 2}),
    );
    assert_eq!(polite["state"], "timed_out", "{polite}");
    assert_eq!(polite["failure"]["reason"], "timeout");
    let stubborn = run(
        &b,
        "bench.emit('alive', 1)\nwhile True:\n    pass\n",
        json!({"wall_s": 4}),
    );
    assert_eq!(stubborn["state"], "timed_out", "{stubborn}");
    assert!(
        stubborn["failure"]["message"]
            .as_str()
            .unwrap()
            .contains("killed"),
        "{stubborn}"
    );
    assert_eq!(
        stubborn["emitted"]["alive"],
        json!(1),
        "partial results survive the kill"
    );
    let st = tool(&b, "bench_proc_status", json!({"run": stubborn["run"]})).unwrap();
    let pid = st["pid"].as_i64().unwrap() as i32;
    // SAFETY: signal 0 only tests whether the process exists.
    assert_ne!(
        unsafe { libc::kill(pid, 0) },
        0,
        "the killed program is gone"
    );
}

// Tests [@ANCHOR: proc_py_make_hook]
// Tests [@ANCHOR: proc_py_open_refusal]
// Tests [@ANCHOR: proc_py_path_inside]
// Tests [@ANCHOR: proc_py_policy_error_class]
#[test]
fn the_audit_hook_blocks_processes_sockets_devices_and_writes_outside_scratch_and_allows_bench_call(
) {
    let b = bench();
    let outside = crate::testdir::scratch("proc_hook_outside").join("blocked_write");
    let source = format!(
        r#"
import os, socket, subprocess
seen = {{}}
def attempt(label, function):
    try:
        function()
        seen[label] = "allowed"
    except bench.PolicyError as error:
        seen[label] = "blocked"
    except Exception as error:
        seen[label] = "other: " + repr(error)
attempt("subprocess", lambda: subprocess.run(["true"]))
attempt("system", lambda: os.system("true"))
attempt("fork", lambda: os.fork())
attempt("socket", lambda: socket.create_connection(("127.0.0.1", 9)))
attempt("dns", lambda: socket.getaddrinfo("example.invalid", 80))
attempt("device", lambda: open("/dev/ptmx", "rb"))
attempt("write_outside", lambda: open({outside:?}, "w"))
attempt("remove_outside", lambda: os.remove("/etc/hostname"))
attempt("rename_outside", lambda: os.rename("/etc/hostname", "/etc/hostname2"))
attempt("kill", lambda: os.kill(1, 0))
attempt("ctypes", lambda: __import__("ctypes").CDLL("libc.so.6"))
attempt("write_scratch", lambda: open("note.txt", "w").write("x"))
attempt("mkdir_scratch", lambda: os.mkdir("sub"))
attempt("dev_null", lambda: open("/dev/null", "w").write("x"))
attempt("urandom", lambda: open("/dev/urandom", "rb").read(1))
attempt("read_elsewhere", lambda: open("/etc/hostname").read())
attempt("bench_call", lambda: bench.call("bench_example_status", instrument="gen"))
bench.result(seen)
"#
    );
    let r = run(&b, &source, json!({}));
    assert_eq!(r["state"], "succeeded", "{r}");
    let seen = r["value"].as_object().unwrap();
    for blocked in [
        "subprocess",
        "system",
        "fork",
        "socket",
        "dns",
        "device",
        "write_outside",
        "remove_outside",
        "rename_outside",
        "kill",
        "ctypes",
    ] {
        assert_eq!(seen[blocked], "blocked", "{blocked}: {seen:?}");
    }
    for allowed in [
        "write_scratch",
        "mkdir_scratch",
        "dev_null",
        "urandom",
        "read_elsewhere",
        "bench_call",
    ] {
        assert_eq!(seen[allowed], "allowed", "{allowed}: {seen:?}");
    }
    assert!(!outside.exists(), "the blocked write created nothing");
    assert_eq!(r["hook_violations"].as_array().unwrap().len(), 11);
    assert!(r["hook_violations"][0]["msg"]
        .as_str()
        .unwrap()
        .contains("bench.call"));
    let st = tool(&b, "bench_proc_status", json!({"run": r["run"]})).unwrap();
    assert_eq!(st["hook_violations"], json!(11));
    let out = tool(
        &b,
        "bench_proc_output",
        json!({"run": r["run"], "max_bytes": 200000}),
    )
    .unwrap();
    let violations = out["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "violation")
        .count();
    assert_eq!(violations, 11, "each attempt is in the run log");
}

// Tests [@ANCHOR: proc_cpython_limit]
// Tests [@ANCHOR: proc_cpython_user_tasks]
// Tests [@ANCHOR: proc_cpython_no_limits]
// Tests [@ANCHOR: bench_mcp_procedure_backend_limits]
#[test]
fn limits_stop_runaway_memory_calls_and_output_and_numpy_scipy_work_inside_them() {
    let b = bench();
    let r = run(
        &b,
        "block = bytearray(3 << 30)\n",
        json!({"memory_mb": 512}),
    );
    assert_eq!(r["state"], "failed", "{r}");
    assert_eq!(r["failure"]["type"], "MemoryError", "{r}");
    let source = r#"
done = 0
try:
    for _ in range(5):
        bench.call("bench_example_status", instrument="gen")
        done += 1
except bench.BenchError as error:
    bench.result({"done": done, "kind": error.kind, "message": error.message})
"#;
    let r = run(&b, source, json!({"max_calls": 3}));
    assert_eq!(r["value"]["done"], json!(3), "{r}");
    assert_eq!(r["value"]["kind"], "budget");
    assert!(r["value"]["message"]
        .as_str()
        .unwrap()
        .contains("budget of 3"));
    let r = run(&b, "print('x' * 2000000)\nimport sys\nprint('e' * 2000000, file=sys.stderr)\nbench.result(1)\n", json!({}));
    assert_eq!(r["state"], "succeeded");
    let dir = b.dir.join("runs").join(r["run"].as_str().unwrap());
    for f in ["stdout.txt", "stderr.txt"] {
        let len = std::fs::metadata(dir.join(f)).unwrap().len();
        assert!(len < store::STREAM_CAP + 200, "{f} is bounded: {len}");
    }
    let st = tool(&b, "bench_proc_status", json!({"run": r["run"]})).unwrap();
    assert!(st["note"].as_str().unwrap().contains("size limit"), "{st}");
    let source = r#"
import numpy as np
from scipy import optimize, signal
t = np.linspace(0, 1, 2000)
y = 3.0 * np.sin(2 * np.pi * 50 * t) + 0.1 * np.random.default_rng(1).standard_normal(t.size)
spectrum = np.abs(np.fft.rfft(y))
peak = float(np.argmax(spectrum))
fit, _ = optimize.curve_fit(lambda x, a: a * np.sin(2 * np.pi * 50 * x), t, y, p0=[1.0])
b_, a_ = signal.butter(4, 0.2)
filtered = signal.lfilter(b_, a_, y)
bench.result({"peak_hz": peak, "amplitude": round(float(fit[0]), 1), "filtered": len(filtered)})
"#;
    let r = run(&b, source, json!({}));
    assert_eq!(r["value"]["peak_hz"], json!(50.0), "{r}");
    assert_eq!(r["value"]["amplitude"], json!(3.0));
    assert_eq!(r["value"]["filtered"], json!(2000));
}

#[test]
fn only_the_configured_number_of_runs_are_active_and_finished_runs_are_never_deleted() {
    let b = bench_with("full", r#""max_runs":1"#);
    let first = start(&b, "while True:\n    bench.sleep(0.05)\n", json!({}));
    let e = tool(&b, "bench_proc_run", json!({"source": "pass"})).unwrap_err();
    assert!(
        e.contains("1 runs are already active") && e.contains("limit"),
        "{e}"
    );
    assert_eq!(
        tool(&b, "bench_proc_list", json!({})).unwrap()["active_here"],
        json!(1)
    );
    tool(&b, "bench_proc_cancel", json!({"run": first, "wait_s": 20})).unwrap();
    let mut ids = vec![first.clone()];
    for _ in 0..3 {
        ids.push(
            run(&b, "bench.result(1)", json!({}))["run"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let listed = tool(&b, "bench_proc_list", json!({"limit": 50})).unwrap();
    let have: Vec<&str> = listed["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["run"].as_str().unwrap())
        .collect();
    assert_eq!(have.len(), 4, "every finished run is kept: {have:?}");
    for id in &ids {
        assert!(have.contains(&id.as_str()), "{id} kept: {have:?}");
    }
    assert!(tool(&b, "bench_proc_status", json!({"run": first})).is_ok());
}

// Tests [@ANCHOR: proc_store_list_runs]
#[test]
fn finished_runs_older_than_14_days_and_beyond_200_all_survive_a_new_run_start() {
    let b = bench_with("full", "");
    let old_unix = store::now_unix() - 30.0 * 86400.0;
    let mut ids = Vec::new();
    for i in 0..210 {
        let id = format!("20200101-{i:06}");
        let d = b.dir.join("runs").join(&id);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("state.json"),
            json!({"state": "succeeded", "ended_unix": old_unix + i as f64}).to_string(),
        )
        .unwrap();
        ids.push(id);
    }
    run(&b, "bench.result(1)", json!({}));
    for id in &ids {
        assert!(b.dir.join("runs").join(id).is_dir(), "{id} survived");
    }
}

// Tests [@ANCHOR: proc_py_retry]
// Tests [@ANCHOR: proc_py_stats]
// Tests [@ANCHOR: proc_py_series]
// Tests [@ANCHOR: proc_py_checkpoint]
// Tests [@ANCHOR: proc_py_flush_trace]
// Tests [@ANCHOR: proc_py_tracer]
#[test]
fn the_helpers_retry_stats_series_checkpoint_and_trace_do_what_the_manual_says() {
    let b = bench();
    let source = r#"
tries = []
def flaky():
    tries.append(1)
    if len(tries) < 3:
        raise bench.BenchError("t", "not yet")
    return "ok"
got = bench.retry(flaky, tries=3, delay=0.01)
try:
    bench.retry(lambda: bench.call("bench_nope"), tries=2, delay=0.01)
    exhausted = None
except bench.BenchError as error:
    exhausted = error.kind
stats = bench.stats([1, 2, 3, 4])
failures = {"left": 3}
cycled = []
def measure(i):
    if failures["left"] > 0:
        failures["left"] -= 1
        raise bench.BenchError("sweep", "no answer")
    return 10.0 + i
series = bench.series("sweep", 4, measure, retries=1, cycle=lambda: cycled.append(1), cycle_after=2)
bench.checkpoint("after-series", {"values": series["values"]})
try:
    bench.series("bad", 3, lambda i: (_ for _ in ()).throw(bench.BenchError("x", "y")), retries=0, max_failed=1)
except bench.ProcedureFailure as error:
    too_many = [str(error), len(error.context["failed"])]
bench.result({"got": got, "exhausted": exhausted, "stats": stats, "series": series, "cycled": len(cycled), "too_many": too_many})
"#;
    let r = run(&b, source, json!({"trace": true}));
    assert_eq!(r["state"], "succeeded", "{r}");
    let v = &r["value"];
    assert_eq!(v["got"], "ok");
    assert_eq!(v["exhausted"], "tool");
    assert_eq!(v["stats"]["n"], json!(4));
    assert_eq!(v["stats"]["mean"], json!(2.5));
    assert!((v["stats"]["std"].as_f64().unwrap() - 1.2909944487358056).abs() < 1e-12);
    assert_eq!(v["stats"]["spread"], json!(3.0));
    // Three failures in a row: the first point is tried twice (fail, fail -> a power cycle), then fails a third time and is
    // listed as failed; the next three points measure.
    assert_eq!(v["cycled"], json!(1), "{v}");
    assert_eq!(v["series"]["failed"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["series"]["values"], json!([11.0, 12.0, 13.0]));
    assert_eq!(v["series"]["stats"]["n"], json!(3));
    assert_eq!(v["too_many"][1], json!(2));
    assert!(v["too_many"][0]
        .as_str()
        .unwrap()
        .contains("more than 1 points failed"));
    let progress = &r["emitted"]["sweep.progress"];
    assert_eq!(
        (
            progress["done"].clone(),
            progress["of"].clone(),
            progress["cycles"].clone()
        ),
        (json!(4), json!(4), json!(1))
    );
    let cp = b
        .dir
        .join("runs")
        .join(r["run"].as_str().unwrap())
        .join("checkpoints/after-series.json");
    assert_eq!(
        store::read_json(&cp).unwrap()["values"],
        json!([11.0, 12.0, 13.0])
    );
    let st = tool(&b, "bench_proc_status", json!({"run": r["run"]})).unwrap();
    assert!(st["line"].as_u64().unwrap() > 0, "trace: {st}");
    let out = tool(
        &b,
        "bench_proc_output",
        json!({"run": r["run"], "max_bytes": 200000}),
    )
    .unwrap();
    assert!(out["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["kind"] == "trace"));
    assert!(out["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["kind"] == "log"
            && e["msg"]
                .as_str()
                .unwrap()
                .contains("cycling after 2 failures")));
}

// Tests [@ANCHOR: proc_py_check_source]
// Tests [@ANCHOR: proc_cpython_check]
#[test]
fn dry_run_checks_the_source_and_lists_the_tools_with_their_tiers_and_starts_nothing() {
    let b = bench_with("read_config", "");
    let source = "bench.call('bench_example_status')\nbench.call('bench_example_pulse')\nbench.call('bench_nope')\nbench.call(name)\n";
    let r = tool(
        &b,
        "bench_proc_run",
        json!({"source": source, "dry_run": true}),
    )
    .unwrap();
    assert_eq!(
        (r["dry_run"].clone(), r["started"].clone()),
        (json!(true), json!(false)),
        "{r}"
    );
    let calls = r["tool_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 3, "only literal names are listed: {calls:?}");
    let by = |n: &str| calls.iter().find(|c| c["tool"] == n).unwrap();
    assert_eq!(by("bench_example_status")["allowed"], json!(true));
    assert_eq!(by("bench_example_status")["tier"], "read_only");
    assert_eq!(by("bench_example_pulse")["allowed"], json!(false));
    assert_eq!(by("bench_nope")["allowed"], json!(false));
    assert_eq!(
        tool(&b, "bench_proc_list", json!({})).unwrap()["runs"],
        json!([])
    );
    let r = tool(
        &b,
        "bench_proc_run",
        json!({"source": "def (:\n", "dry_run": true}),
    )
    .unwrap();
    assert_eq!(r["source"]["ok"], json!(false), "{r}");
    assert_eq!(r["source"]["line"], json!(1));
}

// Tests [@ANCHOR: proc_cpython_command_line]
// Tests [@ANCHOR: bench_mcp_procedure_cpython_cpython]
#[test]
fn the_command_line_has_the_interpreter_flags_and_the_optional_systemd_wrapper() {
    let limits = backend::Limits {
        memory_mb: 512,
        cpu_s: 5,
        files: 64,
        file_mb: 1,
    };
    let plain = cpython::CPython {
        python: "/usr/bin/python3".into(),
        wrapper: "none".into(),
    };
    let v = cpython::command_line(
        &plain,
        std::path::Path::new("/r/bench_runtime.py"),
        &["/r"],
        &limits,
    );
    assert_eq!(v[..3], ["/usr/bin/python3", "-I", "-B"]);
    assert!(
        !v.contains(&"-W".to_string()),
        "no warning filter: a numpy/scipy version skew must show, not be hidden"
    );
    assert_eq!(v.last().unwrap(), "/r");
    let wrapped = cpython::CPython {
        wrapper: "systemd-run".into(),
        ..plain
    };
    let v = cpython::command_line(
        &wrapped,
        std::path::Path::new("/r/bench_runtime.py"),
        &["/r"],
        &limits,
    );
    assert_eq!(v[0], "systemd-run");
    assert!(v.contains(&"MemoryMax=512M".to_string()) && v.contains(&"--scope".to_string()));
    assert!(v.iter().position(|a| a == "/usr/bin/python3") > v.iter().position(|a| a == "--scope"));
}

fn off_count(b: &Bench) -> usize {
    b.gen
        .received()
        .iter()
        .filter(|c| c.as_str() == "OUTP OFF")
        .count()
}

// Tests [@ANCHOR: proc_safe_run]
// Tests [@ANCHOR: proc_safe_record]
// Tests [@ANCHOR: proc_locks_instrument_of]
#[test]
fn the_safe_state_runs_when_a_run_ends_other_than_by_success_through_the_normal_dispatcher() {
    let b = bench();
    let pulse = r#"bench.call("bench_example_pulse", instrument="gen", level_v=0.1, pulse_s=0.1, confirm=True)
"#;
    let extra = json!({"tier": "full", "confirm_full_tier": true});
    // A time-out needs a budget the slowest start of the program cannot use up: the tests run while the machine is busy.
    let timed = json!({"tier": "full", "confirm_full_tier": true, "wall_s": 5});
    // Success: the procedure did its own switching off; nothing more is done.
    let ok = run(&b, &format!("{pulse}bench.result(1)\n"), extra.clone());
    assert_eq!(
        (ok["state"].clone(), ok["safe_state"].clone()),
        (json!("succeeded"), json!([])),
        "{ok}"
    );
    let after_success = off_count(&b);
    // An error, a crash of the program, a cancel, a time-out and a kill each put the instrument in its safe state.
    let cases = [
        (
            "an error",
            format!("{pulse}raise RuntimeError('boom')\n"),
            "failed",
        ),
        (
            "a crash",
            format!("{pulse}import os\nos._exit(9)\n"),
            "failed",
        ),
        (
            "a time-out",
            format!("{pulse}while True:\n    bench.sleep(0.05)\n"),
            "timed_out",
        ),
        (
            "a kill",
            format!("{pulse}while True:\n    pass\n"),
            "timed_out",
        ),
    ];
    for (what, source, state) in cases {
        let before = off_count(&b);
        let r = run(
            &b,
            &source,
            if state == "timed_out" {
                timed.clone()
            } else {
                extra.clone()
            },
        );
        assert_eq!(r["state"], state, "{what}: {r}");
        let s = r["safe_state"].as_array().unwrap();
        assert_eq!(s.len(), 1, "{what}: {r}");
        assert_eq!(
            (s[0]["tool"].clone(), s[0]["ok"].clone()),
            (json!("bench_example_safe_state"), json!(true)),
            "{what}: {r}"
        );
        assert_eq!(s[0]["args"]["instrument"], "gen");
        assert_eq!(r["safe_state_ok"], json!(true));
        assert!(
            off_count(&b) >= before + 2,
            "{what}: the pulse's own switch-off and the safe state's reached the device"
        );
    }
    let id = start(
        &b,
        &format!("{pulse}while True:\n    bench.sleep(0.05)\n"),
        extra.clone(),
    );
    let t = Instant::now();
    while tool(&b, "bench_proc_status", json!({"run": id})).unwrap()["calls"] != json!(1) {
        assert!(t.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(20));
    }
    let st = tool(&b, "bench_proc_cancel", json!({"run": id, "wait_s": 30})).unwrap();
    assert_eq!(st["state"], "cancelled", "{st}");
    let r = tool(&b, "bench_proc_result", json!({"run": id})).unwrap();
    assert_eq!(r["safe_state"][0]["ok"], json!(true), "{r}");
    let out = tool(
        &b,
        "bench_proc_output",
        json!({"run": id, "max_bytes": 100000}),
    )
    .unwrap();
    assert!(
        out["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "safe_state"),
        "{out}"
    );
    assert!(off_count(&b) > after_success);
    // The record was written before the call and says what was changed.
    let touched = store::read_json(&b.dir.join("runs").join(&id).join("touched.json")).unwrap();
    assert_eq!(touched[0]["trigger"], "bench_example_pulse");
    // A safe state that cannot be reached is said loudly, not dropped.
    let dead = bench();
    let source = format!("{pulse}raise RuntimeError('boom')\n");
    drop(dead.gen.received());
    let r = run(&dead, &source, extra);
    assert_eq!(r["safe_state_ok"], json!(true));
}

// Tests [@ANCHOR: proc_safe_action_for]
// Tests [@ANCHOR: bench_mcp_procedure_safe_rule]
#[test]
fn the_safe_state_rules_name_real_tools_and_only_count_calls_that_change_something() {
    let cfg = Config::default();
    let on = json!({"instrument": "psu", "on": true});
    let a = safe::action_for("bench_psu_output", &on, &cfg).unwrap();
    assert_eq!(
        (a["tool"].clone(), a["args"].clone()),
        (json!("bench_psu_safe_state"), json!({"instrument": "psu"}))
    );
    assert!(
        safe::action_for("bench_psu_output", &json!({"on": false}), &cfg).is_none(),
        "off needs no undoing"
    );
    assert!(
        safe::action_for(
            "bench_psu_output",
            &json!({"on": true, "dry_run": true}),
            &cfg
        )
        .is_none(),
        "a dry run changes nothing"
    );
    let gated = Config {
        safe_state_psu_off: false,
        ..Config::default()
    };
    assert!(
        safe::action_for("bench_psu_output", &on, &gated).is_none(),
        "the config can forbid the supply rule"
    );
    assert!(safe::action_for("bench_vna_generator_fm", &json!({"freq_hz": 1e6}), &cfg).is_some());
    assert_eq!(
        safe::action_for("bench_set", &json!({"trigger_mode": "STOP"}), &cfg).unwrap()["args"]
            ["trigger_mode"],
        "AUTO"
    );
    assert!(safe::action_for("bench_set", &json!({"trigger_mode": "AUTO"}), &cfg).is_none());
    assert!(safe::action_for("bench_set", &json!({"voltage_v": 1.0}), &cfg).is_none());
    assert!(safe::action_for("bench_example_status", &json!({}), &cfg).is_none());
    assert!(safe::action_for("bench_rotator_park", &json!({}), &cfg).is_some());
    assert!(safe::action_for(
        "bench_radioctl_tx_key_test",
        &json!({"instrument": "rig"}),
        &cfg
    )
    .is_some());
    let registered = crate::manual::registered_tools();
    for rule in safe::RULES {
        let safe_info = registered
            .get(rule.safe_tool)
            .unwrap_or_else(|| panic!("safe-state tool {} is not registered", rule.safe_tool));
        assert_ne!(
            safe_info.tier, "full",
            "{}: a safe-state tool must be usable at read_config, below the tool it undoes",
            rule.safe_tool
        );
        for t in rule.triggers {
            assert!(
                registered.contains_key(*t),
                "trigger {t} is not a registered tool"
            );
        }
    }
}

// Tests [@ANCHOR: proc_locks_reserve]
// Tests [@ANCHOR: proc_locks_release]
// Tests [@ANCHOR: proc_locks_owner_text]
// Tests [@ANCHOR: proc_locks_path]
// Tests [@ANCHOR: proc_run_hold]
// Tests [@ANCHOR: proc_run_reserve_op]
// Tests [@ANCHOR: proc_py_reserve]
// Tests [@ANCHOR: proc_py_release]
// Tests [@ANCHOR: proc_py_reserved]
#[test]
fn a_second_run_cannot_drive_an_instrument_another_run_holds_and_reads_share() {
    let b = bench_with("full", r#""lock_wait_s":0.2"#);
    let holder = r#"
bench.reserve("gen")
bench.emit("held", True)
while True:
    bench.sleep(0.05)
"#;
    let a = start(&b, holder, json!({"label": "holder"}));
    let mut polls = 0;
    while tool(&b, "bench_proc_output", json!({"run": a})).unwrap()["emitted"]["held"]
        != json!(true)
    {
        polls += 1;
        assert!(polls < 3000, "gave up after 3000 polls");
        std::thread::sleep(Duration::from_millis(20));
    }
    let source = r#"
seen = {}
def attempt(label, function):
    try:
        function()
        seen[label] = "ok"
    except bench.BenchError as error:
        seen[label] = [error.kind, error.message]
attempt("read", lambda: bench.call("bench_example_status", instrument="gen"))
attempt("drive", lambda: bench.call("bench_example_safe_state", instrument="gen"))
attempt("reserve", lambda: bench.reserve("dmm", "gen", timeout=0.2))
attempt("dmm_free_after_failed_all_or_none", lambda: bench.reserve("dmm", timeout=0.2))
attempt("unknown", lambda: bench.reserve("nope"))
bench.release("dmm")
bench.result(seen)
"#;
    let r = run(&b, source, json!({"tier": "read_config"}));
    let seen = &r["value"];
    assert_eq!(seen["read"], "ok", "reads share: {r}");
    assert_eq!(seen["drive"][0], "lock", "{r}");
    let msg = seen["drive"][1].as_str().unwrap();
    assert!(
        msg.contains(&a) && msg.contains("holder") && msg.contains("\"gen\""),
        "the error names the holder: {msg}"
    );
    assert_eq!(seen["reserve"][0], "lock");
    assert_eq!(
        seen["dmm_free_after_failed_all_or_none"], "ok",
        "a failed reservation takes nothing: {r}"
    );
    assert!(seen["unknown"][1]
        .as_str()
        .unwrap()
        .contains("no instrument named"));
    // Two runs that want the same pair in opposite order do not deadlock: each gives up at its timeout.
    let both = |first: &str, second: &str| {
        format!("bench.reserve('{first}', '{second}', timeout=0.3)\nbench.result('got')\n")
    };
    assert_eq!(run(&b, &both("dmm", "gen"), json!({}))["state"], "failed");
    // The reservation goes with the run.
    tool(&b, "bench_proc_cancel", json!({"run": a, "wait_s": 20})).unwrap();
    let r = run(&b, "with bench.reserved('gen', 'dmm'):\n    bench.call('bench_example_safe_state', instrument='gen')\nbench.result('done')\n", json!({"tier": "read_config"}));
    assert_eq!(r["value"], "done", "{r}");
    let r = run(&b, "bench.reserve('gen')\nraise SystemExit(3)\n", json!({}));
    assert_eq!(r["state"], "failed");
    let r = run(
        &b,
        "bench.reserve('gen', timeout=0.1)\nbench.result(1)\n",
        json!({}),
    );
    assert_eq!(
        r["state"], "succeeded",
        "a finished run released its instruments: {r}"
    );
}

// Tests [@ANCHOR: proc_run_recover_now]
// Tests [@ANCHOR: proc_run_recover]
// Tests [@ANCHOR: proc_run_start_ticks]
// Tests [@ANCHOR: bench_mcp_procedure_run_rec]
#[test]
fn runs_left_active_by_a_dead_server_are_marked_lost_and_their_instruments_made_safe() {
    let b = bench();
    let cfg = b
        .insts
        .iter()
        .find(|i| i.name == "procs")
        .unwrap()
        .procedure
        .clone();
    let make = |state: &str, pid: u32, start: u64| -> String {
        let (id, dir) = store::new_run_dir(&cfg).unwrap();
        let rec = json!({"run": id, "state": state, "started_unix": store::now_unix(), "calls": 3, "server_pid": pid, "server_start": start});
        store::write_json(&dir.join("state.json"), &rec).unwrap();
        let action = json!({"tool": "bench_example_safe_state", "args": {"instrument": "gen"}, "trigger": "bench_example_pulse"});
        store::write_json(&dir.join("touched.json"), &json!([action])).unwrap();
        id
    };
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let dead_pid = gone.id();
    gone.wait().unwrap();
    let me = std::process::id();
    let mine = run::start_ticks(me).expect("this process has a start time");
    let lost = make("running", dead_pid, 4242);
    let reused = make("running", me, mine + 1);
    let live = make("running", me, mine);
    let finished = make("succeeded", dead_pid, 4242);
    let before = off_count(&b);
    let found = run::recover_now(&b.insts);
    let ids: Vec<&str> = found.iter().map(|f| f["run"].as_str().unwrap()).collect();
    assert!(
        ids.contains(&lost.as_str()) && ids.contains(&reused.as_str()),
        "a dead server, and a pid reused by another process: {ids:?}"
    );
    assert!(
        !ids.contains(&live.as_str()) && !ids.contains(&finished.as_str()),
        "a live server's run and a finished run are left alone: {ids:?}"
    );
    assert_eq!(
        tool(&b, "bench_proc_status", json!({"run": lost})).unwrap()["state"],
        "lost"
    );
    assert_eq!(
        tool(&b, "bench_proc_status", json!({"run": live})).unwrap()["state"],
        "running"
    );
    assert_eq!(
        tool(&b, "bench_proc_status", json!({"run": finished})).unwrap()["state"],
        "succeeded"
    );
    let r = tool(&b, "bench_proc_result", json!({"run": lost})).unwrap();
    assert_eq!(
        (
            r["state"].clone(),
            r["failure"]["kind"].clone(),
            r["safe_state_ok"].clone()
        ),
        (json!("lost"), json!("lost"), json!(true)),
        "{r}"
    );
    assert_eq!(r["safe_state"][0]["tool"], "bench_example_safe_state");
    assert!(
        off_count(&b) >= before + 2,
        "the safe state reached the device for both lost runs"
    );
    assert!(
        run::recover_now(&b.insts).is_empty(),
        "a second pass finds nothing new"
    );
    run::recover(&b.insts);
}

// Tests [@ANCHOR: proc_run_recover_now]
#[test]
fn a_run_is_not_called_lost_before_its_result_is_written() {
    let b = bench();
    let cfg = b
        .insts
        .iter()
        .find(|i| i.name == "procs")
        .unwrap()
        .procedure
        .clone();
    let (id, dir) = store::new_run_dir(&cfg).unwrap();
    let rec = json!({"run": id, "state": "running", "started_unix": store::now_unix(), "calls": 0, "server_pid": 0, "server_start": 0});
    store::write_json(&dir.join("state.json"), &rec).unwrap();
    // A directory where the result's temporary file goes makes writing the result fail.
    std::fs::create_dir(dir.join("result.tmp")).unwrap();
    run::recover_now(&b.insts);
    assert_eq!(
        tool(&b, "bench_proc_status", json!({"run": id})).unwrap()["state"],
        "running"
    );
    std::fs::remove_dir(dir.join("result.tmp")).unwrap();
    run::recover_now(&b.insts);
    assert_eq!(
        tool(&b, "bench_proc_status", json!({"run": id})).unwrap()["state"],
        "lost"
    );
    assert_eq!(
        tool(&b, "bench_proc_result", json!({"run": id})).unwrap()["failure"]["kind"],
        "lost"
    );
}

// Tests [@ANCHOR: proc_run_stop_all]
#[test]
fn shutdown_cancels_every_live_run_and_waits_for_its_cleanup_and_safe_state() {
    let b = bench_with("full", r#""grace_s":60"#);
    let source = r#"
bench.cleanup(lambda: bench.emit("cleanup", "ran"))
bench.emit("started", True)
while True:
    bench.sleep(0.05)
"#;
    let id = start(&b, source, json!({}));
    let mut polls = 0;
    while tool(&b, "bench_proc_output", json!({"run": id})).unwrap()["emitted"]["started"]
        != json!(true)
    {
        polls += 1;
        assert!(polls < 3000, "gave up after 3000 polls");
        std::thread::sleep(Duration::from_millis(20));
    }
    run::stop_all(Some(&store::root(
        &b.insts
            .iter()
            .find(|i| i.name == "procs")
            .unwrap()
            .procedure,
    )));
    let r = tool(&b, "bench_proc_result", json!({"run": id})).unwrap();
    assert_eq!(
        (r["state"].clone(), r["failure"]["reason"].clone()),
        (json!("cancelled"), json!("shutdown")),
        "{r}"
    );
    assert_eq!(r["emitted"]["cleanup"], "ran");
}

// Tests [@ANCHOR: proc_saved_save]
// Tests [@ANCHOR: proc_saved_load]
// Tests [@ANCHOR: proc_saved_delete]
// Tests [@ANCHOR: proc_saved_list]
// Tests [@ANCHOR: proc_saved_valid_name]
// Tests [@ANCHOR: proc_saved_dir_of]
#[test]
fn saved_procedures_have_versions_a_declared_tier_and_run_by_name() {
    let b = bench();
    let save = |a: Value| tool(&b, "bench_proc_save", a);
    let src = "bench.result(bench.call('bench_example_status', instrument='gen')['model'])\n";
    let s = save(json!({"name": "model-of-gen", "source": src, "tier": "read_only", "description": "reads the model", "note": "first"})).unwrap();
    assert_eq!(
        (s["version"].clone(), s["tool_calls"][0]["tool"].clone()),
        (json!(1), json!("bench_example_status")),
        "{s}"
    );
    let e = save(json!({"name": "Bad Name", "source": src, "tier": "read_only"})).unwrap_err();
    assert!(e.contains("not a procedure name"), "{e}");
    let e = save(json!({"name": "../x", "source": src, "tier": "read_only"})).unwrap_err();
    assert!(e.contains("not a procedure name"), "{e}");
    let e = save(json!({"name": "pulser", "source": "bench.call('bench_example_pulse')\n", "tier": "read_config"})).unwrap_err();
    assert!(
        e.contains("needs tier full") && e.contains("declared tier is read_config"),
        "{e}"
    );
    let e = save(json!({"name": "broken", "source": "def (:\n", "tier": "read_only"})).unwrap_err();
    assert!(e.contains("does not compile"), "{e}");
    assert!(save(json!({"name": "x", "source": src, "tier": "root"})).is_err());
    let v2 = save(json!({"name": "model-of-gen", "source": format!("{src}# v2\n"), "tier": "read_config", "note": "second"})).unwrap();
    assert_eq!(v2["version"], json!(2));
    let l = tool(&b, "bench_proc_load", json!({"name": "model-of-gen"})).unwrap();
    assert_eq!(
        (
            l["version"].clone(),
            l["tier"].clone(),
            l["description"].clone()
        ),
        (json!(2), json!("read_config"), json!("reads the model"))
    );
    assert!(l["source"].as_str().unwrap().contains("# v2"));
    let l1 = tool(
        &b,
        "bench_proc_load",
        json!({"name": "model-of-gen", "version": 1}),
    )
    .unwrap();
    assert_eq!(
        (l1["tier"].clone(), l1["versions"].as_array().unwrap().len()),
        (json!("read_only"), 2)
    );
    assert!(tool(
        &b,
        "bench_proc_load",
        json!({"name": "model-of-gen", "version": 9})
    )
    .unwrap_err()
    .contains("no version 9"));
    // a version of the wrong type is refused, never read as "latest" or (for delete) "every version"
    for v in [json!("1"), json!(1.5), json!(-1)] {
        let args = json!({"name": "model-of-gen", "version": v, "confirm": true});
        for t in ["bench_proc_load", "bench_proc_delete"] {
            let e = tool(&b, t, args.clone()).unwrap_err();
            assert!(e.contains("version must be a whole number"), "{t}: {e}");
        }
    }
    assert!(tool(&b, "bench_proc_load", json!({"name": "model-of-gen"})).is_ok());
    assert!(tool(&b, "bench_proc_load", json!({"name": "nobody"}))
        .unwrap_err()
        .contains("no saved procedure"));
    let list = tool(&b, "bench_proc_list", json!({})).unwrap();
    assert_eq!(
        (
            list["saved"][0]["name"].clone(),
            list["saved"][0]["latest"].clone(),
            list["saved"][0]["versions"].clone()
        ),
        (json!("model-of-gen"), json!(2), json!(2))
    );
}

// Tests [@ANCHOR: proc_saved_save]
#[test]
fn a_saved_procedure_is_run_by_name_with_its_declared_tier_and_no_version_is_pruned() {
    let b = bench();
    let src = "bench.result(bench.call('bench_example_status', instrument='gen')['model'])\n";
    tool(
        &b,
        "bench_proc_save",
        json!({"name": "model", "source": src, "tier": "read_only"}),
    )
    .unwrap();
    let r = tool(&b, "bench_proc_run", json!({"name": "model"})).unwrap();
    let r = finish(&b, r["run"].as_str().unwrap());
    assert_eq!(
        (r["state"].clone(), r["value"].clone()),
        (json!("succeeded"), json!("EXAMPLE-1000")),
        "{r}"
    );
    let st = tool(&b, "bench_proc_status", json!({"run": r["run"]})).unwrap();
    assert_eq!(
        (st["label"].clone(), st["tier_cap"].clone()),
        (json!("model@1"), json!("read_only"))
    );
    let e = tool(
        &b,
        "bench_proc_run",
        json!({"name": "model", "source": "pass"}),
    )
    .unwrap_err();
    assert!(e.contains("not both"), "{e}");
    assert!(tool(&b, "bench_proc_run", json!({"name": "nobody"}))
        .unwrap_err()
        .contains("no saved procedure"));
    assert!(tool(&b, "bench_proc_run", json!({}))
        .unwrap_err()
        .contains("source (or the name"));
    // A cap above the declared tier can be chosen; the saved tier is only the default.
    let r = tool(
        &b,
        "bench_proc_run",
        json!({"name": "model", "tier": "read_config"}),
    )
    .unwrap();
    assert_eq!(r["tier_cap"], "read_config");
    finish(&b, r["run"].as_str().unwrap());
    for i in 0..25 {
        tool(
            &b,
            "bench_proc_save",
            json!({"name": "model", "source": format!("{src}# {i}\n"), "tier": "read_only"}),
        )
        .unwrap();
    }
    let l = tool(&b, "bench_proc_load", json!({"name": "model"})).unwrap();
    assert_eq!(l["version"], json!(26));
    assert_eq!(
        l["versions"].as_array().unwrap().len(),
        26,
        "no version is pruned"
    );
    assert!(
        tool(
            &b,
            "bench_proc_load",
            json!({"name": "model", "version": 1})
        )
        .is_ok(),
        "the oldest version is kept"
    );
    // Deleting needs a confirm; one version goes, then all.
    let e = tool(
        &b,
        "bench_proc_delete",
        json!({"name": "model", "confirm": false}),
    )
    .unwrap_err();
    assert!(e.contains("confirm true"), "{e}");
    let d = tool(
        &b,
        "bench_proc_delete",
        json!({"name": "model", "version": 26, "confirm": true}),
    )
    .unwrap();
    assert_eq!(d["deleted"], "version 26");
    assert_eq!(
        tool(&b, "bench_proc_load", json!({"name": "model"})).unwrap()["version"],
        json!(25)
    );
    assert!(tool(
        &b,
        "bench_proc_delete",
        json!({"name": "model", "version": 99, "confirm": true})
    )
    .is_err());
    tool(
        &b,
        "bench_proc_delete",
        json!({"name": "model", "confirm": true}),
    )
    .unwrap();
    assert!(tool(&b, "bench_proc_load", json!({"name": "model"})).is_err());
    let left = tool(&b, "bench_proc_list", json!({})).unwrap();
    let mine: Vec<&Value> = left["saved"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["shipped"] != json!(true))
        .collect();
    assert!(mine.is_empty(), "{mine:?}");
}

// Tests [@ANCHOR: proc_py_ask_operator]
// Tests [@ANCHOR: proc_run_answer]
// Tests [@ANCHOR: proc_run_poll_ask]
// Tests [@ANCHOR: proc_run_clear_ask]
// Tests [@ANCHOR: proc_run_paused]
#[test]
fn the_operator_prompt_pauses_the_run_without_using_its_wall_clock_budget() {
    let b = bench();
    let source = r#"
answer = bench.ask_operator("Connect the dummy load, then answer 'done'.")
left = bench.deadline()
bench.result({"answer": answer, "deadline_left": left})
"#;
    let id = start(&b, source, json!({"wall_s": 6}));
    let t = Instant::now();
    let mut st;
    loop {
        st = tool(&b, "bench_proc_status", json!({"run": id})).unwrap();
        if st["state"] == "waiting_operator" {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(20), "{st}");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        st["awaiting"]["message"]
            .as_str()
            .unwrap()
            .contains("dummy load"),
        "{st}"
    );
    assert_eq!(st["finished"], json!(false));
    assert!(tool(
        &b,
        "bench_proc_input",
        json!({"run": "r00000000000000", "answer": "x"})
    )
    .is_err());
    // Longer than the wall-clock budget: the wait does not count.
    std::thread::sleep(Duration::from_millis(6500));
    let st = tool(&b, "bench_proc_status", json!({"run": id})).unwrap();
    assert_eq!(
        st["state"], "waiting_operator",
        "waiting longer than wall_s is not a time-out: {st}"
    );
    let a = tool(&b, "bench_proc_input", json!({"run": id, "answer": "done"})).unwrap();
    assert_eq!(a["answered"], json!(true));
    let r = finish(&b, &id);
    assert_eq!(r["state"], "succeeded", "{r}");
    assert_eq!(r["value"]["answer"], "done");
    assert!(r["value"]["deadline_left"].as_f64().unwrap() > 3.0, "{r}");
    let st = tool(&b, "bench_proc_status", json!({"run": id})).unwrap();
    assert!(
        st["paused_s"].as_f64().unwrap() > 6.0 && st["awaiting"].is_null(),
        "{st}"
    );
    let out = tool(
        &b,
        "bench_proc_output",
        json!({"run": id, "max_bytes": 100000}),
    )
    .unwrap();
    let kinds: Vec<&str> = out["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"ask") && kinds.contains(&"answer"),
        "{kinds:?}"
    );
    let e = tool(
        &b,
        "bench_proc_input",
        json!({"run": id, "answer": "again"}),
    )
    .unwrap_err();
    assert!(
        e.contains("not running in this server") || e.contains("not waiting for the operator"),
        "{e}"
    );
}

// Tests [@ANCHOR: bench_mcp_procedure_run_ask]
#[test]
fn a_prompt_nobody_answers_stops_the_run_at_the_operator_limit_and_a_cancel_ends_the_wait() {
    let b = bench_with("full", r#""operator_timeout_s":1"#);
    let r = run(&b, "bench.ask_operator('hello?')\n", json!({"wall_s": 60}));
    assert_eq!(
        (r["state"].clone(), r["failure"]["reason"].clone()),
        (json!("timed_out"), json!("operator_timeout")),
        "{r}"
    );
    let id = start(&b, "bench.ask_operator('wait', timeout=60)\n", json!({}));
    let mut polls = 0;
    while tool(&b, "bench_proc_status", json!({"run": id})).unwrap()["state"] != "waiting_operator"
    {
        polls += 1;
        assert!(polls < 3000, "gave up after 3000 polls");
        std::thread::sleep(Duration::from_millis(20));
    }
    let st = tool(&b, "bench_proc_cancel", json!({"run": id, "wait_s": 20})).unwrap();
    assert_eq!(st["state"], "cancelled", "{st}");
    let e = tool(&b, "bench_proc_input", json!({"run": id, "answer": "late"})).unwrap_err();
    assert!(
        e.contains("not running in this server") || e.contains("not waiting"),
        "{e}"
    );
    // A second prompt while one is pending is refused.
    let source = "import threading\ndef second():\n    bench.sleep(0.3)\n    try:\n        bench.ask_operator('two')\n    except bench.BenchError as error:\n        bench.emit('second', error.kind)\nthreading.Thread(target=second).start()\nbench.ask_operator('one', timeout=1)\n";
    let r = run(&b, source, json!({}));
    assert_eq!(r["state"], "timed_out", "{r}");
    assert_eq!(r["emitted"]["second"], "policy", "{r}");
}

// [@ANCHOR: bench_mcp_procedure_tests_world]
/// The mock bench of the example procedures: three example instruments whose fake devices share one simulated world. `gen` is the
/// generator (a pulse programs its level), `scope` reads that level, `vna` reads twice the level and can be broken until it is
/// power-cycled (`OUTP OFF`, what bench_example_safe_state sends, plays the power cycle).
pub struct World {
    pub level: f64,
    pub scope_drift: f64,
    pub vna_broken: bool,
    pub vna_cycles: u32,
    pub vna_reads: u32,
}

// [@ANCHOR: bench_mcp_procedure_tests_coupled]
pub struct Coupled {
    pub bench: Bench,
    pub world: std::sync::Arc<std::sync::Mutex<World>>,
}

pub fn coupled_bench() -> Coupled {
    use crate::example::testkit::Reply;
    use std::sync::{Arc, Mutex};
    let world = Arc::new(Mutex::new(World {
        level: 0.0,
        scope_drift: 0.0,
        vna_broken: false,
        vna_cycles: 0,
        vna_reads: 0,
    }));
    let idn = || Reply::Text("ACME,EXAMPLE-1000,SN-0000,1.0.0".to_string());
    let w = world.clone();
    let mut on = false;
    let gen = FakeDevice::serve(move |c| match c {
        "*IDN?" => idn(),
        "OUTP?" => Reply::Text(if on { "ON" } else { "OFF" }.into()),
        "OUTP ON" => {
            on = true;
            Reply::Silent
        }
        "OUTP OFF" => {
            on = false;
            Reply::Silent
        }
        "LEV?" => Reply::Text(format!("{:.3}", w.lock().unwrap().level)),
        _ => {
            if let Some(v) = c.strip_prefix("LEV ") {
                w.lock().unwrap().level = v.parse().unwrap_or(0.0);
            }
            Reply::Silent
        }
    });
    let w = world.clone();
    let scope = FakeDevice::serve(move |c| match c {
        "*IDN?" => idn(),
        "OUTP?" => Reply::Text("OFF".into()),
        "LEV?" => Reply::Text("0".into()),
        "MEAS:VOLT?" => {
            let g = w.lock().unwrap();
            Reply::Text(format!("{:.3}", g.level * (1.0 + g.scope_drift)))
        }
        _ => Reply::Silent,
    });
    let w = world.clone();
    let vna = FakeDevice::serve(move |c| match c {
        "*IDN?" => idn(),
        "OUTP?" => Reply::Text("OFF".into()),
        "LEV?" => Reply::Text("0".into()),
        "OUTP OFF" => {
            let mut g = w.lock().unwrap();
            g.vna_broken = false;
            g.vna_cycles += 1;
            Reply::Silent
        }
        "MEAS:VOLT?" => {
            let mut g = w.lock().unwrap();
            g.vna_reads += 1;
            if g.vna_broken {
                Reply::Text("--".into())
            } else {
                Reply::Text(format!(
                    "{:.4}",
                    2.0 * g.level + 0.001 * f64::from(g.vna_reads)
                ))
            }
        }
        _ => Reply::Silent,
    });
    let dir = crate::testdir::scratch(&format!("bench_proc_coupled_{}", gen.port()));
    let text = format!(
        r#"{{"instruments":{{
        "gen":{{"driver":"example","tier":"full","host":"127.0.0.1","port":{}}},
        "scope":{{"driver":"example","tier":"full","host":"127.0.0.1","port":{}}},
        "vna":{{"driver":"example","tier":"full","host":"127.0.0.1","port":{}}},
        "procs":{{"driver":"procedure","tier":"full","dir":"{}","grace_s":1.0}}}}}}"#,
        gen.port(),
        scope.port(),
        vna.port(),
        dir.display()
    );
    Coupled {
        bench: Bench {
            insts: config::parse(&text).unwrap(),
            dir,
            gen,
            dmm: scope,
            _extra: vec![vna],
        },
        world,
    }
}

// Tests [@ANCHOR: proc_examples_find]
// Tests [@ANCHOR: proc_py_series]
// Tests [@ANCHOR: bench_mcp_procedure_tests_coupled]
// Tests [@ANCHOR: bench_mcp_procedure_tests_world]
// Tests [@ANCHOR: bench_mcp_procedure_examples_example]
#[test]
fn the_sweep_series_example_retries_power_cycles_and_tabulates_the_spread_on_the_mock_bench() {
    let c = coupled_bench();
    let b = &c.bench;
    {
        let mut w = c.world.lock().unwrap();
        w.level = 1.5;
        w.vna_broken = true;
    }
    let args = json!({"count": 4, "retries": 1, "cycle_after": 2, "sweep_tool": "bench_example_measure", "sweep_args": {"instrument": "vna"},
        "cycle_tool": "bench_example_safe_state", "cycle_args": {"instrument": "vna"}});
    let r = tool(
        b,
        "bench_proc_run",
        json!({"name": "example-sweep-series", "args": args}),
    )
    .unwrap();
    assert_eq!(r["tier_cap"], "read_config");
    let r = finish(b, r["run"].as_str().unwrap());
    assert_eq!(r["state"], "succeeded", "{r}");
    let v = &r["value"];
    assert_eq!(
        v["power_cycles"],
        json!(1),
        "the unit was broken until it was power-cycled once: {v}"
    );
    assert_eq!(v["failed"], json!([]));
    assert_eq!(v["table"].as_array().unwrap().len(), 4);
    let spread = v["spread"].as_f64().unwrap();
    assert!(
        spread > 0.0 && spread < 0.01,
        "the simulated unit drifts by 1 mV per reading: {spread}"
    );
    assert!((v["table"][0]["mean"].as_f64().unwrap() - 3.0).abs() < 0.05);
    assert_eq!(c.world.lock().unwrap().vna_cycles, 1);
    assert_eq!(r["emitted"]["sweep.progress"]["done"], json!(4));
    // A unit the power cycle does not fix: the points fail, the run fails and its report names them.
    c.world.lock().unwrap().vna_broken = true;
    let args = json!({"count": 4, "retries": 0, "cycle_after": 1, "sweep_tool": "bench_example_measure", "sweep_args": {"instrument": "vna"},
        "cycle_tool": "bench_example_status", "cycle_args": {"instrument": "gen"}});
    let r = tool(
        b,
        "bench_proc_run",
        json!({"name": "example-sweep-series", "args": args}),
    )
    .unwrap();
    let r = finish(b, r["run"].as_str().unwrap());
    assert_eq!(r["state"], "failed", "{r}");
    assert_eq!(r["failure"]["type"], "ProcedureFailure");
    assert_eq!(
        r["failure"]["context"]["failed"].as_array().unwrap().len(),
        2
    );
    assert!(r["failure"]["context"]["failed"][0]["error"]
        .as_str()
        .unwrap()
        .contains("not a finite number"));
    // The shipped text is the manual page's text, and the reserved names cannot be written over.
    for (name, page) in [
        ("example-sweep-series", "sweep-series-with-retries"),
        ("example-soak-round", "soak-round"),
        (
            "example-calibration-sequence",
            "calibration-with-operator-steps",
        ),
    ] {
        let shipped = tool(b, "bench_proc_load", json!({"name": name})).unwrap();
        assert_eq!(
            (shipped["shipped"].clone(), shipped["version"].clone()),
            (json!(true), json!(1))
        );
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("manual/procedures/{page}.md")),
        )
        .unwrap();
        let fenced = text
            .split("```python\n")
            .nth(1)
            .and_then(|t| t.split("\n```").next())
            .unwrap();
        assert_eq!(
            fenced.trim_end(),
            shipped["source"].as_str().unwrap().trim_end(),
            "{page}: the manual page and the shipped example differ"
        );
        let e = tool(
            b,
            "bench_proc_save",
            json!({"name": name, "source": "pass", "tier": "read_only"}),
        )
        .unwrap_err();
        assert!(e.contains("shipped example"), "{e}");
        assert!(tool(
            b,
            "bench_proc_delete",
            json!({"name": name, "confirm": true})
        )
        .unwrap_err()
        .contains("shipped example"));
    }
    assert!(tool(b, "bench_proc_load", json!({"name": "example-nothing"})).is_err());
    assert!(tool(
        b,
        "bench_proc_load",
        json!({"name": "example-soak-round", "version": 2})
    )
    .is_err());
    let listed = tool(b, "bench_proc_list", json!({})).unwrap();
    assert_eq!(
        listed["saved"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["shipped"] == json!(true))
            .count(),
        3
    );
}

#[test]
fn the_soak_round_example_compares_with_a_baseline_and_counts_errors_and_wrong_readings_on_the_mock_bench(
) {
    let c = coupled_bench();
    let b = &c.bench;
    let roles = |extra: Value| {
        let mut a = json!({
            "rounds": 3, "levels": [0.2, 0.4], "tolerance": 0.05,
            "generator": {"tool": "bench_example_pulse", "args": {"instrument": "gen", "pulse_s": 0.1, "confirm": true}, "level_arg": "level_v"},
            "generator_off": {"tool": "bench_example_safe_state", "args": {"instrument": "gen"}},
            "scope": {"tool": "bench_example_measure", "args": {"instrument": "scope"}, "value": "voltage_v"},
            "vna": {"tool": "bench_example_measure", "args": {"instrument": "vna"}, "value": "voltage_v"},
        });
        a.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        a
    };
    let go = |a: Value| {
        let r = tool(b, "bench_proc_run", json!({"name": "example-soak-round", "args": a, "tier": "full", "confirm_full_tier": true, "wall_s": 120})).unwrap();
        finish(b, r["run"].as_str().unwrap())
    };
    let offs = b
        .gen
        .received()
        .iter()
        .filter(|c| c.as_str() == "OUTP OFF")
        .count();
    let r = go(roles(json!({})));
    assert_eq!(r["state"], "succeeded", "{r}");
    let v = &r["value"];
    assert_eq!(
        (v["rounds"].clone(), v["ERROR"].clone(), v["WRONG"].clone()),
        (json!(3), json!(0), json!(0)),
        "{v}"
    );
    assert!(
        (v["baseline"]["scope"][1].as_f64().unwrap() - 0.4).abs() < 1e-9,
        "round 1 is the baseline: {v}"
    );
    assert_eq!(r["emitted"]["round.3"]["wrong"], json!(0));
    assert!(
        b.gen
            .received()
            .iter()
            .filter(|c| c.as_str() == "OUTP OFF")
            .count()
            > offs,
        "the cleanup handler switched the generator off"
    );
    // A scope that has drifted from the baseline given by the caller: every reading is WRONG.
    c.world.lock().unwrap().scope_drift = 0.5;
    let r = go(roles(
        json!({"rounds": 2, "baseline": {"scope": [0.2, 0.4], "vna": [0.4, 0.8]}}),
    ));
    let v = &r["value"];
    assert_eq!(
        (v["ERROR"].clone(), v["WRONG"].clone()),
        (json!(0), json!(4)),
        "{r}"
    );
    assert_eq!(v["wrong"][0]["instrument"], "scope");
    assert!((v["wrong"][0]["value"].as_f64().unwrap() - 0.3).abs() < 0.01);
    // A broken VNA gives errors, not wrong numbers.
    {
        let mut w = c.world.lock().unwrap();
        w.scope_drift = 0.0;
        w.vna_broken = true;
    }
    let r = go(roles(
        json!({"rounds": 2, "baseline": {"scope": [0.2, 0.4], "vna": [0.4, 0.8]}}),
    ));
    let v = &r["value"];
    assert_eq!(
        (v["ERROR"].clone(), v["WRONG"].clone()),
        (json!(4), json!(0)),
        "{r}"
    );
    assert_eq!(v["errors"][0]["instrument"], "vna");
}

#[test]
fn the_calibration_example_waits_for_the_operator_at_each_standard_and_stops_on_abort() {
    let c = coupled_bench();
    let b = &c.bench;
    let args = json!({"standards": ["open", "short"], "measure_tool": "bench_example_measure", "measure_args": {"instrument": "scope"},
        "build_tool": "bench_example_status", "build_args": {"instrument": "gen"}});
    let answer = |id: &str, expect: &str, text: &str| {
        let t = Instant::now();
        loop {
            let st = tool(b, "bench_proc_status", json!({"run": id})).unwrap();
            if st["state"] == "waiting_operator"
                && st["awaiting"]["message"].as_str().unwrap().contains(expect)
            {
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(30), "{st}");
            std::thread::sleep(Duration::from_millis(20));
        }
        tool(b, "bench_proc_input", json!({"run": id, "answer": text})).unwrap();
    };
    let r = tool(
        b,
        "bench_proc_run",
        json!({"name": "example-calibration-sequence", "args": args, "wall_s": 5}),
    )
    .unwrap();
    let id = r["run"].as_str().unwrap().to_string();
    answer(&id, "open standard", "done");
    std::thread::sleep(Duration::from_millis(1200));
    answer(&id, "short standard", "done");
    let r = finish(b, &id);
    assert_eq!(r["state"], "succeeded", "{r}");
    assert_eq!(r["value"]["measured"], json!(["open", "short"]));
    assert_eq!(r["value"]["built"]["model"], "EXAMPLE-1000");
    let r = tool(
        b,
        "bench_proc_run",
        json!({"name": "example-calibration-sequence", "args": args}),
    )
    .unwrap();
    let id = r["run"].as_str().unwrap().to_string();
    answer(&id, "open standard", "done");
    answer(&id, "short standard", "abort");
    let r = finish(b, &id);
    assert_eq!(r["state"], "failed", "{r}");
    assert_eq!(
        r["failure"]["message"],
        "the operator stopped the calibration"
    );
    assert_eq!(r["failure"]["context"]["measured"], json!(["open"]));
}

// Tests [@ANCHOR: proc_store_read_stream]
// Tests [@ANCHOR: proc_view_result]
#[test]
fn the_error_tail_is_the_end_of_the_output() {
    let dir = crate::testdir::TestDir::new("bench_proc_tail");
    let f = dir.join("stderr.txt");
    std::fs::write(&f, format!("{}END", "x".repeat(5000))).unwrap();
    let tail = store::read_tail(&f, 2000);
    assert!(
        tail.len() == 2000 && tail.ends_with("END"),
        "the tail is the last bytes"
    );
    std::fs::write(&f, "short").unwrap();
    assert_eq!(store::read_tail(&f, 2000), "short");
    assert_eq!(store::read_tail(&dir.join("none"), 2000), "");
}

// Tests [@ANCHOR: proc_py_failure_report]
// Tests [@ANCHOR: proc_py_finite]
#[test]
fn a_failure_context_with_infinity_or_the_word_nan_still_gives_a_report() {
    let b = bench();
    let source = r#"
bench.expect(False, "bad", gain=float("inf"), low=float("nan"), word="NaN is a word", seq=[float("-inf"), 1.5])
"#;
    let r = run(&b, source, json!({}));
    assert_eq!(r["state"], "failed", "{r}");
    let c = &r["failure"]["context"];
    assert_eq!(c["gain"], json!(null), "{r}");
    assert_eq!(c["low"], json!(null));
    assert_eq!(c["word"], json!("NaN is a word"));
    assert_eq!(c["seq"], json!([null, 1.5]));
}

// Tests [@ANCHOR: proc_store_event_append]
// Tests [@ANCHOR: proc_store_event_dropped]
#[test]
fn a_full_event_list_gets_one_truncated_line_and_then_only_counts() {
    let dir = crate::testdir::scratch("bench_proc_test__event_cap");
    let mut log = store::EventLog::open(&dir, 0.0).unwrap();
    let big = "x".repeat(1 << 20);
    // Seven 1 MiB events leave room for less than the next 2 MiB one, which becomes the truncated marker.
    for _ in 0..7 {
        assert_ne!(log.append("big", json!({"pad": big})), 0);
    }
    let huge = "x".repeat(2 << 20);
    log.append("huge", json!({"pad": huge}));
    // The list counts as full from here: a small event must be dropped, not stored after the marker.
    assert_eq!(log.append("small", json!({})), 0);
    assert_eq!(log.dropped(), 1);
    let text = std::fs::read_to_string(dir.join("events.jsonl")).unwrap();
    assert_eq!(text.matches("\"truncated\"").count(), 1);
    assert!(!text.contains("\"small\""));
    let _ = std::fs::remove_dir_all(&dir);
}

// Tests [@ANCHOR: proc_py_finite]
// Tests [@ANCHOR: proc_py_strict_dumps]
// Tests [@ANCHOR: proc_py_execute]
// Tests [@ANCHOR: proc_py_wire_send]
#[test]
fn a_nan_in_an_emitted_value_or_the_result_becomes_null_and_the_run_still_succeeds() {
    let b = bench();
    let source = r#"
bench.emit("reading", float("nan"))
bench.emit("pair", (1.5, float("inf")))
bench.result({"v": float("nan"), "seq": (1, float("-inf")), "ok": 2.5})
"#;
    let r = run(&b, source, json!({}));
    assert_eq!(r["state"], "succeeded", "{r}");
    assert_eq!(r["value"], json!({"v": null, "seq": [1, null], "ok": 2.5}));
    assert_eq!(r["emitted"]["reading"], json!(null));
    assert_eq!(r["emitted"]["pair"], json!([1.5, null]));
}
