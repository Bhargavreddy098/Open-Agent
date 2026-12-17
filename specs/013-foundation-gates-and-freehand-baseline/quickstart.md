# Quickstart Validation Guide: 013-foundation-gates-and-freehand-baseline

Run these validation commands in order from the repository root (`Open-Agent-main/`) to verify all `013` baseline, foundation, and Freehand pin gates.

## 1. Hydrate Locked Workspace Dependencies

```powershell
bun install --frozen-lockfile
```

## 2. Run Multi-Layer Offline Quality & Architecture Gates

```powershell
bun run typecheck
bun run build:types
bun run lint
bun run scripts/architecture/check.ts
bun run --cwd packages/ai test
bun run --cwd apps/sidecar test
bun run --cwd apps/desktop test
bun run --cwd apps/desktop build
bunx @astryxdesign/cli doctor --built apps/desktop/dist
cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
```

Expected: all commands exit `0`, and `scripts/architecture/check.ts` reports `filesAnalyzed > 0`, `0 fatal`, `0 cycles`.

## 3. Run Connection-Scoped Sidecar Smoke & Readiness Verification

```powershell
bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --out="$env:TEMP\openagent-verify-013"
```

Expected: exits `0`, prints `ok: true` with a valid `proofPath`, and writes `sidecar-smoke-proof.json` confirming doctor checks, connection creation, discovery, Chat UTF-8 SSE, `/v1/chat/stream` override/model rejections (`400`/`403`), cancellation, legacy `fixture_echo` Agent run + cancel, and post-disconnect revocation (`403`/`409`). (`503 GATEWAY_NOT_CONFIGURED` / `502 GATEWAY_UNAVAILABLE` catalog readiness and `/v1/agent/run` override rejections are verified in `apps/sidecar/test/`.)

## 4. Verify Pinned Freehand WSL2 Runtime & ACP Handshake

```powershell
wsl -d Ubuntu -- bash -lc 'bash /mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/integrations/freehand/scripts/verify-freehand-env.sh --run-acp-tests'
```

Expected: verifies `third_party/freehand` at `67a968330f376e5b3791e2778caf27cd908c5781`, `requirements.lock.txt` match, `freehand 0.1.5`, credential-free `initialize` handshake (`protocolVersion: 1`, `authMethods: []`), and 18/18 `tests/test_acp.py` pass.

## 5. Native Desktop Runtime Acceptance

1. Start mock upstream + launch Tauri v2 desktop runtime (`bun run --cwd apps/desktop tauri dev` or release binary with isolated data dir).
2. Complete by keyboard & pointer: connect provider -> Chat prompt -> restart app -> Chat prompt -> disconnect provider.
3. Verify zero console/page errors, zero HTTP `>= 400` failures, WCAG 2.2 AA focus/contrast/scaling checks, and record results (plus any `0xc5585011` elevated profiling blocker if reproduced) in `docs/freehand/baseline-5.0.md` and `docs/architecture-coverage.md`.
