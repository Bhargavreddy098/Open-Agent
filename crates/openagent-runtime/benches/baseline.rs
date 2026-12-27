//! Deterministic benchmark baselines for the Phase 0.4 harness.
//!
//! Run with `cargo bench -p openagent-runtime --bench baseline`. Prints one JSON
//! document of per-case sample statistics so CI can compare a run against the
//! recorded baseline without inventing latency targets. Fixtures come from fixed
//! constants and a fixed-seed LCG (no wall clock, OS randomness, or network);
//! timing uses `std::time::Instant` only. Output goes to
//! `<workspace>/target/bench/baseline.json` (override `OPENAGENT_BENCH_OUT`).

#![allow(clippy::cast_precision_loss)] // millisecond statistics are reported as f64

#[path = "baseline/cases.rs"]
mod cases;
#[path = "baseline/fixtures.rs"]
mod fixtures;
#[path = "baseline/stats.rs"]
mod stats;

use cases::{compaction_case, diff_case, sse_case, store_case, token_case, transcript_case};
use fixtures::build_fixtures;
use stats::render_json;
use std::path::PathBuf;

fn main() {
    if let Err(err) = run() {
        eprintln!("bench baseline failed: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let fixtures = build_fixtures()?;
    let cases = [
        transcript_case(&fixtures)?,
        token_case(&fixtures)?,
        compaction_case(&fixtures)?,
        sse_case(&fixtures)?,
        store_case(&fixtures)?,
        diff_case(&fixtures)?,
    ];
    let document = render_json(&cases)?;
    let out_path = output_path();
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {} failed: {err}", parent.display()))?;
    }
    std::fs::write(&out_path, format!("{document}\n"))
        .map_err(|err| format!("write {} failed: {err}", out_path.display()))?;
    println!("{document}");
    eprintln!("baseline written to {}", out_path.display());
    Ok(())
}

/// Output path: `OPENAGENT_BENCH_OUT` when set, else the workspace `target/bench/baseline.json`.
fn output_path() -> PathBuf {
    if let Ok(custom) = std::env::var("OPENAGENT_BENCH_OUT") {
        if !custom.trim().is_empty() {
            return PathBuf::from(custom);
        }
    }
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    root.pop();
    root.pop();
    root.join("target").join("bench").join("baseline.json")
}
