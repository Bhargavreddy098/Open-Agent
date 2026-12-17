# Feature-parity matrix reconciliation note

The canonical reconciled matrix lives at [docs/freehand/feature-parity.md](../../feature-parity.md). This audit file was the working draft; it now points at the canonical file so there is one matrix and no duplicate maintenance.

Corrections applied to the audit draft after the agent-only product decision (2026-12-17):

- Removed the assumption of a Chat mode or Agent mode selector. Every prompt runs one agent execution path.
- Reclassified FH-01 as the sole production harness capability. Freehand becomes the only production agent loop. The TypeScript SDK loop is a temporary migration and regression seam, not a user-selectable engine.
- Added the host-tool integration rule for `web_search`, `web_fetch` and `web_crawl`. They stay host-authorized tools and are not replaced by a second TypeScript loop or by a duplicate web implementation.
- Added the obsolete Chat pipeline to the gap analysis rather than treating the removed desktop mode as the whole removal. The desktop mode is gone. The sidecar `/v1/chat/stream` route, its response stream helper, its contract entry and its tests were removed in 015C with tests migrated to `/v1/agent/run`.
- Kept `replaced`, `unsupported` and `planned` classifications for provider transports and CLI, TUI and browser interfaces.
- Added HX rows for host capabilities that Freehand does not ship: Hound web tools, managed Bifrost gateway, document extraction, native desktop, unwired sandbox, approvals and checkpoints, and the Freehand adapters.

Status vocabulary and layer codes are defined at the top of the canonical file.
