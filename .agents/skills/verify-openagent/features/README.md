# OpenAgent Verification Map

Maintained index for verifying OpenAgent end to end using deterministic offline fixtures, isolated loopback sidecar runs, and workspace compiler/lint/Rust gates.

## Baseline Preconditions

- Install workspace dependencies once at repo root (`bun install`).
- Run `packages/ai` and `apps/sidecar` tests directly or via `--cwd`.
- Run `apps/desktop` tests strictly with `--cwd apps/desktop` so `apps/desktop/bunfig.toml` preloads `./test/setup.ts`.
- Set `OPENAGENT_DATA_DIR` to a disposable temporary folder and generate a fresh `OPENAGENT_SIDECAR_TOKEN` for every manual/scripted sidecar run.
- Never require live upstream API keys; direct provider HTTP calls target deterministic local `Bun.serve` / mock `fetch` fixtures.
- Never drive a user-owned sidecar or Vite dev server; spawn dedicated isolated instances per verification run.

## Driving Conventions

- Prefer documented workspace scripts (`bun run typecheck`, `bun run lint`, `bun run --cwd <pkg> test`, `bun run --cwd apps/desktop build`) and `.agents/skills/verify-openagent/scripts/verify-sidecar.ts`.
- Interact with UI components via accessible ARIA roles, labels, and button text rather than fragile CSS selectors.
- Verify observable side effects (e.g., `providers.json` secret exclusion, post-cancel upstream connection teardown, `git diff` boundary checks) alongside HTTP status codes and UI text.
- Preserve proof artifacts (`sidecar-smoke-proof.json`, screenshots, command summaries) in an external directory such as `$env:TEMP\openagent-verify-proof`; clean up only spawned processes and temp `OPENAGENT_DATA_DIR` folders.

## Proof and Skip Reporting

- Report exact command lines executed, pass/fail/skip counts, and proof artifact paths.
- State explicit scope limits when a Tauri binary is not launched (e.g., browser preview runs `isPreview === true`; Rust IPC/vault is proved separately via `cargo test`).
- If an external prerequisite (`cargo` or browser binary) is unavailable on a host, report the exact unmet precondition rather than claiming completion.

## Feature Entry Contract

Each feature file in this directory documents one verification domain with four sections:

1. `Sub-features` — short IDs and expected behaviors.
2. `How to get to it (user POV)` — user/caller entry points.
3. `Driving it with <harness>` — preconditions + exact commands + observable proof.
4. `Gotchas` — pitfalls, timing sensitivities, or scope exclusions.

## Features

- [SDK Protocol, Streaming & Loop](./sdk-protocol-loop.md) covers `@openagent/ai` compilation, wire normalization (`HTTP 415`), `TestLLM`/`TestAI` multi-turn streaming/tool loop, error mapping, and declaration purity.
- [Sidecar Lifecycle & Zero-Trust Auth](./sidecar-lifecycle-auth.md) covers `apps/sidecar` boot handshake, Bearer + Origin enforcement, `/health` doctor, and clean shutdown.
- [Provider Config, Auth & Model Discovery](./provider-config-discovery.md) covers plugin registration, API key storage without plaintext disk leakage, model discovery, OAuth/Device cancellation, and disconnect cleanup.
- [Chat Streaming, Cancellation & Error Recovery](./chat-streaming-cancellation.md) covers `POST /v1/chat/stream` SSE deltas, `baseURL` override rejection, mid-stream abort, and structured `error` / `STREAM_INTERRUPTED` handling.
- [Agent Runs & Tool Loop](./agent-runs.md) covers `POST /v1/agent/run` multi-turn observe–reason–act SSE streaming, host tool validation, limits, `POST /v1/agent/runs/:runId/cancel`, and Desktop agent execution UI.
- [Desktop Workbench & Tauri Shell](./desktop-workbench-preview.md) covers React + Astryx layout invariants, offline streaming/provider UI suites, Vite production build, live browser preview, and Rust `cargo` gates.

## Planned Extensions (Agent Harness Roadmap)

Add these feature files here when implemented cleanly per architecture:

- `sandbox-execution.md` *(planned)* — workspace-confined `shell` execution, sanitized child env, and model timeout clamping.
- `context-management.md` *(planned)* — validated `$OPENAGENT_CONTEXT` turn-ledger editing and `MediaPart` visual re-injection.
- `resource-accounting.md` *(planned)* — per-turn `turn-meter` token, cache, cost, and elapsed timing accounting.
