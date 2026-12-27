//! Sampling, iteration calibration, summary statistics, and JSON rendering.

use serde_json::{Value, json};
use std::hint::black_box;
use std::time::{Duration, Instant};

const SAMPLES: usize = 31; // timed samples per case
const WARMUP: usize = 2; // untimed repetitions before sampling
const SAMPLE_TARGET: Duration = Duration::from_millis(5); // iterations calibrated to this
const MIN_ITERATIONS: u64 = 3; // floor so each sample averages at least a few calls
const MAX_ITERATIONS: u64 = 20_000; // cap so a sub-microsecond case cannot spin forever

/// One benchmark case with sample statistics, all times in milliseconds per iteration.
pub(crate) struct CaseResult {
    name: &'static str,
    fixture: &'static str,
    iterations: u64,
    samples_ms: Vec<f64>,
    median_ms: f64,
    min_ms: f64,
    max_ms: f64,
    stddev_ms: f64,
}

/// Runs one case: calibrate iterations, warm up, collect `SAMPLES` timed samples.
pub(crate) fn measure(
    name: &'static str,
    fixture: &'static str,
    mut op: impl FnMut() -> Result<u64, String>,
) -> Result<CaseResult, String> {
    let iterations = calibrate_iterations(&mut op)?;
    for _ in 0..WARMUP {
        black_box(op()?);
    }

    let mut samples_ms = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let mut checksum = 0_u64;
        let start = Instant::now();
        for _ in 0..iterations {
            checksum = checksum.wrapping_add(op()?);
        }
        let elapsed = start.elapsed();
        black_box(checksum);
        samples_ms.push(elapsed.as_secs_f64() * 1000.0 / iterations as f64);
    }

    let median_ms = median(&samples_ms);
    Ok(CaseResult {
        name,
        fixture,
        iterations,
        min_ms: min(&samples_ms),
        max_ms: max(&samples_ms),
        stddev_ms: stddev(&samples_ms, mean(&samples_ms)),
        samples_ms,
        median_ms,
    })
}

/// Chooses an iteration count that lands a sample near [`SAMPLE_TARGET`].
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn calibrate_iterations(op: &mut impl FnMut() -> Result<u64, String>) -> Result<u64, String> {
    let mut probe_iterations = 1_u64;
    let mut probe_elapsed = {
        let start = Instant::now();
        black_box(op()?);
        start.elapsed()
    };
    if probe_elapsed < Duration::from_micros(500) {
        probe_iterations = 10;
        let start = Instant::now();
        for _ in 0..probe_iterations {
            black_box(op()?);
        }
        probe_elapsed = start.elapsed();
    }

    let per_iteration = probe_elapsed.as_secs_f64() / probe_iterations as f64;
    if !per_iteration.is_finite() || per_iteration <= 0.0 {
        return Ok(1);
    }
    let wanted = (SAMPLE_TARGET.as_secs_f64() / per_iteration).ceil();
    let bounded = wanted.clamp(MIN_ITERATIONS as f64, MAX_ITERATIONS as f64);
    Ok(bounded as u64)
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 0 {
        f64::midpoint(sorted[mid - 1], sorted[mid])
    } else {
        sorted[mid]
    }
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

fn min(values: &[f64]) -> f64 {
    values.iter().copied().fold(f64::INFINITY, f64::min)
}

fn max(values: &[f64]) -> f64 {
    values.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

/// Sample standard deviation (`n - 1` denominator); zero for fewer than two samples.
fn stddev(values: &[f64], average: f64) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let sum: f64 = values.iter().map(|value| (value - average).powi(2)).sum();
    (sum / (values.len() - 1) as f64).sqrt()
}

fn round_ms(value: f64) -> f64 {
    if value.is_finite() {
        (value * 1_000_000.0).round() / 1_000_000.0
    } else {
        0.0
    }
}

pub(crate) fn render_json(cases: &[CaseResult]) -> Result<String, String> {
    let case_values: Vec<Value> = cases.iter().map(case_json).collect();
    let document = json!({
        "schema": 1,
        "note": "Timings are machine-dependent and this bench asserts no absolute latency \
                 threshold. Each case reports per-iteration milliseconds over 31 timed samples \
                 after 2 warm-up passes; iterations are auto-calibrated to a ~5 ms sample target \
                 (at least 3 per sample). Compare runs with scripts/bench/gate.mjs: it flags a \
                 case for review only when the current median exceeds the baseline median by more \
                 than k combined standard deviations (k = 3). diff_hunk_apply measures the \
                 production openagent_runtime::review API (parse_git_diff + \
                 FileChange::apply_hunks); see docs/development/benchmarks.md.",
        "machine": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "logical_cpus": std::thread::available_parallelism()
                .map_or(0, std::num::NonZeroUsize::get),
            "profile": "cargo bench (release profile, no debug assertions)",
        },
        "cases": case_values,
    });
    serde_json::to_string_pretty(&document).map_err(|err| format!("serialize baseline: {err}"))
}

fn case_json(case: &CaseResult) -> Value {
    json!({
        "name": case.name,
        "fixture": case.fixture,
        "iterations": case.iterations,
        "warmup_iterations": WARMUP,
        "samples": case.samples_ms.len(),
        "samples_ms": case.samples_ms.iter().copied().map(round_ms).collect::<Vec<f64>>(),
        "median_ms": round_ms(case.median_ms),
        "min_ms": round_ms(case.min_ms),
        "max_ms": round_ms(case.max_ms),
        "stddev_ms": round_ms(case.stddev_ms),
    })
}
