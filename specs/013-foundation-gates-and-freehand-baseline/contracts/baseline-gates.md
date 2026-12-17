# Contracts: Foundation Gates & Freehand Baseline (`013`)

## 1. Architecture Check CLI Contract (`scripts/architecture/check.ts`)

Conforms strictly to [specs/010-architecture-boundaries/contracts/architecture-rules.md](../../010-architecture-boundaries/contracts/architecture-rules.md):

```text
bun run scripts/architecture/check.ts [--json] [--root <path>]
```

- **Behavior:**
  1. Loads `docs/architecture/{layers,ownership,contracts}.json` via `loadConfig(root)`.
  2. Enumerates all layer source files and resolves all TS/TSX imports (`resolveImports`).
  3. Evaluates `DEP-ALLOW-01..05` and `DEP-DENY-01..09` (including manifest dependency checks, `fetch`/`EventSource`/`XMLHttpRequest` origin checks outside `transport/sidecar-client.ts`, `invoke(` origin checks outside `transport/tauri-ipc.ts`, DOM global checks in `packages/ai`, and Rust crate/symbol checks in `apps/desktop/src-tauri/src/`).
  4. Runs iterative Tarjan SCC cycle detection (`detectCycles`) flagging cross-layer/cross-package cycles as fatal (`DEP-DENY-08`) and intra-layer cycles as advisory.
  5. Verifies `ownership.json` evidence paths exist and `layers.json` `readiness.realToolsEnabled` remains `false` while `requiredBeforeRealTools` is non-empty.
  6. Emits sorted human output or JSON `CheckReport`; exits `0` iff `counts.fatal === 0`, `1` otherwise.
- **Test Seam:** `checkArchitecture(root: string, json: boolean): CheckReport` MUST be pure and importable without side-effect `process.exit()` execution (CLI entrypoint guarded with `if (import.meta.main)`).

---

## 2. Freehand WSL2 Environment Verification Contract (`integrations/freehand/scripts/verify-freehand-env.sh`)

```sh
wsl -d Ubuntu -- bash -lc 'bash /mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/integrations/freehand/scripts/verify-freehand-env.sh [--run-acp-tests] [--lock-file <path>]'
```

- **Preconditions & Checks:**
  1. Enforces `PATH="/usr/bin:/bin:$HOME/.local/bin:$HOME/freehand-venv/bin"` (preventing Windows `git.exe` shadowing Linux `/usr/bin/git`).
  2. Verifies `third_party/freehand` git `HEAD` equals `67a968330f376e5b3791e2778caf27cd908c5781` and working tree inside `third_party/freehand` has zero tracked modifications.
  3. Verifies `third_party/freehand/LICENSE` (MIT) and `third_party/freehand/THIRD_PARTY_NOTICES.md` exist.
  4. Verifies `~/freehand-venv/bin/python --version` >= `3.10` and `~/freehand-venv/bin/freehand --version` outputs exact `freehand 0.1.5`.
  5. Compares `uv export --frozen --extra dev --format requirements-txt --no-emit-project` against `integrations/freehand/requirements.lock.txt` (or `--lock-file <path>` during negative drift testing; exact match, zero drift, `uv.lock` unmodified).
  6. Executes credential-free ACP `initialize` handshake (`protocolVersion: 1`, `agentInfo.name == "freehand"`, `agentInfo.version == "0.1.5"`, `authMethods == []`).
  7. When `--run-acp-tests` is passed, runs `PATH=/usr/bin:/bin ~/freehand-venv/bin/python -m pytest tests/test_acp.py -q -p no:cacheprovider` and asserts 0 failures.
- **Exit Codes:** `0` on full pass; non-zero with explicit mismatch diagnostic on any drift, missing binary, or test failure.

---

## 3. Patch & Upgrade Policy Contract (`integrations/freehand/patch-series.json` & `POLICY.md`)

```json
{
  "schemaVersion": 1,
  "upstreamCommit": "67a968330f376e5b3791e2778caf27cd908c5781",
  "integrationMode": "wrapper-first",
  "envGateVariable": "OPENAGENT_BRIDGE_MODE",
  "patches": []
}
```

- **Rules:**
  1. Never mutate `third_party/freehand` directly in place; all OpenAgent hooks load via an external adapter wrapper gated by `OPENAGENT_BRIDGE_MODE=1`.
  2. Any unavoidable patch in future phases (`014`+) must be stored as a numbered `.patch` under `integrations/freehand/patches/`, registered in `patch-series.json`, and re-validated on every submodule pin bump.
  3. Upgrades only occur via submodule commit bump + fresh `~/freehand-venv` recreation from `uv.lock` + re-exporting `requirements.lock.txt`.

---

## 4. Scoped Inference & Sidecar Verification Contract

Divides verification across `.agents/skills/verify-openagent/scripts/verify-sidecar.ts` (spawned sidecar smoke) and `apps/sidecar/test/` (deterministic route/resolver unit tests):

- **Spawned Sidecar Smoke (`.agents/skills/verify-openagent/scripts/verify-sidecar.ts`):**
  - Launches `apps/sidecar/src/main.ts` with isolated `OPENAGENT_DATA_DIR`, `OPENAGENT_SIDECAR_TOKEN`, mock Bifrost management/inference server, mock vault, and **no** global `BIFROST_VIRTUAL_KEY`.
  - Exits `0` and emits `{ ok: true, proofPath, proof }` writing `sidecar-smoke-proof.json` after confirming:
    - `POST /v1/chat/stream` rejects `baseURL` or `provider` overrides (`400`), rejects unknown models (`403`), succeeds with `connectionId`, supports mid-stream cancellation, and fails closed (`403`/`409`) after connection disconnect.
    - `POST /v1/agent/run` executes legacy `fixture_echo`, rejects unknown host tools (`400`), and supports explicit run cancellation (`cancelled`).
- **Gateway Readiness & Agent Override Route Tests (`apps/sidecar/test/`):**
  - `provider-catalog-routes.test.ts` and `provider-connection-routes.test.ts` confirm `GET /v1/providers/catalog` (and connection routes) return `503 GATEWAY_NOT_CONFIGURED` when management env is absent and `502 GATEWAY_UNAVAILABLE` when management server is unreachable.
  - `sidecar.test.ts` / `agent.test.ts` / `bifrost-resolver.test.ts` confirm `POST /v1/agent/run` rejects `baseURL` or `provider` overrides (`400 INVALID_REQUEST`) and rejects unknown models (`403 MODEL_NOT_ALLOWED`).
