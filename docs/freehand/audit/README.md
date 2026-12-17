# Freehand integration audit (read-only research assignment)

Date: 2026-12-17. Branch `feature/freehand-integration`, HEAD `eeb0bff99c90a6839d82fa735a9b5537ee22fec7ae5d43149e1432e1ced96fcf` plus uncommitted working tree changes.

This folder holds the ten research deliverables requested before any production code changes. Nothing outside `docs/freehand/audit/` was modified.

| # | Deliverable | File |
| --- | --- | --- |
| 1 | Actual current OpenAgent architecture | [01-current-architecture.md](01-current-architecture.md) |
| 2 | Complete pinned Freehand source inventory | [02-upstream-inventory.md](02-upstream-inventory.md) |
| 3 | Reconciled upstream feature-parity matrix | [03-feature-parity-matrix.md](03-feature-parity-matrix.md) |
| 4 | Current implementation status report | [01-current-architecture.md](01-current-architecture.md) sections 3 to 7 and status column in [03-feature-parity-matrix.md](03-feature-parity-matrix.md) |
| 5 | Gap analysis | [04-gap-analysis-and-risk-register.md](04-gap-analysis-and-risk-register.md) section 1 |
| 6 | Integration and security risk register | [04-gap-analysis-and-risk-register.md](04-gap-analysis-and-risk-register.md) section 3 |
| 7 | Dependency-aware remaining implementation plan | [05-implementation-plan.md](05-implementation-plan.md) section 2 |
| 8 | Recommended subagent ownership matrix | [05-implementation-plan.md](05-implementation-plan.md) section 3 |
| 9 | Acceptance criteria for every remaining slice | [05-implementation-plan.md](05-implementation-plan.md) section 2 |
| 10 | First implementation slice proposal | [05-implementation-plan.md](05-implementation-plan.md) section 4 |

## Headline findings

1. The Freehand runtime is not integrated. `apps/sidecar/src/harness/freehand/` contains tested worker supervision, an ACP client and an inference bridge, and no production file imports it. `ARCH-HARNESS-PRODUCTION-ISOLATION` enforces the disconnect.
2. The live agent loop is still the TypeScript `AgentRunManager` over `@openagent/ai`. The desktop always calls `/v1/agent/run`.
3. The only registered real tools are Hound `web_search`, `web_fetch` and `web_crawl`. There is no Bash tool. The sandbox module has no production importer. Approval and checkpoint storage have no producer or consumer.
4. The 014 live gate is open. Five opt-in WSL2 checks were skipped. The Ubuntu distro named in the setup docs was not present, only `kiri`. No live Freehand prompt has run.
5. Bifrost is live verified through Slice 6 by report. On this host the `packages/ai` live tool-calling test fails with HTTP 404 because the root `.env` selects a model the local gateway does not serve.
6. The architecture gate lets Hound tools register while `realToolsEnabled` is false because it exempts a registration argument named `tool`. This gate should be fixed before any sandbox-executing tool is added.
7. Measured offline state: typecheck exit 0, lint and architecture exit 0 with 2 pre-existing advisory cycles, sidecar 256 pass and 10 skip, architecture tests 16 pass, native Rust tests 197 pass with 1 ignored. `packages/ai` is 84 pass, 1 skip, 1 fail (live).

## Status vocabulary used

- `delivered`: wired and evidenced in the current tree.
- `partial`: some path or evidence exists, not reachable end to end.
- `primitives-built`: adapter modules and offline tests exist, production wiring absent.
- `planned`: not implemented.
- `replaced`: OpenAgent intentionally provides a different host capability.
- `unsupported`: intentionally not provided.

## Stop point

This assignment ends here. The owner should review the plan, decide preconditions P-01 to P-05, pick the Linux runtime for live Freehand checks, and approve or reject the first slice proposal (015A engine seam, with 014R gate closure in parallel). No production functionality was changed.
