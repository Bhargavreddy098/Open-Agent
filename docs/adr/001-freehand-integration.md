# ADR 001: Freehand as the Agent-mode harness

- Status: accepted (2026-12-13)
- Context: OpenAgent Agent mode runs its own model/tool loop in `apps/sidecar/src/agent-runtime.ts`. Microsoft Freehand already implements that loop plus editable context, compaction, retries and session runtime in Python. Re-implementing those in TypeScript would duplicate a maintained upstream runtime.
- Decision: embed Freehand as the Agent-mode harness behind ACP, keeping OpenAgent as lifecycle, permission, sandbox and UI owner and Bifrost as inference authority.

## Decisions

1. **Pinned upstream source.** Freehand lives at `third_party/freehand` as a git submodule pinned to one reviewed commit (`67a968330f376e5b3791e2778caf27cd908c5781`, to be confirmed against the remote). MIT license and third-party notices are preserved. Upgrades are pin bumps re-validated against the local patch series. No second ad-hoc installation exists; development uses the same submodule in WSL with locked dependencies.
2. **ACP over stdio is the integration boundary.** The sidecar supervises a `freehand acp` worker (newline-delimited JSON-RPC), the same way the Tauri supervisor owns the sidecar process. OpenAgent run IDs map durably to Freehand session IDs; a new session is never created per prompt.
3. **One agent loop.** OpenAgent run management calls the Freehand loop; Freehand calls the model. `AgentRunManager` keeps run IDs, limits, SSE, persistence and cancellation, and only its execution section is replaceable behind an engine boundary. No agent loop exists inside the inference bridge or the AI SDK.
4. **Inference bridge owns credentials.** A sidecar-owned loopback HTTP server accepts a per-worker ephemeral token, pins `connectionId` and model server-side, and forwards OpenAI Chat Completions to Bifrost with the connection's scoped virtual key. Freehand never sees upstream API keys, Bifrost virtual keys or the management password. Arbitrary endpoint or model overrides are rejected and there is no fallback to a global key. Freehand's `openai-chat` provider is configured through its documented api-base, api-key indirection and explicit model selection, verified against the pinned `providers.py`.
5. **Bash tool bridge is fail-closed.** A small env-gated patch routes Freehand's shell tool to the sidecar, which validates arguments, applies approvals, and executes through `SandboxManager.executeInRun`. Missing bridge configuration, failed authentication, invalid permission or unavailable sandbox returns an error to the model; it never falls back to Freehand's native `subprocess.Popen`. A `pre_bash` hook is not a sandbox.
6. **Writable isolated working copy.** The authorized workspace is snapshotted read-only as today. A host-owned writable copy of that snapshot is what the sandbox mounts read-write and what the Freehand session works in. Applying changes back to the real workspace happens only after diff inspection plus approval. Existing sandbox controls (`--network none`, read-only rootfs, dropped capabilities, seccomp, non-root user, resource limits) are preserved.
7. **Context synchronization, not exposure.** Model-controlled commands see only the authorized editable transcript and required artifacts, never `FREEHAND_HOME` (which holds credentials, configuration, journals, runtime metadata and policy). Freehand validates transcript edits (`load_transcript_if_edited`, `repair_tool_pairs`); the user-visible conversation in SQLite is never model-editable.

## Trust boundaries

| Domain | Holds credentials? | Filesystem view | Network |
| --- | --- | --- | --- |
| Freehand worker | Ephemeral bridge token only | Staging dir, transcript, artifacts | Inference bridge and tool bridge only |
| Inference bridge | Scoped virtual key (vault-resolved, in memory) | None | Bifrost |
| Tool bridge | Sidecar bearer token | Sandbox staging | Docker daemon (local socket as today) |
| Sandbox container | None | Writable working copy + bounded tmpfs | None |

Authentication and model pinning alone are not sufficient separation; each domain has its own credential, filesystem view and reachability, and WSL networking is verified before the bridge is exposed.

## Consequences

- Windows production packaging stays an open deployment requirement. A bundled Linux worker does not by itself remove WSL2 or virtualization prerequisites; options are investigated with evidence before being promised.
- ACP exposes a subset of Freehand. Each missing feature (model switching, usage events, approvals, and others) becomes a reviewed, version-guarded patch, tracked in the feature-parity matrix (`docs/freehand/feature-parity.md`).
- Regression tests for Chat mode, the Bifrost gateway, the sandbox and the desktop UI remain authoritative and are never disabled to make the Freehand integration pass.
