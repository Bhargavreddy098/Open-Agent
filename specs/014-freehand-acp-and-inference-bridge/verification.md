# 014 compatibility and verification contract

These are required targets for implementation. Paths below are relative to the repository root.

**014R verification record (2026-12-17).** Offline: `apps/sidecar/test/harness/freehand-{process,acp,inference-bridge}.test.ts` = 18 pass, 5 opt-in live checks fail (see below). Pinned Freehand pytest cannot run on native Windows (upstream guard: `Freehand does not run natively on Windows yet (it requires POSIX bash)`) and no Linux venv exists. Live: `OPENAGENT_TEST_FREEHAND_WSL=1` runs P, A, NAT and E checks; all 5 fail with `WSL_E_DISTRO_NOT_FOUND` because the documented `Ubuntu` distro is absent. Only `kiri` exists; it is Alpine 3.24, runs as `uid=0`, has no Python and no `~/freehand-venv`. It does not qualify, and no OS distribution was installed or replaced. P-02 corrected (live model fixture now uses the served routing id, assertions unchanged); P-04 re-run passed (SSRF runtime 1/1, managed Bifrost acceptance 1/1 with 91 expects, ignored Rust `gateway_container` live test 1/1 on re-run after one transient Docker port-release failure). Status: offline gate green; live P/A/NAT/E gate remains OPEN and blocked on an owner runtime decision (P-03).

> **Amended 2026-12-17 (agent-only).** Test paths moved to `apps/sidecar/test/harness/`. The offline suites pass. All five opt-in WSL2 checks remain open because the documented Ubuntu distro is absent on this host (only `kiri` is present) and the earlier host ran WSL2 as root. "Unchanged default engine" means no production wiring in 014; 015A introduces the internal execution contract and 015B wires Freehand as the sole production harness after rollout gates. Active blockers and status: [audit/04](../../docs/freehand/audit/04-gap-analysis-and-risk-register.md).

## P · Worker supervision · FR-001–003 · SC-001, SC-003, SC-004

Under `apps/sidecar/src/harness/freehand/`, expose the feature through `index.ts`. Use `process.ts` and `process-contracts.ts` for supervision and validated FreehandWorkerConfig. Exercise in `apps/sidecar/test/harness/freehand-process.test.ts`.

- Resolve trusted absolute executables without runtime PATH discovery. Launch pinned `freehand acp` in-process through the verified `integrations/freehand/worker.py` wrapper with `shell: false`, `windowsHide: true` and dedicated stdin, stdout and stderr pipes. Verify ACL-protected FREEHAND_HOME and WSL owner permissions. Prepend `/usr/bin:/bin` in WSL2. Exclude all provider keys, BIFROST_* and DOCKER_* settings by allowlist.
- Verify bounded redacted stderr ring, clean stdout, immediate initialize with strict numeric protocolVersion 1 and agentInfo name freehand, version 0.1.5. Test spoofed path, lock contention, timeouts, crash, graceful exit, forced Windows `taskkill /T /F` plus verified WSL child cleanup and startup stale-lock sweep.

## A · Session transport · FR-004–006 · SC-002, SC-003

Use `acp-client.ts`, `acp-contracts.ts` and `acp-schemas.ts` in the same module. Exercise in `apps/sidecar/test/harness/freehand-acp.test.ts`.

- Validate newline-delimited UTF-8 JSON-RPC 2.0, MAX_FRAME_BYTES = 16 MiB. Split multibyte input at every byte in a small fixture, combine multiple lines, corrupt a middle frame, truncate at EOF and exceed bounds without a newline.
- Cover typed initialize, session/new, session/load, session/prompt, session/cancel notification and session/update variants agent_message_chunk, agent_thought_chunk, user_message_chunk, tool_call and tool_call_update. Check monotonic IDs, error replies, replay, cancellation via AbortSignal, timers, bounded notification backpressure and listener disposal.

## B · Private inference · FR-007–010 · SC-004–006

Use `inference-bridge.ts` and `integrations/freehand/loopback_relay.py`. Exercise in `apps/sidecar/test/harness/freehand-inference-bridge.test.ts`.

- Bind dedicated Bun.serve and WSL relay only to `127.0.0.1:0`. Supervise the relay over stdio pipes. The trusted host adapter supplies the Rust-issued X-OpenAgent-Session. Require that secret together with the scoped Grant bearer. Accept only POST `/chat/completions`. Deny management paths, endpoint overrides, redirects, malformed or mismatched grants and model substitutions before upstream access.
- Pin Freehand to `provider: "openai-chat"`. Compare ephemeral bearer tokens with timingSafeEqual, safely rejecting wrong lengths. Strip Authorization and caller routing headers. Resolve `ProviderConnectionService.resolveCredential(connectionId, model)` per request, inject x-bf-vk only in memory for Bifrost and overwrite body.model with `${providerId}/${pinnedModel}`. Never consult BIFROST_VIRTUAL_KEY. Race rotation and revocation against lookup and revoke grants on disconnect.
- Check fragmented Chat Completions SSE including text, tool_calls, reasoning_content, reasoning_details, prompt_tokens, completion_tokens, cached_tokens, cache_write_tokens and reasoning_tokens in their original detail objects. Cover terminal marker, Retry-After, sanitized errors, upstream AbortSignal, retries, direct HTTP and ledger races, serialized relay turns, unknown pricing, bounded retries and missing usage.

## E · Runtime and regression · SC-007

Run the three suites with Bun, existing sidecar agent regressions and repository lint. On Windows with NAT WSL2, start a loopback mock Bifrost with synthetic credentials, the actual sidecar harness, pipe relay and pinned WSL2 Freehand. Record both listener addresses. Open a session, submit a text-only prompt, pause after the first delta, confirm incremental receipt, release the remaining stream and reconcile usage. Complete a second consecutive prompt, then interrupt a third under queue pressure and confirm the upstream disconnect. Verify revocation against a live fixture listener, stop the worker, inspect descendants and scan sanitized evidence for synthetic secrets. Verify unchanged default engine and closed real-tool boundary. Record skipped or failed checks as open. No browser preview substitutes for this exercise.
