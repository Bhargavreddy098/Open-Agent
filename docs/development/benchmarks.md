# Benchmark baselines and regression gate

This page documents the Phase 0.4 performance baseline harness:

- [`crates/openagent-runtime/benches/baseline.rs`](../../crates/openagent-runtime/benches/baseline.rs): deterministic, dependency-free benchmark binary target (`harness = false`).
- [`scripts/bench/gate.mjs`](../../scripts/bench/gate.mjs): zero-dependency Node >= 18 variance gate.
- [`scripts/bench/baseline-recorded.json`](../../scripts/bench/baseline-recorded.json): the recorded baseline committed to the repository.
- [`scripts/cua-smoke.ps1`](../../scripts/cua-smoke.ps1): optional `cua-driver` desktop smoke script.

The harness measures hot runtime paths and exposes sample statistics; it does not assert absolute latency thresholds. Regression detection is relative to the recorded baseline and to measured run-to-run variance.

## Benchmark cases and fixtures

Fixtures are built once per run before timing starts from fixed constants and a fixed-seed 64-bit LCG (`Lcg`). No fixture uses wall-clock time, OS randomness, or network access. Timing uses `std::time::Instant` only.

| Case | What is timed | Fixture |
| --- | --- | --- |
| `transcript_parse_validate` | Parses the provider-native 1,000-message transcript JSON and runs `validate_transcript`, then parses the typed `ChatMessage` JSON for the store path | 1,000-message conversation: 1 system message + 199 five-message cycles (user, assistant, user, assistant with tool call, tool) + 4 tail messages; typed fixture has the same message count |
| `token_estimate` | Sums `estimate_tokens` over every message body of the typed fixture | 1,000 typed `ChatMessage` values |
| `compaction_summary` | Runs `compact_transcript(&value, 200)` and `compact_messages(&session_id, &messages, 200)` | Same 1,000-message fixture, keeping the most recent 200 messages |
| `sse_parse` | Feeds each line of an OpenAI-compatible SSE stream through `parse_openai_sse_data` | 600 content-delta chunks, periodic keep-alive comments, 2 tool-call deltas, a finish chunk, a usage chunk, and `[DONE]` |
| `store_transaction` | `LocalStore::open` + replace data + atomic `save()` + reopen, summed over sessions and messages | 20 sessions x 25 messages (500 messages) in `PersistedData`, written to an OS temp directory that is removed on drop |
| `diff_hunk_apply` | Parses a unified diff and applies its hunks with a bench-local reference implementation (`parse_patch`, `parse_hunk_old_start`, `apply_hunks`) | 400-line source file with 12 hunks (each hunk removes 1 line and adds 2) |

### Coverage gap: `diff_hunk_apply`

The workspace has no public production hunk-apply or unified-diff parser API yet: `parse_diff_git_path` in `crates/openagent-runtime/src/context.rs` is private, and `openagent_runtime::git::read_git_diff` only obtains a diff from git (Phase 7 deliverable). `diff_hunk_apply` therefore measures a bench-local reference implementation and records that caveat in the JSON fixture text and `note`. Re-point the case at the production API when Phase 7 lands.

### Measurement method

- Iterations per sample are auto-calibrated so one timed sample lands near a 5 ms target (at least 3 iterations per sample, capped at 20,000). This keeps total runtime well under a minute even for fast cases.
- Each case runs 2 untimed warm-up passes, then 31 timed samples. Every sample reports elapsed time divided by its iteration count, in milliseconds per iteration.
- Statistics per case: `samples_ms`, `median_ms`, `min_ms`, `max_ms`, `stddev_ms` (sample standard deviation, `n - 1`), `iterations`, `warmup_iterations`, and `samples`.
- JSON schema: `{"schema": 1, "note": ..., "machine": {...}, "cases": [...]}`. `note` states that timings are machine-dependent and that the bench asserts no absolute threshold. Output contains no timestamps so consecutive runs are byte-stable apart from measurement noise.
- The JSON document is printed to stdout once and written to `<workspace>/target/bench/baseline.json` regardless of working directory. Set `OPENAGENT_BENCH_OUT` to override the output path.
- Errors are reported to stderr with a non-zero exit code; the harness contains no `unsafe`, `unwrap`, `expect`, or `panic!`.

## Running the benchmark and gate

Run from the repository root:

```powershell
# 1. Run the bench (release profile; writes target/bench/baseline.json and prints the JSON)
cargo bench -j 1 -p openagent-runtime --bench baseline

# 2. Compare the current run against the recorded baseline
node scripts/bench/gate.mjs
```

Gate options:

```text
node scripts/bench/gate.mjs [--current <json>] [--baseline <json>] [--record]
```

- `--current` defaults to `target/bench/baseline.json`.
- `--baseline` defaults to `scripts/bench/baseline-recorded.json`.
- `--record` validates the current JSON and copies it verbatim to the baseline file (`scripts/bench/baseline-recorded.json` by default).

Exit codes: `0` when no case is flagged (or after a successful `--record`), `1` when at least one case is flagged `REVIEW`, `2` on usage or input errors (missing file, invalid JSON, wrong schema, duplicate case name, or a case set that differs from the baseline). Output prints a per-case table with baseline median, current median, delta in ms and percent, combined sigma, sigma multiple, and `PASS`/`REVIEW` verdict.

## Gate rule and why there is no fixed latency target

For each case:

```text
delta_ms       = current.median_ms - baseline.median_ms
combined_sigma = sqrt(baseline.stddev_ms^2 + current.stddev_ms^2)
REVIEW when delta_ms > 3 * combined_sigma
```

`k = 3` is a one-sided variance multiple, not a latency budget. The gate only flags a slowdown that is large relative to the noise actually observed in both runs.

Zero-variance guard: when both standard deviations are `0` (so `combined_sigma == 0`), any positive `delta_ms` is flagged `REVIEW`; a zero or negative delta passes. Without this guard a perfectly stable baseline would divide by zero or silently pass arbitrary slowdowns.

No fixed millisecond or percentage threshold is used because:

- Absolute timings depend on CPU model, core count, power state, background load, and OS scheduling; a number chosen on one workstation would either fail on slower machines or miss real regressions on faster ones.
- A fixed percentage threshold treats noisy and quiet cases identically: it would flag normal jitter on fast sub-microsecond cases while letting large absolute regressions on noisy multi-millisecond cases pass.
- Comparing against the baseline's own spread makes the gate self-calibrating; when hardware or runtime load changes, the right action is to re-record on the new reference environment rather than tune a threshold.

The gate is advisory evidence, not a correctness test: when it reports `REVIEW`, re-run the bench on a quiet machine, inspect the flagged case, and only then decide whether to fix the regression or record a new baseline.

## Re-recording the baseline

Record a new [`scripts/bench/baseline-recorded.json`](../../scripts/bench/baseline-recorded.json) when:

- the benchmark cases or fixtures intentionally change (the gate reports a case-set mismatch until you do);
- the reference hardware, OS, or toolchain changes materially;
- a deliberate performance change lands and you want the new numbers to become the reference.

Procedure:

1. Close heavy background builds, editors, and test runs so the machine is as quiet as practical.
2. Run `cargo bench -j 1 -p openagent-runtime --bench baseline`.
3. Optionally run it a second time and confirm the medians are reasonably close before accepting the numbers.
4. Run `node scripts/bench/gate.mjs --record`.
5. Commit the updated baseline together with the change that motivated it, and update the summary table below.

Do not re-record just to silence an unexplained `REVIEW` verdict; investigate the flagged case first.

## Current recorded baseline

Recorded from `target/bench/baseline.json` with `node scripts/bench/gate.mjs --record` on the machine recorded in the JSON's `machine` field (Windows, x86_64, 8 logical CPUs; release profile `cargo bench`, no debug assertions). Timings are machine-dependent; treat these numbers as a relative reference for this hardware only.

| Case | Median (ms/iter) | Stddev (ms) | Iterations/sample |
| --- | ---: | ---: | ---: |
| `transcript_parse_validate` | 6.2687 | 1.6006 | 3 |
| `token_estimate` | 0.0354 | 0.0058 | 133 |
| `compaction_summary` | 26.4290 | 7.2715 | 3 |
| `sse_parse` | 1.3242 | 0.3984 | 4 |
| `store_transaction` | 17.7692 | 1.7239 | 3 |
| `diff_hunk_apply` | 0.0656 | 0.0173 | 75 |

Each case records 31 timed samples after 2 warm-up passes. `diff_hunk_apply` is the bench-local reference implementation described above, not production code.

## Desktop smoke test (`cua-driver`)

[`scripts/cua-smoke.ps1`](../../scripts/cua-smoke.ps1) launches the built desktop executable, waits for its main top-level window through `cua-driver`, captures one window screenshot into `-OutDir`, verifies the screenshot file exists and is non-empty, prints a `PASS` summary with the window title and screenshot path, and always terminates the launched process tree in `finally`. It does not OCR or assert on pixel content.

```powershell
# Build the desktop binary and smoke it
powershell -ExecutionPolicy Bypass -File scripts/cua-smoke.ps1 -Build

# Smoke an already-built binary
powershell -ExecutionPolicy Bypass -File scripts/cua-smoke.ps1 -ExePath target/debug/openagent.exe
```

| Parameter | Default | Meaning |
| --- | --- | --- |
| `-ExePath` | `target/debug/openagent.exe` | Executable to launch (relative paths resolve from the repository root) |
| `-Build` | off | Run `cargo build -j 1 -p openagent-desktop` first |
| `-OutDir` | `target/smoke-shots` | Directory for captured PNG screenshots |
| `-TimeoutSec` | `60` | Seconds to wait for the main window |

Skip behavior: if `cua-driver` is not on `PATH`, the script prints an explicit `SKIP: cua-driver was not found ...` line and exits `0` without launching the app or claiming a pass. Any real failure (build error, missing executable, app exit before a window appears, no window within the timeout, `cua-driver` call error, or missing/empty screenshot) prints `FAIL` and exits `1`.

`cua-driver call` arguments are passed as JSON on stdin because Windows PowerShell 5.1 strips embedded double quotes from native command-line arguments.
