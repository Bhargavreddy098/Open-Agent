# Native performance capture harness

Feature 008 requires a real native `p95` for input-to-presented-frame latency before production
UI edits (`T004`/`T005`), and the same measurement repeated on the release candidate (`T028`).
The gate is:

```
candidate p95 <= min(100 ms, baseline p95 x 1.10)
```

This folder holds the auditable capture path. It uses **temporary elevation for the profiling
operations only**. It never edits Windows security policy, never permanently grants
`SeSystemProfilePrivilege`, and restores the host to "no trace recording" on every exit path.

## Files

| File | Role |
|---|---|
| `scenario.json` | Deterministic workload: 1280x720 CSS viewport, 1,000 deltas at 16 ms, 100 characters at 160 ms cadence |
| `capture-native-baseline.ps1` | Orchestrator: verifies privilege, builds, sizes the window, records, injects input, dumps the trace, invokes the analyzer, cleans up |
| `analyze-present-trace.mjs` | Correlates inputs to the first presented frame, computes p50/p95/max, validates integrity |
| `../fixtures/perf-baseline-sidecar.ts` | Deterministic loopback sidecar (providers, models, SSE stream, integrity journal) |

## Required dependencies

| Dependency | Why | Check |
|---|---|---|
| Windows 10/11 x64 | WPR + WebView2 | — |
| **Elevated** PowerShell 5.1+ | `wpr` needs `SeSystemProfilePrivilege` | covered by step 1 |
| `wpr.exe` | ETW recording | `Get-Command wpr.exe` |
| `tracerpt.exe` | ETL -> CSV | `C:\Windows\System32\tracerpt.exe` |
| `bun` on `PATH` | Fixture sidecar + analyzer | `bun --version` |
| Rust toolchain | `tauri build` | only when `-SkipBuild` is omitted |
| Display at **100% scaling** | Client area must be exactly 1280x720 CSS px | `ms-settings:display` |

No PresentMon, WebDriver or `tauri-driver` is required. Presentation timing comes from the
Windows GPU/DWM ETW providers, not from in-app timing.

## Exact commands

**1. Open an Administrator PowerShell.**

```powershell
Start-Process powershell -Verb RunAs
```

**2. From the repository root, in that elevated window:**

```powershell
Set-Location 'C:\Users\bharg\OneDrive\Desktop\openagent'
.\apps\desktop\test\perf\capture-native-baseline.ps1 -Phase baseline
```

For the release candidate later, with an already-built binary:

```powershell
.\apps\desktop\test\perf\capture-native-baseline.ps1 -Phase candidate -SkipBuild
```

Useful switches: `-SkipBuild`, `-KeepAppRunning`, `-OutDir <path>`, `-TypedCharacters`, `-CadenceMs`.

## Privilege verification

The script refuses to proceed unless it can prove the profiler works, rather than trusting the
token:

1. `whoami /priv` is scanned for `SeSystemProfilePrivilege` and reported.
2. `wpr -start GPU` is attempted. Failure — including `0xc5585011` — aborts with exit code `3`
   and a diagnosis.
3. `wpr -cancel` confirms the probe trace is closed.

This is why the non-elevated session recorded in `baseline.md` cannot run the capture: `wpr
-start GPU` fails with `0xc5585011` before any measurement begins.

## Capture procedure

1. **Prerequisites** — the script verifies `scenario.json`, the fixture, the analyzer, `bun`,
   `tracerpt` and the release executable.
2. **Build** — `bun run build` then `bunx --no-install tauri build --no-bundle` on the
   unmodified revision. Omit with `-SkipBuild`.
3. **Environment record** — host, OS build, CPU, GPU, DPI scale, QPC frequency, bun version,
   WPR version, WebView2 version, and the executable's SHA-256 are written to
   `environment.json`.
4. **Launch** — the app starts with `OPENAGENT_SIDECAR_ENTRY` pointed at the fixture,
   a fresh random `OPENAGENT_SIDECAR_TOKEN`, and `OPENAGENT_PERF_LOG` capturing the stream
   journal.
5. **Viewport** — the process becomes per-monitor DPI aware, `AdjustWindowRectExForDpi`
   converts the 1280x720 CSS target into an exact outer size, `SetWindowPos` applies it, and
   `GetClientRect` is asserted against the target within 1 px. A mismatch aborts with exit code
   `8`; the capture is never taken at the wrong size. Both physical client size and outer size
   are written to `window.json`.
6. **Record** — `wpr -start GPU -start CPU -filemode -filemax 2048`.
7. **Workload** — a prompt is typed and submitted, then 100 characters are injected through
   `SendInput` with `KEYEVENTF_UNICODE` at 160 ms cadence, each with a QPC timestamp.
8. **Terminal event** — the script waits until the fixture journal records `stream-complete` or
   `stream-cancelled`.
9. **Dump** — `wpr -stop <etl>` then `tracerpt <etl> -of CSV -o trace.csv`.
10. **Analyze** — `analyze-present-trace.mjs`.

## Native input-to-presented-frame capture

For each injected character the analyzer takes the input timestamp and binary-searches the
sorted present/flip events for the **first presented frame at or after** it. Latency is that
difference. Two input sources are supported and recorded in `result.json`:

- `etw-win32k` — kernel input events from the trace (preferred).
- `harness-injection` — the QPC stamp taken immediately before `SendInput`. This is
  conservative: it precedes OS processing, so the measured latency can only be an overestimate.

Clock correlation is explicit. `clock-anchor.json` records the QPC value, QPC frequency and the
UTC wall clock at the same instant, so ETL timestamps and injection timestamps share one clock:

```
wallTicks = wallClockUtcTicksAtAnchor + ((qpc - qpcTicksAtAnchor) * 10000000 / qpcFrequencyHz)
```

**Rejected inputs.** DOM mutation timestamps, React render callbacks, `requestAnimationFrame`
timestamps, `dispatchEvent` completion and screenshot diffs are never treated as presentation
proof. If the trace yields no present events, the analyzer exits non-zero and the run is
**UNVALIDATED** — it will not print a `p95`.

## Raw output paths

Everything lands in `apps/desktop/test/perf/artifacts/<phase>-<UTC stamp>/`:

| File | Contents |
|---|---|
| `capture.etl` | Raw ETW trace (archive this) |
| `trace.csv` | `tracerpt` CSV dump |
| `input-events.jsonl` | Per-character QPC + wall ticks, send result |
| `fixture-events.jsonl` | Stream start / complete / cancelled journal |
| `clock-anchor.json` | QPC <-> UTC correlation |
| `environment.json` | Host, OS, GPU, DPI, WebView2, exe SHA-256 |
| `window.json` | Physical client and outer bounds |
| `result.json` | Percentiles, gate ceiling, integrity, evidence counts |

## p95 calculation and validation

- Latencies are sorted ascending; percentiles use **nearest-rank**
  (`rank = ceil(p/100 * n)`, 1-based).
- `p50`, `p95`, `max` and `min` are reported, plus `sampleCount`.
- The ceiling is `min(100, p95 * 1.1)`; on a baseline run that value is the target a candidate
  must meet.
- A run is **VALIDATED** only when present events exist and at least 90% of inputs resolve to a
  presented frame. Otherwise `verdict: "UNVALIDATED"` and a non-zero exit.
- Integrity assertions, reported but not auto-failed: typed order preserved for all inputs,
  stream reached `finish`, no cancellation, and no present-to-present gap above 250 ms during
  the input window (`freezeCount`).

Record `p50`, `p95`, `max`, the ceiling, and the artifact directory in
`specs/008-desktop-brand-foundation/baseline.md`.

## Trace cleanup

The script cleans up on every exit path:

1. If a trace is still active, `wpr -cancel`.
2. `wpr -status` must report `not recording`, otherwise exit code `13`.
3. The app is closed via `CloseMainWindow`, escalating to `Kill` after 800 ms, unless
   `-KeepAppRunning`.
4. `OPENAGENT_SIDECAR_ENTRY`, `OPENAGENT_SIDECAR_TOKEN` and `OPENAGENT_PERF_LOG` are removed.

Manual recovery if a run is interrupted:

```powershell
wpr -status
wpr -cancel
Get-Process openagent-desktop -ErrorAction SilentlyContinue | Stop-Process
```

## Known precondition

The composer is enabled only when a connected provider and a model target are resolved. The
fixture advertises one connected provider (`fixture`) with one model (`fixture-stream-1k`). If
the app does not auto-select it, select the fixture model once in the composer picker before
running the capture; the script will otherwise inject text into a disabled composer and the
analyzer will report an unvalidated run rather than a passing one.
