# Baseline Record: Phase 5.0 & Phases 1–4 Foundation Gates (`013`)

**Revision:** `6b918c12b6b3bb3c8d632959abc050f4d5140f0b4de64fd67dcab7c417dee2b1` (`HEAD` + `013-foundation-gates-and-freehand-baseline` deliverables)
**Branch:** `feature/freehand-integration`
**Captured At:** `2026-12-14T15:02:00+05:30`
**Feature Spec:** [specs/013-foundation-gates-and-freehand-baseline/spec.md](../../specs/013-foundation-gates-and-freehand-baseline/spec.md)


> [!NOTE]
> **Historical record (post-Phase 9).** Desktop paths referenced below (`apps/desktop/src`, `apps/desktop/src-tauri`, `bun run --cwd apps/desktop ...`, Astryx/WebView2 checks) were retired when the native GPUI Kit desktop (`apps/desktop/native`) became the only desktop. The backend (`packages/ai`, `apps/sidecar`) statements in this document remain a baseline snapshot. See `specs/README.md`.
>
> **Amended 2026-12-17.** OpenAgent is agent-only. The Chat flows named in this baseline were removed from the desktop and the remaining sidecar `/v1/chat/stream` pipeline was removed in 015C. Freehand is the target sole internal agent harness. Current status: [feature-parity.md](feature-parity.md) and [audit/](audit/README.md).

## 1. Gate Verification Results (`BaselineRecord.checks`)

| Gate ID | Command | Exit Code | Scope | Passed | Failed | Skipped | Status | Notes |
|---|---|---:|---|---:|---:|---:|---|---|
| `typecheck` | `bun run typecheck` | `0` | `packages/ai`, `apps/sidecar`, `apps/desktop`, `tsconfig.scripts.json` | 4 | 0 | 0 | `passed` | `strict: true`, zero `any` |
| `build:types` | `bun run build:types` | `0` | `packages/ai` declaration build | 1 | 0 | 0 | `passed` | Zero Effect leakage at root |
| `lint+arch` | `bun run lint` (`scripts/lint.ts && scripts/architecture/check.ts`) | `0` | 191 linted TS files + 194 architecture files / 981 edges | 194 | 0 | 1 (`apps/cli` optional) | `passed` | `0` fatal violations, `3` advisory intra-layer cycles, `durationMs < 2000` |
| `arch-tests` | `bun test scripts/architecture/architecture.test.ts` | `0` | Clean + negative boundary/cycle/ownership/contract/readiness fixtures | 10 | 0 | 0 | `passed` | `50` assertions |
| `ai-tests` | `bun run --cwd packages/ai test` | `0` | Offline unit, type, and integration suites across 25 files | 68 | 0 | 2 | `passed` | 2 live Bifrost integration tests skipped offline |
| `sidecar-tests` | `bun run --cwd apps/sidecar test` | `0` | Offline sidecar, lifecycle, sandbox, Bifrost, and route suites across 21 files | 130 | 0 | 2 | `passed` | 2 `*.live.test.ts` Bifrost tests skipped offline |
| `desktop-tests` | `bun run --cwd apps/desktop test` | `0` | React/Astryx presentation, agent-run, streaming, provider, perf, and layout suites across 8 files | 38 | 0 | 0 | `passed` | `470` assertions; isolated `workbench-layout.test.tsx` `8/8` and reverse-order `35/35` |
| `desktop-build` | `bun run --cwd apps/desktop build` | `0` | Vite production client bundle (`apps/desktop/dist`) | 1 | 0 | 0 | `passed` | 2,993 modules bundled |
| `astryx-doctor` | `apps/desktop/node_modules/.bin/astryx.exe doctor --built apps/desktop/dist` | `0` | Built Astryx bundle & CSS verification | 4 | 0 | 0 | `passed` | `0` warnings, `0` failures |
| `rust-fmt` | `cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check` | `0` | `apps/desktop/src-tauri` formatting | 1 | 0 | 0 | `passed` | — |
| `rust-clippy` | `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings` | `0` | `apps/desktop/src-tauri` lints | 1 | 0 | 0 | `passed` | Zero warnings |
| `rust-tests` | `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml` | `0` | Unit + `lifecycle` (`8`) + `provider_vault_ipc` (`5`) | 14 | 0 | 0 | `passed` | `0` failures |
| `sidecar-smoke` | `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --out="$env:TEMP\openagent-verify-013"` | `0` | Spawned sidecar + mock Bifrost/vault (zero `BIFROST_VIRTUAL_KEY`), Chat SSE, cancel, `fixture_echo` + cancel, disconnect `403`/`409` | 1 | 0 | 0 | `passed` | `ok: true`; `sidecar-smoke-proof.json` written |
| `freehand-wsl2` | `wsl -d Ubuntu -- bash -lc 'bash .../verify-freehand-env.sh --run-acp-tests'` | `0` | Pin `67a968330f376e5b3791e2778caf27cd908c5781`, MIT/notices, `freehand 0.1.5`, `requirements.lock.txt` parity, credential-free `initialize`, `tests/test_acp.py` | 18 | 0 | 0 | `passed` | Negative `--lock-file` drift check also failed fast (`exitCode: 1`) |
| `native-acceptance` | Tauri `tauri dev` (`openagent-desktop.exe`) + mock Bifrost (`127.0.0.1:4010`) + `cua-driver` | `0` | Connect OpenAI -> Chat (`Fixture reply: café 🚀`, `18 tokens`) -> Restart app -> Verify persisted connection & Chat -> Disconnect -> `Escape`/sidebar collapse | 1 | 0 | 0 | `passed` | WebView2 DevTools console/network attachment & `200%` zoom not instrumented (see Open Blockers) |
| `native-etw-perf` | `apps/desktop/test/perf/capture-native-baseline.ps1 -Phase baseline -SkipBuild` | `2` | Native Windows ETW GPU/DWM input-to-presented-frame latency capture | 0 | 0 | 0 | `open-blocker` | Non-elevated session lacks `SeSystemProfilePrivilege` (`0xc5585011` / Administrator PowerShell required) |

## 2. Preserved Regression Gates (`BaselineRecord.regressionGates`)

All required Chat and legacy Agent regression suites executed with zero changes to production runtime files (`packages/ai/src/`, `apps/sidecar/src/`, `apps/desktop/src/`, `apps/desktop/src-tauri/src/`, `third_party/freehand/`):
- `apps/sidecar/test/sidecar.test.ts`: `5/5` passed
- `apps/sidecar/test/agent.test.ts`: `9/9` passed
- `apps/desktop/test/chat-session.test.tsx`: `4/4` passed
- `apps/desktop/test/chat-streaming.test.tsx`: `7/7` passed
- `apps/desktop/test/agent-run.test.tsx`: `6/6` passed

## 3. Open Environmental Blockers (`BaselineRecord.openBlockers`)

1. **Windows ETW Profiling Privilege (`0xc5585011` / Exit Code `2`):** `apps/desktop/test/perf/capture-native-baseline.ps1 -Phase baseline -SkipBuild` exited `2` (`"Not elevated. Run this script from an Administrator PowerShell."`), and `whoami /priv` confirmed `SeSystemProfilePrivilege` is absent in the non-elevated session. Offline `perf-analyzer.test.ts` (`2/2`) and `perf-baseline-sidecar.test.ts` (`1/1`) pass; live elevated `p95 <= 100 ms` ETW capture remains an open environmental gate.
2. **Offline Live-Bifrost Test Skips:** `2` tests in `packages/ai/test/integration/` and `2` tests in `apps/sidecar/test/bifrost-management*.live.test.ts` remain skipped when no live Bifrost Docker container is running; connection-scoped Bifrost flows are verified deterministically via `verify-sidecar.ts` and `apps/sidecar/test/bifrost-*.test.ts`.
3. **WebView2 DevTools Console/Network & `200%` DPI Instrumentation:** Live Tauri `openagent-desktop.exe` UIA/pointer/keyboard verification (`connect -> Chat -> restart -> Chat -> disconnect -> sidebar collapse`) succeeded with zero visible errors, `18 tokens` streamed, and OS vault persistence verified across restart; automated WebView2 DevTools console/network listener attachment and `200%` text scaling remain uninstrumented on this host.
4. **Linux Host `/proc/self/fd` & Container Qualification:** Deferred to Linux host verification per `007` sandbox qualification records.
