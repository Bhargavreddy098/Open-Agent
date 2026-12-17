---
name: openagent-freehand-acp
description: Use when working on Freehand worker supervision, lease/recovery, ACP NDJSON-RPC 2.0 client, private inference bridge, loopback NAT relay, run budget ledger, or integrations/freehand/ wrapper scripts. Enforces wrapper-first upstream reuse and strict credential/sandbox isolation.
license: OpenAgent-Internal
---

# OpenAgent Freehand & ACP Infrastructure

## Scope and Non-Scope

- **In scope:** `apps/sidecar/src/harness/freehand/` (`index.ts`, `process.ts`, `process-contracts.ts`, `acp-client.ts`, `acp-contracts.ts`, `acp-schemas.ts`, `inference-bridge.ts`), `integrations/freehand/` (`worker.py`, `loopback_relay.py`, `worker_lease.ps1`, `POLICY.md`, `patch-series.json`), and WSL/ACP bridge boundaries.
- **Out of scope:** Mutating `third_party/freehand/` in place (forbidden by `integrations/freehand/POLICY.md`), desktop UI views, and Bifrost management CRUD (`openagent-bifrost-gateway`).
- **Pinned upstream:** Microsoft FreeHand `0.1.5` (`third_party/freehand@67a968330f376e5b3791e2778caf27cd908c5781`, MIT).

## Core Engineering Concepts

1. **Wrapper-First Upstream Reuse (`POLICY.md` & ADR 001):** Keep `third_party/freehand/` and `uv.lock` clean and unmodified. Load OpenAgent guards (env sanitization, fail-closed `Agent.tool_bash = TOOL_DISABLED`, loopback inference routing) via `integrations/freehand/worker.py` gated by `OPENAGENT_BRIDGE_MODE=1`.
2. **Exclusive Worker Lease & PID-Reuse Protection (`process.ts`, `worker_lease.ps1`):** Acquire an exclusive OS file lock on `worker.lease.lock` held via stdin control-pipe EOF, and persist `worker.recovery.json` recording `pid`, `birthTime`, `wslBootId`, and `processGroup`. Sweep dead children only when process identity matches; reject live or reused PIDs with `OWNERSHIP_CONFLICT`.
3. **Bounded ACP NDJSON-RPC 2.0 (`acp-client.ts`):**
   - Bound frames at `MAX_FRAME_BYTES = 16 MiB`; recover across malformed middle frames at `\n` and fail closed on oversize frames or truncated EOF.
   - Register `session/load` replay epoch before sending; deduplicate/order notifications; cap queued notifications (`128` entries / `32 MiB`) and terminate stalled sessions (`4 s`).
   - Route `session/cancel` / `AbortSignal` synchronously as priority out-of-band abort ahead of queued writes with bounded drain quarantine.
4. **Dual-Auth Private Inference Bridge & Budget Ledger (`inference-bridge.ts`, `loopback_relay.py`):**
   - Host `Bun.serve` (`127.0.0.1:0`) accepts `POST /chat/completions` only with `X-OpenAgent-Session` (host relay hop) + HMAC-SHA256 `Authorization: Bearer <grant>` (`timingSafeEqual`).
   - Freeze `ModelPricingAndLimitsSnapshot` per run, reserve `requests`/`tokens`/`cost` before `resolveCredential(connectionId, pinnedModel)`, rewrite `body.model` server-side to `${providerId}/${pinnedModel}` with `x-bf-vk`, and reconcile final usage (or mark `UNCERTAIN_SPEND` on incomplete stream).

## Mandatory Architectural Rules

- **Single composition entry (`ARCH-OWNERSHIP`):** Consumers import `apps/sidecar/src/harness/freehand/index.ts` — never deep-import `acp-client.ts` or `inference-bridge.ts` internals from outside `harness/freehand/`. Freehand is the sole internal production agent harness through the internal agent execution contract (015B) after the worker, ACP, inference, tool bridge, sandbox, permission, persistence and security gates pass. Never wire it directly into route handlers and never add a user-facing toggle or mode selector.
- **Sanitized WSL launch:** Spawn `wsl.exe -d <distro> -u <nonRootUser> --exec /usr/bin/env -i OPENAGENT_BRIDGE_MODE=1 <python> -I worker.py`, stripping `WSLENV`, proxies, provider keys, `BIFROST_*`, and `DOCKER_*`. Pass startup config once via 4-byte length-prefixed record (`<= 4096` bytes) over unbuffered `os.read`.
- **Fail-closed Bash & transcript isolation:** `Agent.tool_bash` must route only through authorized `SandboxManager` execution or stay `TOOL_DISABLED`. Never expose `FREEHAND_HOME` or SQLite user history as model-editable context.

See [references/freehand-acp-and-bridge.md](references/freehand-acp-and-bridge.md) for lease states, ACP frame/backpressure constants, relay protocol framing, and budget ledger rules.

## Implementation Workflow

1. **Verify upstream pin & bridge mode:** Confirm `third_party/freehand` is clean and `InstallationManifestV1` validates before spawn.
2. **Acquire exclusive lease:** Sweep verified stale processes first; fail closed on `OWNERSHIP_CONFLICT`.
3. **Establish bridge + relay:** Issue short-lived HMAC grant (`GRANT_TTL_MS = 15 min`), bind loopback bridge, and start `loopback_relay.py`.
4. **Drive ACP session:** Initialize (`protocolVersion: 1`), create/load session, stream bounded updates, and revoke grant + terminate process trees in `finally`.

## Security & Failure Recovery

- **Stalled relay/ACP:** `4 s` stall abort (`loopback_relay.py` / `acp-client.ts`) and `TURN_RETRY_WATCHDOG_MS` (3 failures / `10 s`) prevent hung workers from leaking grants or slots.
- **Uncertain spend:** On stream abort/crash mid-inference, move attempt and ledger to `uncertain` (`UNCERTAIN_SPEND`) rather than silently refunding unverified tokens.
- **Cleanup verification:** Terminate both Linux process groups and Windows process trees (`worker.recovery.json`) and revoke grants on every exit path.

## Production Acceptance Checklist

- [ ] `git -C third_party/freehand status --porcelain` is empty; wrapper/patch policy in `integrations/freehand/POLICY.md` respected.
- [ ] `apps/sidecar/test/harness/freehand-process.test.ts`, `freehand-acp.test.ts`, `freehand-inference-bridge.test.ts`, and `integrations/freehand/test_loopback_relay.py` pass.
- [ ] Zero provider keys, Bifrost keys, or `BIFROST_*` env vars ever enter the Freehand worker process.
- [ ] `bun run check:arch` passes Freehand index/deep-import/cycle rules.

## Authoritative References

- [references/freehand-acp-and-bridge.md](references/freehand-acp-and-bridge.md)
- Integration & ADR docs: `docs/adr/001-freehand-integration.md`, `docs/freehand/baseline-5.0.md`, `integrations/freehand/README.md`, `integrations/freehand/POLICY.md`
- Codebase: `apps/sidecar/src/harness/freehand/`, `integrations/freehand/worker.py`, `integrations/freehand/loopback_relay.py`, `integrations/freehand/worker_lease.ps1`
