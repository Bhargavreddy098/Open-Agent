# Agent Runs & Tool Loop

Verifies `POST /v1/agent/run` and `POST /v1/agent/runs/:runId/cancel` HTTP/SSE execution, host-owned tool validation (`fixture_echo`), canonical multi-turn message assembly, turn and duration limits, cooperative cancellation, disconnect cleanup, and Desktop UI rendering.

## Sub-features

- `agent-multi-turn-loop` drives iterative `client.stream()` turns in `apps/sidecar/src/agent-runtime.ts`, executing validated host tools sequentially and appending canonical `AssistantMessage` and `ToolMessage` entries between turns.
- `agent-tool-validation` rejects unknown tools, malformed JSON arguments (`@openagent/ai/invalid-tool-json` marker), and schema-invalid inputs in `apps/sidecar/src/agent-tools.ts` with `isError: true` without invoking `execute`, and clamps client `tools` allowlists against `AgentToolRegistry`.
- `agent-turn-vs-run-events` converts per-turn model `finish` frames into `turn-finish` events (never emitting `event: finish`) and emits exactly one terminal `run-finish` event (`completed`, `max_turns`, `timeout`, `cancelled`, or `error`).
- `agent-limits-and-cancellation` enforces host-clamped `maxTurns` and `maxDurationMs` deadlines, propagates `POST /v1/agent/runs/:runId/cancel` and SSE disconnect aborts to both active model streams and cooperative tools, and releases active run state in `finally`.
- `agent-desktop-ui` toggles between `Chat` and `Agent` mode via Astryx `SegmentedControl` in `ChatPanel`, renders `AgentRunMetadata` status and `ChatToolCalls` in `ChatView`, and invokes `POST /v1/agent/runs/:runId/cancel` on `Stop`, `Esc`, `New Chat`, restart, or unmount.

## How to get to it (user POV)

- Desktop users select **Agent** in the composer's **Execution mode** segmented control, send a prompt, watch turn status and tool calls update live, and press **Stop** or `Esc` to cancel.
- Programmatic callers `POST /v1/agent/run` with `Authorization: Bearer <TOKEN>`, `Content-Type: application/json`, and optional `maxTurns`, `maxDurationMs`, or `tools`, and cancel via `POST /v1/agent/runs/:runId/cancel`.

## Driving it with verify-sidecar, Sidecar Tests & Desktop Tests

Preconditions:

- `OPENAGENT_ENABLE_FIXTURE_TOOL=1` when testing `fixture_echo` against standalone `apps/sidecar/src/main.ts` (disabled by default in production).

- **Drive live multi-turn agent run, explicit cancellation, and disabled-without-flag check.** Run `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --out="$env:TEMP\openagent-verify-proof"`. Confirm `sidecar-smoke-proof.json` records:
  - `agentRunTurns === 2` with `agentRunTerminalStatus === "completed"` and `agentToolResultEchoed === "verify-agent"`;
  - `agentEventFinishCount === 0` and `agentRunFinishCount === 1`;
  - `agentCancelStatus === 200`, `agentCancelTerminalStatus === "cancelled"`, and `agentCancelIdempotent === true`;
  - `fixtureDisabledWithoutFlag.status === 400` and `fixtureDisabledWithoutFlag.code === "INVALID_REQUEST"`.
- **Keep mock upstream running for native Tauri UI verification.** Run `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --mode=mock-upstream --port=4010` and follow `SKILL.md` §7.4 to connect `OpenAI Compatible` (`http://127.0.0.1:4010/v1`) and verify Chat, `[AGENT_FIXTURE]`, and `[AGENT_SLOW_CANCEL]` (`delayMs: 4500`) in the native window.
- **Verify sidecar agent runtime unit & integration suite.** Run `bun run --cwd apps/sidecar test`. Confirm `test/agent.test.ts` passes all 9 tests covering sequential tool ordering, invalid/malformed/throwing tool calls, `maxTurns`/`maxDurationMs`, explicit cancel, SSE disconnect/stream cancel resource release, security rejections (`401`/`403`/`400`), and `OPENAGENT_ENABLE_FIXTURE_TOOL=1` gating.
- **Verify Desktop agent UI & transport suite.** Run `bun run --cwd apps/desktop test`. Confirm `test/agent-run.test.tsx` passes multi-turn streaming across `turn-finish`, `Stop`/`Esc`/`New Chat`/unmount cancellation, terminal status rendering, and unchanged default `Chat` mode.

## Gotchas

- `fixture_echo` is a deterministic test-only fixture tool and is only registered by `apps/sidecar/src/main.ts` when `OPENAGENT_ENABLE_FIXTURE_TOOL=1`; real shell execution, filesystem tools, compaction, and persistent runs are out of scope for Feature 006.
- Client `POST /v1/agent/run` payloads accept `tools` only as an array of host-registered tool name strings; raw tool schemas or functions are rejected with `400 INVALID_REQUEST`.
- `POST /v1/agent/run` emits `turn-finish` between model turns and `run-finish` once at run termination; callers must not wait for `event: finish` on agent streams.
