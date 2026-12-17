# Freehand Integration, Wrapper & Patch Policy

**Pinned Upstream:** `third_party/freehand` (Microsoft FreeHand `0.1.5`, MIT, commit `67a968330f376e5b3791e2778caf27cd908c5781`)
**Manifest:** [patch-series.json](patch-series.json) | **Pinned Facts:** [VERSION](VERSION) | **Setup:** [README.md](README.md)

## 1. Wrapper-First Rule (`OPENAGENT_BRIDGE_MODE`)

1. **Zero In-Place Upstream Mutations:** Files inside `third_party/freehand/` and `third_party/freehand/uv.lock` MUST remain clean and unmodified (`git -C third_party/freehand status --porcelain` empty) across baseline and normal integration work.
2. **External Wrapper Entrypoint (`014`+):** OpenAgent runtime extensions (inference bridge routing, fail-closed Bash tool routing, transcript sync hooks, and capability filtering) MUST load through an OpenAgent-owned Python wrapper module inside `integrations/freehand/` gated by `OPENAGENT_BRIDGE_MODE=1`.
3. **Fail-Closed Without Bridge:** When `OPENAGENT_BRIDGE_MODE` is unset or `0`, only credential-free protocol inspection (`freehand --version`, `freehand acp` `initialize`) or upstream offline tests are permitted; OpenAgent production agent execution MUST never expose upstream credentials, Bifrost keys, or native `subprocess.Popen` to Freehand.

## 2. Numbered Patch Policy (Exception Path Only)

1. A patch file is permitted in future phases (`014`+) **only** when a required upstream seam cannot be reached cleanly via subclassing or wrapper hooks.
2. Every patch MUST be stored as a sequential numbered file under `integrations/freehand/patches/` (e.g., `0001-<slug>.patch`) and registered in [patch-series.json](patch-series.json) with:
   - `id`: stable patch identifier
   - `file`: relative path under `integrations/freehand/patches/`
   - `targetUpstreamFiles`: exact list of modified upstream files
   - `rationale`: concise justification explaining why wrapper subclassing was insufficient
   - `status`: `"planned" | "applied" | "superseded"`
3. In Feature `013`, `patches` is strictly `[]`.

## 3. Upstream Upgrade Procedure

1. Advance the `third_party/freehand` submodule to the reviewed target commit.
2. Recreate a clean WSL2 virtual environment (`~/freehand-venv`) using `uv venv --python 3.12 ~/freehand-venv` and `third_party/freehand/uv.lock`.
3. Re-export `integrations/freehand/requirements.lock.txt` via `uv export --frozen --extra dev --format requirements-txt --no-emit-project` without mutating `third_party/freehand/uv.lock`.
4. Update [VERSION](VERSION), [README.md](README.md), and `upstreamCommit` in [patch-series.json](patch-series.json), re-validate every patch in `patches`, and run `integrations/freehand/scripts/verify-freehand-env.sh --run-acp-tests`.
