# Freehand integration (pinned dependency and locked environment)

Freehand is the internal, sole production agent harness for OpenAgent, reached via ACP through the internal agent execution contract. OpenAgent is agent-only with one unified prompt path and no Chat mode or harness selector. This folder records the
pinned, reproducible install and what the protocol handshake actually returns.

## Pinned facts

| Item | Value |
| --- | --- |
| Source | `third_party/freehand` (submodule, Microsoft FreeHand) |
| Commit | `67a968330f376e5b3791e2778caf27cd908c5781` |
| Package | `freehand-ai` 0.1.5 (PyPI name; command/import are `freehand`) |
| ACP `agentInfo` | `{"name": "freehand", "version": "0.1.5"}` |
| ACP `protocolVersion` | `1` |
| Python | CPython 3.12.16 (uv-managed); `requires-python >= 3.10` |
| uv | 0.13.15 |
| Runtime | WSL2 Ubuntu, venv `~/freehand-venv` |
| License | MIT (`third_party/freehand/LICENSE`, `THIRD_PARTY_NOTICES.md`) |
| Exported lock | `integrations/freehand/requirements.lock.txt` (read-only from `uv.lock`) |
| Policy & verifier | `integrations/freehand/POLICY.md`, `patch-series.json`, `scripts/verify-freehand-env.sh` |

## Reproducible install

The source checkout is reached from WSL at
`/mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/third_party/freehand`.
Run from Git Bash on Windows; call Linux binaries by absolute path (an unquoted
`$PATH` expansion breaks the hop because the inherited Windows PATH has parentheses).

```sh
wsl -d Ubuntu -- bash -lc '~/.local/bin/uv venv --python 3.12 ~/freehand-venv'
# install the project (editable, dev extras) then pin every dependency to uv.lock exactly
wsl -d Ubuntu -- bash -lc '~/.local/bin/uv pip install --python ~/freehand-venv/bin/python -e "/mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/third_party/freehand[dev]"'
wsl -d Ubuntu -- bash -lc '~/.local/bin/uv export --project "/mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/third_party/freehand" --frozen --extra dev --format requirements-txt --no-emit-project > /root/freehand-locked-requirements.txt && ~/.local/bin/uv pip install --python ~/freehand-venv/bin/python -r /root/freehand-locked-requirements.txt'
```

`[dev]` brings `pytest` and `pyflakes` (declared in `pyproject.toml`). The
checkout ships its own `uv.lock`; this install respects it and does **not**
rewrite it (`uv.lock` is unchanged).

Verify:

```sh
wsl -d Ubuntu -- bash -lc '~/freehand-venv/bin/freehand --version'
```

Exact output: `freehand 0.1.5`

`freehand --help` usage (first line): `usage: freehand [-h] [--version] [-p TASK] [--json] [-c] [--resume [SESSION]] ...`
Subcommands: `login logout status models sessions trace skills mcp acp web stats doctor gc update check`.

## ACP handshake (protocol only, no credentials)

```sh
wsl -d Ubuntu -- bash -lc 'printf "%s\n" "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":1,\"clientCapabilities\":{}}}" | ~/freehand-venv/bin/freehand acp'
```

Exact response:

```json
{"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1, "agentInfo": {"name": "freehand", "version": "0.1.5"}, "agentCapabilities": {"loadSession": true, "promptCapabilities": {"image": true, "embeddedContext": true}, "mcpCapabilities": {"http": true, "sse": false}}, "authMethods": []}}
```

`authMethods` is empty: no provider credentials were given and no agent
session was started.

## Tests

Offline suite, run with the venv Python against the checkout (Linux git must come
first on PATH, see blockers):

```sh
wsl -d Ubuntu -- bash -lc 'cd /mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/third_party/freehand && PATH=/usr/bin:/bin ~/freehand-venv/bin/python -m pytest -q -p no:cacheprovider'
```

Baseline result on this environment (with the PATH fix, lock-pinned venv):
`59 failed, 2186 passed, 459 skipped` (2704 collected). The 59 remaining
failures are environment artifacts, not Freehand bugs (see Blockers); all
`tests/test_acp.py` (18) pass. `--suite core` skips real-browser tests (they
need Chrome/Chromium).

## Upgrade / patch policy

- Upgrade only by bumping the submodule pin (new commit), then re-running the
  install command above into a fresh `~/freehand-venv`.
- Re-apply OpenAgent patches after each bump; never a second ad-hoc install, and
  never edit the venv in place.
- Keep `uv.lock` as shipped unless a pin bump changes it upstream.

## Blockers

Known environment issues, both outside Freehand's code:

1. The checkout lives on a OneDrive-backed `/mnt/c` mount, so runs are I/O-slow;
   timing-sensitive tests that wait 15 s can time out (`tests/test_acp.py:257`).
   The same test passes with a longer wait, and all ACP tests pass on rerun.
2. `/usr/local/bin/git` is a symlink to the Windows `git.exe`, which shadows the
   Linux git. Tests that spawn `git` fail until Linux git comes first on PATH:
   `PATH=/usr/bin:/bin ...`. This is a WSL PATH issue, not a Freehand bug.
3. The checkout has CRLF line endings (`core.autocrlf=true` on the Windows side),
   which breaks `run.sh` and prompt-text comparisons in `test_runtime.py`.
   A LF checkout (`git -c core.autocrlf=false checkout -- .` or a WSL clone) fixes it.
4. Nested-repo artifacts: the parent OpenAgent `package.json` (`"type": "module"`)
   makes node treat Freehand's `.js` test scripts as ESM (`test_web_sessions.py`,
   `test_web_storage.py`, `test_progress_updates.py`); desktop icon/terminal
   tests are platform-rendering differences.

## 014 Launch, Lease & Recovery (`integrations/freehand/worker.py`, `worker_lease.ps1`)

- **Exclusive lease & stale recovery**: `apps/sidecar/src/harness/freehand/process.ts` acquires an exclusive OS handle on `<windowsDataRoot>/<homeId>/worker.lease.lock` via `integrations/freehand/worker_lease.ps1` (held until stdin control-pipe EOF) and persists atomic `Lease` v1 recovery metadata (`worker.recovery.json`) with generation, owner PID/birthTime, and child identities (`platform`, `pid`, `birthTime`, `wslBootId`, `processGroup`). Dead owners with verified child identities are swept; reused PIDs (`birthTime` or `wslBootId` mismatch) or live leases block takeover (`OWNERSHIP_CONFLICT`).
- **Guarded bootstrap (`OPENAGENT_BRIDGE_MODE=1`)**: `wsl.exe -d <distro> -u <nonRootUser> --exec /usr/bin/env -i OPENAGENT_BRIDGE_MODE=1 <python> -I worker.py` clears inherited env (`WSLENV`, proxies, provider keys, `BIFROST_*`, `DOCKER_*`), reads one 4-byte length-prefixed private startup record (`<= 4096` bytes) via unbuffered `os.read`, replaces `Agent.tool_bash` with a guard that routes only to a configured loopback tool bridge and otherwise raises `TOOL_DISABLED` before ACP dispatch, and runs `freehand.acp.run(overrides=...)` in-process.
- **Fail-closed tool bridge (016B, `tool_bridge.py`, `harness/freehand/tool-bridge.ts`)**: When the startup record carries `toolBridgeUrl`/`toolBridgeToken`, `Agent.tool_bash` posts JSON to the loopback `POST /openagent/tool/bash` endpoint (relayed through `loopback_relay.py` with the host session header injected on the host hop). The host authenticates both headers, denies Bash without a wired sandbox or an explicit `approve` decision, clamps `timeout_s` to the sandbox policy, executes only inside `SandboxManager.executeInRun`, middle-truncates output and saves bounded per-run artifacts. `/openagent/tool/web` reuses `validateAndExecuteToolCall` for the existing Hound `web_search`, `web_fetch` and `web_crawl` tools. `tool_bridge.py` never imports `subprocess`.
- **Context sync, compaction and meters (017, `context_bridge.py`, `harness/freehand/context-sync.ts`)**: The startup record carries the host-validated `compaction` override (`enabled` false by default, optional `threshold_tokens`, `reserve_tokens`, `keep_recent_tokens`) which `worker.py` passes to `freehand.acp.run(overrides=...)`. `context_bridge.py` hooks `Agent.observe`/`Agent.journal` and `Conversation.__init__` and forwards bounded `openagent_context_edited` (`accepted`/`reverted`), `openagent_compaction_start`, `openagent_compaction_finish` and `openagent_usage` updates only while a conversation is active; archive paths, raw errors beyond 240 chars and unknown fields never leave the worker. The host adapter validates each update, drops malformed payloads, emits `context-edited`/`compaction-start`/`compaction-finish`/`meter` run events, and keeps unknown meter fields absent (measured zeroes stay zero, unknown cost never reports `$0.00`).
- **Session extensions (019, `session_extensions.py`, `harness/freehand/acp-client.ts`)**: `Server.dispatch` gains OpenAgent-namespaced `openagent/session/configure` (bounded reasoning effort/output/tier/model options; startup-record model and connection pins are enforced so switches raise `MODEL_PIN_VIOLATION`/`CONNECTION_PIN_VIOLATION`), `openagent/session/steer`, `openagent/session/queue_edit` and `openagent/session/queue_withdraw` (delegating to Freehand `Controller.send(mode=...)`/`unqueue`, only during an active turn). The host client sends these on the existing ACP transport with validation and never exposes a second execution loop.
- **Startup modes**: `handshakeOnly=true` starts no relay/grant and rejects `session/prompt` locally; `handshakeOnly=false` pins `provider="openai-chat"`, `api_base` to the supervised loopback relay, `api_key_env="OPENAGENT_WORKER_GRANT"`, and `pinnedModel`.
- **ACP replay, overload & cancellation (`acp-client.ts`)**: Newline-delimited UTF-8 JSON-RPC 2.0 bounded at `16 MiB` (`MAX_FRAME_BYTES`), recovering across invalid middle frames at the next `\n` and failing closed on oversize or truncated EOF. `session/load` registers the replay epoch before sending, tracks cumulative `tool_call_update` snapshots per `toolCallId`, bounds queued notifications to `128` entries / `32 MiB` with `4 s` stall termination, and routes `session/cancel` / `AbortSignal` synchronously through out-of-band abort ahead of queued writes while quarantining the session for up to `2 s` drain.
- **Private inference bridge & NAT relay (`inference-bridge.ts`, `loopback_relay.py`)**: Dedicated loopback `Bun.serve` (`127.0.0.1:0`) accepting `POST /chat/completions` only with dual authentication (`X-OpenAgent-Session` injected strictly on the host adapter hop + HMAC-SHA256 `Authorization: Bearer <grant>` verified with `timingSafeEqual`). Freezes `ModelPricingAndLimitsSnapshot` per run, reserves `requests`/`tokens`/`cost` before `resolveCredential(connectionId, pinnedModel)`, rewrites `body.model` to `${providerId}/${pinnedModel}` with `x-bf-vk` from `Secret.value`, enforces 3-failure / `10 s` retry watchdog, and streams SSE via `loopback_relay.py` (4-byte BE length + `<= 96 KiB` JSON, 1 exchange at a time, 4 queued chunks, `4 s` stall abort). Exercise mode keeps `Agent.tool_bash` disabled and restricts real-worker probes to fixed text mocks without real keys.
