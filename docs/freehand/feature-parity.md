# Freehand feature parity

Every upstream Freehand capability OpenAgent integrates. Status starts as `planned`; a row becomes `delivered` only when its acceptance test passes. Update this matrix at the start of every phase.

> **Feature `013` Baseline Note (2026-12-14):** Pinned upstream `third_party/freehand` (`0.1.5`, commit `67a968330f376e5b3791e2778caf27cd908c5781`) WSL2 lock (`integrations/freehand/requirements.lock.txt`), wrapper-first policy (`integrations/freehand/POLICY.md`, `patch-series.json`), credential-free ACP `initialize` handshake, and `tests/test_acp.py` (`18/18`) are verified in [baseline-5.0.md](baseline-5.0.md). All runtime/bridge/sandbox/UI rows (`014`–`022`) remain `planned` until their owning features land.

> **Feature 014 (in-progress)** — Offline harness contracts pass (`freehand-process.test.ts` `7/7`, `freehand-acp.test.ts` `5/5`, `freehand-inference-bridge.test.ts` `6/6`, WSL2 `test_loopback_relay.py` `3/3`, `typecheck`/`lint`/`cargo`/`architecture.test.ts` green). [Worker, ACP and private inference verification](../../specs/014-freehand-acp-and-inference-bridge/verification.md) opt-in `OPENAGENT_TEST_FREEHAND_WSL=1` live NAT WSL2 checks (`P WSL2 worker lifecycle`, `A WSL2 local session`, `NAT WSL2 real Freehand`, `E pinned worker containment`, `E pinned worker failure bounds`) remain open because the host `Ubuntu` WSL2 distro runs only `uid=0` (`root`), and `contracts/worker.md` fails closed against running as `root`. Worker status and model UI remain outside 014.

Statuses: `planned`, `in-progress`, `delivered`, `unsupported` (documented reason), `replaced` (intentional OpenAgent alternative).

| Feature | Upstream source | OpenAgent adapter | Security requirement | UI requirement | Acceptance test | Status |
| --- | --- | --- | --- | --- | --- | --- |
| ACP protocol transport | `src/freehand/acp.py` | `harness/freehand/acp-client.ts` | Frame size limits; no credentials in frames | none | Contract tests on recorded frames + live handshake | in-progress (offline A 5/5 pass; opt-in WSL2 A blocked by uid=0) |
| Worker supervision | `freehand acp` process | `harness/freehand/process.ts` | Filtered env; no FREEHAND_HOME exposure to model | Runtime status | Fake-worker tests: handshake, timeout, crash, duplicate ownership | in-progress (offline P 7/7 pass; opt-in WSL2 P blocked by uid=0) |
| Agent execution loop | `runtime/agent.py` | `harness/freehand/adapter.ts` | One loop only; no nested execution | Streaming transcript | SSE sequence test via `/v1/agent/run` | planned |
| Minimal system prompt | `prompt.md` | adapter injection | Host enforces restrictions, not prompt text | none | Prompt snapshot test | planned |
| Model-managed context editing | `runtime/agent.py` (`save_transcript`, `load_transcript_if_edited`, `repair_tool_pairs`) | `harness/freehand/adapter.ts` | Only transcript exposed; host policy not editable | Context revision display | Edit-validate-restore tests | planned |
| Context compaction | `runtime/compaction.py` | adapter option | Off by default; archived pre-compaction context | Compaction events | Compaction and failure-restore tests | planned |
| Overflow recovery | `runtime/compaction.py` | adapter option | Cancelable; unrecoverable state reported | Error surface | Overflow tests | planned |
| Retry algorithms | `runtime/agent.py`, providers | reused as-is | Host limits aligned, not duplicated | Retry indicator | Rate-limit and stream-interrupt tests | planned |
| Inference protocol | `runtime/providers.py` (`openai-chat`) | `inference-bridge.ts` | Pinned connection+model; no key exposure | Model label | Bridge tests: SSE fragments, reasoning, usage, cancel, revoke | in-progress (offline B 6/6 + relay 3/3 pass; opt-in WSL2 E blocked by uid=0) |
| Bash tool | `runtime/agent.py` (`tool_bash`) | `tool-bridge.ts` | Fail-closed; sandbox only | Live output vs final result | Negative tests: no bridge, bad auth, no sandbox, unapproved write | planned |
| Token accounting | `Agent.account()`, `status_line()` | usage events | Unknown != zero | Context and cost meters | Meter tests | planned |
| Session runtime | `session.py` | `session-mapping.ts` + lifecycle SQLite | Durable run↔session mapping | Session sidebar | Resume/fork/isolation tests | planned |
| Snapshots, undo, rewind | `snapshots.py` | adapter + working copy | Never destroy unrelated user changes | Diff preview, conflict confirmation | Rewind conflict tests | planned |
| Skills | skill discovery | host discovery config | Trusted project skills only; no auto install scripts | Skills settings | Discovery and duplicate-name tests | planned |
| Custom user commands | `usercommands.py` | host registry | Validated paths | Command menu | Command tests | planned |
| MCP | `mcp.py`, `acp_mcp.py` | host registry | Session-scoped; no credential crossover; sandbox cannot be bypassed | MCP settings | Transport, crash-recovery, isolation tests | planned |
| Multimodal inputs | `inputs.py` | desktop attach flow | Workspace-scoped file access; size/type limits | Paste, drag-drop, @ references | Attachment and accounting tests | planned |
| Git operations | `gitflow.py` | approved host operations | No force push | Git panel | Status/stage/commit/branch/worktree tests | planned |
| Integrated terminal | `terminals.py` | desktop PTY | User vs agent execution distinguishable | Terminal drawer | PTY, resize, interrupt tests | planned |
| Workbench state | `workbench.py`, `workbench_state.py` | desktop panels | Workspace trust enforced | Files, changes, preview panels | Panel contract tests | planned |
| Hooks | `hooks.py` | host config | Hooks never replace sandbox | none | Hook tests | planned |
| Progress reminders | `runtime/progress.py` | adapter option | Off by default | none | Option test | planned |
| Call traces | `runtime/calltrace.py` | diagnostics export | Redacted; no secrets | Diagnostics | Trace redaction tests | planned |
| Suggestions | `suggestions.py` | optional UI | none | Follow-up chips | UI test | planned |
| Export | `export.py` | desktop export | Redact on export | Markdown/HTML export | Export snapshot tests | planned |
| Usage statistics | `stats.py` | usage dashboard | Unknown != zero | Dashboard | Stats tests | planned |
| Model metadata | `modelmetadata.py`, Bifrost catalog | `model-resolver.ts` | Bifrost is the catalog authority | Model picker | Resolution tests | planned |
| Electron/browser UI | `desktop/` | none | n/a | n/a | n/a | replaced |
| Standalone provider login | Freehand auth | OpenAgent provider management | Vault only | Provider settings | Existing provider tests | replaced |
| Freehand auth storage | Freehand config | OpenAgent vault | Never used for credentials | n/a | n/a | unsupported |
| Desktop updater | Freehand updater | Tauri distribution | n/a | n/a | n/a | replaced |
| Direct provider routing | Freehand providers | Bifrost only in Agent mode | No direct routing | n/a | Resolver rejection tests | unsupported |
| Windows native execution | n/a | n/a | Upstream supports Linux/macOS; WSL2 dev runtime | n/a | n/a | unsupported |
