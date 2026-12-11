# Implementation Plan: Swiss Modernist Desktop Workbench UI

**Branch**: `005-swiss-workbench-ui` | **Date**: 2026-12-08 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `specs/005-swiss-workbench-ui/spec.md`, aligned with `[constitution.md](../../.specify/memory/constitution.md)` and building on Features 001–004.

## Summary

Rebuild the `apps/desktop` presentation layer as a daylight-only Swiss Modernist workbench with exactly two exclusive surfaces: the Chat Workspace and the full-page Settings Workbench.

The feature consumes the capabilities already delivered by Features 001–004 without changing them: Tauri IPC for sidecar status, restart, and safe external-URL launch; sidecar HTTP/SSE for provider connection, API key / OAuth 2.0 PKCE / Device Code authentication, model discovery, plugins, and streaming chat.

The main architectural change is ownership of chat and auth-session state. The transcript, draft, usage, active stream, and per-provider OAuth/Device sessions move into App-level hooks (`useChatSession`, `useProviderAuthSession`) so replacing Chat with Settings (or switching tabs/providers) never resets the chat session or abandons an in-flight stream or auth flow. The explicit model selection and `SettingsSelectionState` remain App-owned, and App derives the effective chat target from connected providers and loaded catalogs. The model picker moves from the top bar into the composer (disabled during streaming alongside `Ctrl+/`), and `Settings → Models` places an inline `Provider` dropdown (`Selector`) inside its `640px` form container next to the `220px` Settings rail. Provider display aliases become a small, versioned `localStorage` module keyed to canonical provider IDs. Astryx theme tokens and component variants are retuned to the Swiss palette, 0–2px radii, zero shadows, and exact 232/220/768/640 layout regions (retaining `providerRosterWidth = 220` as a legacy token export). Existing deterministic Bun + happy-dom + Testing Library coverage is extended for surface switching, stream reattachment, aliases, provenance, auth flows, plugins, sidecar recovery, and layout invariants at the two acceptance viewports.

## Technical Context

**Language/Version**: TypeScript 5.9 (`strict: true`, `exactOptionalPropertyTypes: true`, zero `any`, ESM-only) with React 19 on Bun 1.4.5; CSS through Astryx 0.7.20 theme tokens and Tailwind CSS v4 utilities.

**Primary Dependencies**: `react` / `react-dom` 19, `@astryxdesign/core` 0.7.20 with `@astryxdesign/theme-neutral`, `@tauri-apps/api` 2.x, `tailwindcss` 4 with `@tailwindcss/vite`, Vite 6. Tests use `bun:test`, `happy-dom` 17, and `@testing-library/react` 16. No new runtime dependency is introduced.

**Storage**: Chat session stays in memory. Provider display aliases use a versioned, namespaced `localStorage` record containing only non-secret labels. Credentials remain exclusively in the OS credential vault through the existing Rust `SecretStore` / loopback vault bridge and sidecar. No raw API key, OAuth token, refresh token, or client secret is persisted, cached in React state after submission, logged, or rendered.

**Testing**: Offline deterministic `bun test` in `apps/desktop` with mocked `SidecarIpcBridge`, mocked `fetch`, and controlled SSE streams; `tsc --noEmit`; `bun run scripts/lint.ts`; production `vite build`. Layout acceptance at `1280×720` and `1440×900` is covered by token/structure invariants in the automated suite and a manual Tauri window check in [quickstart.md](./quickstart.md). Rust `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` remain baseline gates; this feature does not plan Rust changes.

**Target Platform**: Tauri v2 desktop WebView on Windows, macOS, and Linux, with a plain browser preview that must remain offline and read-only. The interface is light-only; the OS dark-mode preference is ignored.

**Project Type**: Desktop application frontend (`apps/desktop`) inside a Bun workspace monorepo.

**Performance Goals**: Render SSE text deltas incrementally in arrival order without duplicate requests; enforce one in-flight chat stream; abort on `Stop`, `Esc`, `New Chat`, or App unmount within 1 second; single-flight model catalog refreshes; no leaked timers, listeners, readers, or polling loops; 2-second sidecar health polling while mounted; composer and picker interactions stay responsive during streaming.

**Constraints**: `packages/ai` untouched by UI work; zero `@openagent/ai` imports in `apps/desktop`; Astryx components only for interactive controls; Tailwind limited to layout glue and light token-backed overrides; zero drop shadows, glassmorphism, gradients, or dark-mode toggles; exact layout regions of `232px` Chat sidebar, `220px` Settings rail, `768px` transcript column, and `640px` Settings form with inline `Provider` dropdown `Selector`; `4px/8px` spacing grid; `0–2px` radii; no truncation of labels or values at the acceptance viewports; no placeholder UI for MCP, persistent history, routing, multi-agent orchestration, permissions, compaction, or other unimplemented capabilities.

**Scale/Scope**: One frontend application, approximately 12 touched modules plus 4 test files. Six user stories, 30 functional requirements, and 9 success criteria. Scope is strictly Features 001–004 capabilities.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Gate Requirement | Pre-Design | Post-Design | Verification |
|---|---|---|---|---|
| **I. AI SDK Execution Environment** | React stays a presentation layer; AI execution remains in the Bun sidecar; frontend uses HTTP/SSE for data and typed IPC only for lifecycle, restart, and safe external URLs | PASS | PASS | `scripts/lint.ts` blocks `@openagent/ai` in `apps/desktop`; code review confirms no runtime or sidecar changes |
| **II. AI SDK Core Invariants** | `packages/ai` untouched; no schema, provider, model, or stream contract changes; no SDK types cross the WebView boundary | PASS | PASS | Diff review confirms `packages/ai` and sidecar contracts unchanged; frontend uses local DTOs only |
| **III. Modern ES6+, TypeScript & Async Error Handling** | Strict ESM TypeScript, `async`/`await`, explicit `try`/`catch`/`finally`, `unknown` narrowing, `Error` causes, no silent catch, deterministic AbortController cleanup | PASS | PASS | `bun run typecheck`, `bun run lint`, and streaming/session tests |
| **IV. Native React, Astryx & Tailwind** | Native React primitives and hooks; Astryx per-component imports; root `<Theme>`; `defineTheme` tokens; Tailwind only for layout glue; resilient streaming UI; Error Boundary retained | PASS | PASS | Component audit, `scripts/lint.ts`, layout tests, and offline UI tests |
| **V. Rust (Tauri v2) Desktop Shell** | No Rust changes; existing least-privilege IPC and HTTPS-only browser launch are consumed as-is; zero `.unwrap()` / `.expect()` / `panic!` impact | PASS | PASS | No `apps/desktop/src-tauri` diff; baseline `cargo fmt` / `clippy` / `test` remain green |
| **VI. Fixture-First Testing & Vertical Slice** | Offline deterministic tests cover every UI flow with mocked IPC, HTTP, and SSE; no live keys; scope limited to Features 001–004 | PASS | PASS | `bun test` offline suite, build, and manual quickstart scenarios |

*Post-Design Re-evaluation*: Re-checked after writing [research.md](./research.md), [data-model.md](./data-model.md), the four [contracts](./contracts/), and [quickstart.md](./quickstart.md). All six gates pass before and after design. No Constitution violations require justification.

## Project Structure

### Documentation (this feature)

```text
specs/005-swiss-workbench-ui/
├── plan.md                                  # This file (/speckit-plan output)
├── spec.md                                  # Feature specification and clarifications
├── research.md                              # Phase 0 decisions and rejected alternatives
├── data-model.md                            # Phase 1 entities, invariants, and transitions
├── quickstart.md                            # Phase 1 offline and desktop validation guide
├── contracts/
│   ├── ui-surface-contract.md               # Two-surface layout, keyboard, styling, accessibility contract
│   ├── chat-session-contract.md             # App-level chat state, streaming, abort, and selection contract
│   ├── provider-settings-contract.md        # Roster, alias, auth, save/fetch, disconnect, plugins, sidecar contract
│   └── sidecar-consumption-contract.md      # Existing HTTP/IPC endpoints consumed without modification
├── checklists/
│   └── requirements.md                      # Spec quality checklist (already complete)
└── tasks.md                                 # Phase 2 output (/speckit-tasks — not created here)
```

### Source Code (repository root)

```text
apps/desktop/src/
├── App.tsx                                  # Surface state, provider/catalog/selection state, effective target, shared chat session, shortcuts
├── chat-session.ts                          # App-level chat transcript, draft, usage, stream, abort, reset hook
├── provider-aliases.ts                      # Versioned localStorage alias map with safe parsing and fallback
├── design-tokens.ts                         # Shared layout/color/radius constants consumed by theme and tests
├── model-catalogs.ts                        # Existing catalogs; provenance labels corrected to Live/Cached/Static fallback
├── tokens.css                               # Tailwind token bridge: widths, signal color, metadata, focus, scrollbars
├── astryx-themes.ts                         # Existing generated theme registry (kept)
├── themes/openagent/
│   └── openagentTheme.ts                    # Swiss palette, grotesque type, 0–2px radii, zero shadows, component overrides
├── components/
│   ├── Sidebar.tsx                          # 232px collapsible sidebar: wordmark, New Chat, in-memory note, Settings footer
│   ├── ChatPanel.tsx                        # 48px top bar, transcript host, bottom composer, composer model picker
│   ├── ChatView.tsx                         # 768px reading column, Markdown/code Copy, empty and error states
│   ├── ComposerModelPicker.tsx              # Upward searchable picker grouped by connected provider
│   ├── SettingsView.tsx                     # Full-page 220px rail with Back to Chat/Esc and tab navigation
│   ├── SettingsModelsTab.tsx                # Inline Provider Selector dropdown + fluid detail pane capped at 640px
│   ├── SettingsSidecarTab.tsx               # Runtime diagnostics table, restart, browser-preview notice
│   ├── PluginsPanel.tsx                     # Plugin table, inline declarative registration, remove
│   ├── ErrorBoundary.tsx                    # Existing fault isolation (kept)
│   └── Icons.tsx                            # Existing glyphs (kept)
├── transport/
│   ├── sidecar-client.ts                    # Existing HTTP/SSE client (consumed unchanged)
│   └── tauri-ipc.ts                         # Existing typed IPC bridge (consumed unchanged)
└── types/
    └── sidecar.ts                           # Existing non-secret DTOs (consumed unchanged)

apps/desktop/test/
├── setup.ts                                 # Existing DOM setup and cleanup
├── dom-env.ts                               # Existing happy-dom environment
├── chat-streaming.test.tsx                  # Updated: stream, abort, restart, preview, error boundary, Settings preservation
├── provider-ui.test.tsx                     # Updated: roster, alias, save/fetch, auth flows, provenance, plugins
├── workbench-layout.test.tsx                # New: exclusive surfaces, token widths, spacing/radius/shadow invariants
└── chat-session.test.tsx                    # New: draft/transcript/usage preservation and stream reattachment
```

Removed because they are unused duplicates and conflict with the no-provider-list rule:

```text
apps/desktop/src/components/ProvidersWorkbench.tsx
apps/desktop/src/components/ProviderDetail.tsx
apps/desktop/src/components/LeftRail.tsx
```

**Structure Decision**: Keep the existing three-tier architecture and confine all changes to `apps/desktop`. The Chat session hook and alias module live beside `App.tsx` so both surfaces share one source of truth. `ChatPanel` and `SettingsView` become replaceable views over App-owned state. No sidecar, Rust, or `packages/ai` file is modified. Astryx remains the exclusive component system; the existing generated theme registry is retained and only the OpenAgent theme definition and token bridge change.

## Complexity Tracking

> No Constitution Check violations exist; table intentionally empty.

| Violation | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| None | N/A | N/A |
