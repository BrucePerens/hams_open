// SPDX-License-Identifier: AGPL-3.0-or-later
//! `voice_corpus_recorder [--check] CONFIG.json`: records SSB voice segments and FT8 decodes from a local `radiod`.
//! `--check` prints the parsed configuration and exits.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

// [@ANCHOR: vcr_main]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let check = args.iter().any(|a| a == "--check");
    let Some(path) = args.iter().find(|a| !a.starts_with("--")) else {
        eprintln!("usage: voice_corpus_recorder [--check] CONFIG.json");
        return std::process::ExitCode::from(2);
    };
    let cfg = std::fs::read_to_string(path)
        .map_err(|e| format!("{path}: {e}"))
        .and_then(|t| serde_json::from_str(&t).map_err(|e| format!("{path}: {e}")))
        .and_then(|v| voice_corpus_recorder::config::parse(&v));
    let cfg = match cfg {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return std::process::ExitCode::from(2);
        }
    };
    if check {
        println!("{cfg:#?}");
        return std::process::ExitCode::SUCCESS;
    }
    match voice_corpus_recorder::run::run(cfg, Arc::new(AtomicBool::new(false))) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
