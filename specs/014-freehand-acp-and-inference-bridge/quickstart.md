# 014 validation guide

Run from the repository root in PowerShell. The baseline commands work against the existing integration. Feature suite commands are acceptance targets for the implementation phase. Missing tests or skipped runtime checks leave the gate open.

## Baseline

Use Windows, Bun with workspace dependencies installed, Rust, Ubuntu under NAT WSL2 and the [locked installation](../../integrations/freehand/README.md). Use an unprivileged distro user with its own verified venv, uv and private Linux data root. Do not use a personal Freehand profile or real credentials.

```powershell
git branch --show-current
git rev-parse HEAD
git submodule status third_party/freehand
bun --version
wsl.exe --list --verbose
wsl.exe -d Ubuntu --exec /usr/bin/id -u
wsl.exe -d Ubuntu --exec /usr/bin/bash integrations/freehand/scripts/verify-freehand-env.sh --run-acp-tests
```

Expect feature/freehand-integration, the [013 pin](../../docs/freehand/baseline-5.0.md), WSL version 2, nonzero uid, successful dependency verification, protocol 1 and version 0.1.5. Confirm NAT using the distro networking mode report. Mirrored networking cannot prove the NAT case.

## Automated suites

```powershell
bun test ./apps/sidecar/test/harness/freehand-process.test.ts
bun test ./apps/sidecar/test/harness/freehand-acp.test.ts
bun test ./apps/sidecar/test/harness/freehand-inference-bridge.test.ts
bun test ./apps/sidecar/test/agent.test.ts
```

- **P** — Repeat ten clean starts and stops. Force crash, startup timeout, lock contention, PID reuse and shutdown refusal. Check no surviving children or secret matches. See [worker](contracts/worker.md).
- **A** — Replay 1,000 updates across two sessions, split UTF-8 and reverse replies. Test exact limit and limit plus one, slow consumption, load replay before reply, cancellation and late responses. Compare queue peaks and terminal counts with [ACP](contracts/acp.md).
- **B** — Exercise all four fixture families with synthetic secrets, including a poisoned global fallback. Inspect mock request headers and body, inert tool and reasoning streams, usage-only frames, forbidden paths, malformed relay records, timeout, rotation and revocation. Race two direct dual-authenticated HTTP requests and two direct ledger reservations separately for each ceiling. Test missing USD prices and immutable snapshots. Compare with [bridge](contracts/bridge.md).
- Confirm existing agent behavior and disabled real tools. No suite may require external network credentials.

## Opt-in Windows and NAT WSL2 verification

These are required test names and selected pass counts for implementation. No execution is claimed. Use top-level test names exactly as shown. Each command selects one named test. Require one pass per command, zero failures and no selected skips. Missing prerequisites, zero matches or wrong counts leave the check open. Run the relevant lines within the flag scope for each slice. For final acceptance require all five passes.

| Suite | Expected passes | Assertions |
| --- | --- | --- |
| P | 1 | Ten lifecycle cycles plus contention, recovery and descendant checks, handshakeOnly, no relay or grant |
| A | 1 | Real create/load, prompt denied, no endpoint, grant or provider call |
| E | 3 | One complete chain and two independent negative scenarios below |

```powershell
$previous = $env:OPENAGENT_TEST_FREEHAND_WSL
try {
  $env:OPENAGENT_TEST_FREEHAND_WSL = "1"
  bun test ./apps/sidecar/test/harness/freehand-process.test.ts -t "^P WSL2 worker lifecycle$" --timeout 300000
  if ($LASTEXITCODE -ne 0) { throw "P failed" }
  bun test ./apps/sidecar/test/harness/freehand-acp.test.ts -t "^A WSL2 local session$" --timeout 120000
  if ($LASTEXITCODE -ne 0) { throw "A failed" }
  bun test ./apps/sidecar/test/harness/freehand-inference-bridge.test.ts -t "^NAT WSL2 real Freehand$" --timeout 120000
  if ($LASTEXITCODE -ne 0) { throw "E streaming failed" }
  bun test ./apps/sidecar/test/harness/freehand-inference-bridge.test.ts -t "^E pinned worker containment$" --timeout 120000
  if ($LASTEXITCODE -ne 0) { throw "E containment failed" }
  bun test ./apps/sidecar/test/harness/freehand-inference-bridge.test.ts -t "^E pinned worker failure bounds$" --timeout 120000
  if ($LASTEXITCODE -ne 0) { throw "E failure bounds failed" }
} finally {
  $env:OPENAGENT_TEST_FREEHAND_WSL = $previous
}
```

1. **Streaming** — Run a pinned worker with the supervised NAT relay and owned text mock only. Verify both loopback addresses and independent synthetic host and worker authentication, denied management access and grant invalidation. Pause the first stream until the first ACP update arrives. Complete two consecutive turns in order and reconcile usage. Reload while live, saturate both queues and interrupt the next turn. Require upstream disconnect within two seconds. Repeat on fresh runs for explicit cancel and AbortSignal. Exercise forced relay loss and verify restart cleanup, closed ports, child identities and redacted logs.
2. **Containment** — Execute the [worker guard probes](contracts/worker.md#startup-modes-and-containment). Require explicit denial and zero subprocess or alternate network activity.
3. **Failure bounds** — Use fresh worker runs for each [terminal and retryable scenario](contracts/bridge.md#admission-cancellation-and-terminal-failures). Check the first terminal denial closes admission, at most three retryable failures, the ten-second watchdog during backoff and bounded cleanup. Assert no subsequent mock traffic or pending timers.

## Per-slice gates and evidence

```powershell
bun run typecheck
bun run build:types
bun run lint
bun run --cwd packages/ai test
bun run --cwd apps/sidecar test
bun run --cwd apps/desktop test
Push-Location apps/desktop/src-tauri
try {
  cargo fmt --check
  cargo clippy -- -D warnings
  cargo test
} finally { Pop-Location }
```

Check each exit code. Record revision, dirty state, versions, NAT confirmation, command, executed and skipped counts, elapsed times, peak queue sizes, mock dispatch counts and cleanup result in [coverage](../../docs/architecture-coverage.md#014-freehand-acp-and-inference-bridge) and [parity](../../docs/freehand/feature-parity.md). Retain no raw headers, tokens, session contents or stderr. Reopen the Desktop gate if the [boundary assessment](plan.md) changes.
