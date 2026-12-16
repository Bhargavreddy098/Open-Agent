# Specifications (historical records)

Every directory under `specs/` records a feature specification written and accepted before or during the GPUI Kit migration. They are kept for audit history and traceability; they are **not** current implementation instructions.

## What changed in Phase 9

The Phase 9 cutover (`docs/gpui-migration/phase-9-report.md`) deleted the legacy React + Astryx + Vite + Tauri/WebView2 desktop (`apps/desktop/src`, `apps/desktop/test`, `apps/desktop/src-tauri`, `apps/desktop/dist`, and their TS tooling). `apps/desktop/native` (Rust + `gpui-kit`) is the only desktop application.

Consequences for these documents:

- Presentation-layer requirements, `src/...` paths, `useState`/`useEffect` rules, Astryx component rules, Tauri IPC commands, and `bun run --cwd apps/desktop ...` verification steps in specs 003, 004, 005 (both), 008, 009, 010 and 011 describe the **retired** desktop. Do not implement against them.
- Backend contracts in specs 001, 002, 006, 007, 012, 013 and 014 (AI SDK, sidecar HTTP/SSE routes, provider lifecycle, sandbox, packages, Freehand) still describe live `packages/ai` and `apps/sidecar` behavior and remain the reference for those layers.
- Current governance lives in `AGENTS.md`, `apps/desktop/AGENTS.md`, `docs/frontend-architecture.md`, `docs/architecture/{layers,ownership,contracts}.json`, and `docs/architecture-coverage.md`.

`apps/desktop/specs/010-architecture-boundaries/evidence/baseline-desktop-tests.txt` is likewise a historical artifact capturing the pre-migration legacy test baseline (`22 pass / 15 fail`); it was never a passing gate and is not run by any current check.

## Index

| Spec | Subject | Status after Phase 9 |
|---|---|---|
| `001-core-ai-sdk` | AI SDK core | Live backend contracts |
| `002-text-protocols-tools-caching` | Text protocols, tools, caching | Live backend contracts |
| `003-desktop-sidecar-shell` | Legacy desktop shell + sidecar supervision | Historical desktop; supervision logic now lives in `apps/desktop/native/src/platform/` |
| `004-provider-lifecycle-auth` | Provider lifecycle and vault | Contracts live in `apps/sidecar`; desktop vault/keychain reimplemented in `apps/desktop/native/src/platform/` |
| `005-chat-auth-hardening` | Chat auth hardening | Historical presentation; sidecar contracts live |
| `005-swiss-workbench-ui` | Legacy workbench UI | Historical only — UI removed |
| `006-durable-state-persistence` | Durable state | Live backend contracts |
| `007-sandbox-remediation` | Sandbox | Live backend contracts |
| `008-desktop-brand-foundation` | Legacy brand/theme foundation | Historical only — replaced by GPUI Kit theming |
| `009-frontend-design-foundation` | Legacy frontend foundations | Historical only |
| `010-architecture-boundaries` | Layer/ownership/contract gates | Rules still live in `scripts/architecture/`; the layer set is now `ai`, `sidecar`, `native-desktop` |
| `011-apps-skill-conformance` | Skill conformance | Historical; `scripts/skills/check.ts` remains the live gate |
| `012-packages-constitution-refactor` | Package boundaries | Live backend contracts |
| `013-foundation-gates-and-freehand-baseline` | Foundation gates, Freehand baseline | Live backend contracts |
| `014-freehand-acp-and-inference-bridge` | Freehand ACP bridge | Live backend contracts |
