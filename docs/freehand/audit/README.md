# Freehand integration audit (read-only research, revised 2026-12-17)

Branch `feature/freehand-integration`, HEAD `eeb0bff99c90a6839d82fa735a9b5537ee22fec7ae5d43149e1432e1ced96fcf` plus uncommitted working tree changes.

Product decision under audit: OpenAgent is agent-only. One unified prompt runs one authoritative agent execution path. There is no Chat mode, Agent mode selector, harness dropdown, Freehand mode, separate Freehand feature or user-facing activation flag. Microsoft Freehand is the target sole internal production harness, Bifrost is the internal LLM gateway, and OpenAgent owns lifecycle, permissions, sandbox, durable state and native desktop.

**Status update (2026-12-17, after owner approval).** 014R offline checks closed (P-02 live model corrected to a verified served model, P-04 Bifrost live reruns recorded) with P-01 closed (reviewed work committed, scratch files removed) and P-03 still open. 015A delivered: the internal harness execution contract lives in `apps/sidecar/src/agent/engine.ts`, `AgentRunManager` owns lifecycle only, tool definitions declare structural execution capability metadata enforced by the architecture gate, and an SSE plus persisted-row regression test was added. 015B offline delivered: `harness/freehand/engine-adapter.ts` implements the contract with text-only prompts, SSE translation, bridge pinning and cancellation, covered by fake-worker tests; its live text-only acceptance is blocked by P-03. 015C delivered: obsolete Chat-specific sidecar paths, contract entry and tests are removed or migrated; `/v1/agent/run` behavior and the single wired SDK engine are unchanged. 016A delivered: `SandboxManager` is wired into run composition with an isolated writable working copy, diff inspection and approved apply, digest-pinned Debian toolchain image, cleanup and leak reaping; `layers.json` sets `sandboxIntegrated: true` while `realToolsEnabled` and `permissionEnginePresent` remain false. Freehand is still not wired into production. See [05-implementation-plan.md](05-implementation-plan.md) for exact status.

This folder holds the research and revised plan. The canonical feature matrix is [docs/freehand/feature-parity.md](../feature-parity.md). No production code was changed. Governing docs updated with this revision: ADR 001, the master roadmap, `feature-parity.md`, specs 013 and 014, `docs/frontend-architecture.md`, `docs/provider-connections.md`, `docs/architecture/folder-structure.md`, `ownership.json` wording, `contracts.json` route entries, `integrations/freehand/POLICY.md`, and the Freehand skill.

| # | Deliverable | File |
| --- | --- | --- |
| 1 | Actual current OpenAgent architecture | [01-current-architecture.md](01-current-architecture.md) |
| 2 | Complete pinned Freehand source inventory | [02-upstream-inventory.md](02-upstream-inventory.md) |
| 3 | Feature-parity matrix | [../feature-parity.md](../feature-parity.md), with reconciliation note in [03-feature-parity-matrix.md](03-feature-parity-matrix.md) |
| 4 | Current implementation status report | [01-current-architecture.md](01-current-architecture.md) sections 3 to 7 and status column in the matrix |
| 5 | Gap analysis | [04-gap-analysis-and-risk-register.md](04-gap-analysis-and-risk-register.md) section 1 |
| 6 | Precondition review P-01 to P-07 | [04-gap-analysis-and-risk-register.md](04-gap-analysis-and-risk-register.md) section 2 |
| 7 | Bifrost gate reconciliation | [04-gap-analysis-and-risk-register.md](04-gap-analysis-and-risk-register.md) section 3 |
| 8 | Integration and security risk register | [04-gap-analysis-and-risk-register.md](04-gap-analysis-and-risk-register.md) section 4 |
| 9 | Revised target architecture, ownership, slice sequence, acceptance criteria, ownership matrix and 015A scope | [05-implementation-plan.md](05-implementation-plan.md) |

## Headline findings

1. Freehand is not integrated. `apps/sidecar/src/harness/freehand/` contains tested worker supervision, an ACP client and an inference bridge, and no production file imports it. `ARCH-HARNESS-PRODUCTION-ISOLATION` enforces the disconnect. It becomes the sole production loop through the 015 engine boundary and rollout gates.
2. The live agent loop is the TypeScript `AgentRunManager` over `@openagent/ai`. The desktop always calls `/v1/agent/run`. Run lifecycle and model/tool orchestration are mixed in one class.
3. Chat removal state. The desktop mode selector and Chat/Agent branching are already gone and tests assert `mode-chat` and `mode-agent` do not render. 015C removed `POST /v1/chat/stream`, `createSseResponseStream`, `parseChatStreamPayload`, the stale Chat payload naming and the contract entry, and migrated the route tests to `/v1/agent/run` (authenticated calls to the removed route return 404). The sidebar still uses the label `Chat` for the conversation entry; that wording belongs to the desktop slice.
4. The only registered real tools are Hound `web_search`, `web_fetch` and `web_crawl`. There is no Bash tool yet (016B). The sandbox module is wired into run composition as of 016A with a writable working copy and toolchain image. Approval and checkpoint storage have no producer or consumer until 016C/018.
5. The 014 live gate is open (still open after 2026-12-17 verification: `Ubuntu` absent and `kiri` is root-only Alpine without Python or a Freehand venv, so the five opt-in WSL2 checks fail with `WSL_E_DISTRO_NOT_FOUND`). The Ubuntu distro named in setup docs was absent, only `kiri` was present. No live Freehand prompt has run. Installing an OS distribution needs owner authorization.
6. Bifrost is live verified through Slice 6. The `packages/ai` live tool-calling 404 was fixed by selecting the served routing id `tokenrouter-api/deepseek/deepseek-v4.1-flash-1017-free` in the live test fixture; `packages/ai` is now 69 pass, 1 opt-in skip, 0 fail and the opt-in live text test passes.
7. Corrected in 015A. Tool definitions declare execution capability metadata (`host-fixture`, `host-network`, `sandbox`); the gate resolves registrations structurally, rejects unclassified tools and requires readiness for sandbox tools; negative fixtures prove a variable named `tool` cannot bypass.
8. Measured offline state before documentation edits: typecheck exit 0, lint and architecture exit 0 with 2 pre-existing advisory cycles, sidecar 256 pass and 10 skip, architecture tests 16 pass, native Rust tests 197 pass with 1 ignored. `packages/ai` is 84 pass, 1 skip, 1 fail (live).

## Preconditions and first slice

P-01, P-02, P-04, P-05 and P-06 are closed. P-03 still blocks 014 live checks, 015B live acceptance and production cutover. P-07 AI SDK consumer audit follows cutover. 015A, 015B (offline), 015C and 016A are delivered; 016B is next. Details are in [05-implementation-plan.md](05-implementation-plan.md).

## Stop point

016A is the last delivered slice; 016B (fail-closed Bash tool bridge and host tool boundary) is next. No production cutover or Freehand wiring was added.
