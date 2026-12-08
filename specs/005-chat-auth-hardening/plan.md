# Implementation Plan: Chat Stream Reliability, Credential Origin Security, OAuth Cancellation, App-Level Auth/Catalog Hardening, and UI Contract Alignment

**Branch**: `005-chat-auth-hardening` | **Date**: 2026-12-08 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/005-chat-auth-hardening/spec.md)

**Input**: Feature specification from `/specs/005-chat-auth-hardening/spec.md`

## Summary

Hardens OpenAgent's end-to-end chat streaming, credential origin security, OAuth lifecycle cancellation, App-level provider auth/catalog/alias/selection state, and Feature 05 UI contract alignment across `packages/ai`, `apps/sidecar`, `apps/desktop`, and `specs/005-swiss-workbench-ui/`:
1. **Chat Media-Type & HTTP 415 Fix**: Normalize `Content-Type: application/json` (single canonical header, stripping case-insensitive variants) and UTF-8 JSON serialization across `packages/ai` compiled requests/outbound API streams and `apps/desktop` sidecar HTTP transport.
2. **Credential Origin Security**: Reject any per-request `baseURL` override with `400 INVALID_REQUEST` on `POST /v1/chat/stream` when targeting an authenticated stored provider connection, removing `input.baseURL ?? runtimeAuth.record.baseURL` override precedence.
3. **OAuth Cancellation & App-Level Auth Tracking**: Add authenticated, Origin-checked `POST /v1/providers/:providerId/oauth/cancel` in `apps/sidecar`, invalidating pending state, shutting down callback listeners, rejecting late callbacks, preserving existing vault credentials, and restoring prior provider status; lift per-provider OAuth/Device Code polling into an App-level `useProviderAuthSession()` hook (`apps/desktop/src/provider-auth-session.ts`) and call `/oauth/cancel` on cancel.
4. **Stream Interruption, Message Provenance & Mid-Stream Safety**: Track `receivedFinish` and `receivedStreamError` in `useChatSession()` to emit `STREAM_INTERRUPTED` with partial content preserved on unexpected stream termination; capture immutable `AssistantMessageMetadata` at request start and render a quiet `provider / model` caption on assistant messages; disable `ComposerModelPicker` while streaming.
5. **Load State, Single-Flight Catalogs & Pure Alias/Selection State**: Replace silent provider load swallowing with explicit `ProviderLoadStatus` (`idle | loading | success | error`) and Astryx error + Retry UI in both Chat empty state and Settings Models; enforce shared single-flight catalog promises with forced-refresh supersession and stale-request guards; make `useProviderAliases()` state updaters pure with non-blocking persistence failure warnings; lift manual provider selection flags into App-owned state.
6. **UI Contract Alignment**: Update `specs/005-swiss-workbench-ui/contracts/ui-surface-contract.md` (`SET-L02`, `SET-L06`, §3, §5.2, §7) and companion Feature 05 docs to match the two-column Settings Models workbench with Provider Dropdown without reverting the UI.

## Technical Context

**Language/Version**: TypeScript 5.9 (`strict: true`, ESM), Bun runtime (`1.x`)  
**Primary Dependencies**: Effect / Effect Schema (`packages/ai`), Bun HTTP/SSE (`apps/sidecar`), React 19, `@astryxdesign/core` & `@astryxdesign/theme-neutral` `0.7.20`, Tailwind CSS v4 (layout glue only)  
**Storage**: Sidecar non-secret JSON (`providers.json`, `models-cache.json`), Rust OS Keychain (`SecretStore` via loopback vault bridge, untouched), frontend `localStorage` (`openagent.provider-aliases.v1`)  
**Testing**: `bun test` (offline deterministic tests across `packages/ai`, `apps/sidecar`, `apps/desktop` using Happy DOM + `@testing-library/react`, mocked IPC/fetch/SSE/keychain)  
**Target Platform**: Windows / macOS / Linux desktop (Tauri v2 shell + Bun sidecar + React WebView; Rust shell unchanged unless needed)  
**Project Type**: Monorepo (`packages/ai`, `apps/sidecar`, `apps/desktop`)  
**Performance Goals**: Single-flight deduplication for concurrent non-forced model catalog fetches; zero duplicate polling timers; prompt `AbortController` stream termination  
**Constraints**: Zero `@openagent/ai` imports or raw secret storage in `apps/desktop`; exclusive `@astryxdesign/core/<ComponentName>` UI controls; offline deterministic verification without live API keys; zero Rust changes planned  
**Scale/Scope**: Targeted reliability, security, state-management, and spec-alignment hardening across 3 workspace packages and `specs/005-swiss-workbench-ui/`

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Pre-Design Gate | Post-Design Re-Check | Notes |
|---|---|---|---|
| **I. AI SDK Execution Environment** | PASS | PASS | `@openagent/ai` remains strictly inside `apps/sidecar`; `apps/desktop` communicates solely over authenticated localhost HTTP/SSE + Tauri IPC (`open_external_url`, `getSidecarConnection`, etc.). |
| **II. AI SDK Core Invariants (`@openagent/ai`)** | PASS | PASS | Header normalization in `packages/ai` stays strictly UI-agnostic, zero DOM/Tauri imports, preserves `Promise`/`AsyncIterable` root API and `Secret` redaction. |
| **III. Modern ES6+, TypeScript & Async Error Handling** | PASS | PASS | Strict ESM, `async`/`await`, explicit `try`/`catch`/`finally` with `unknown` narrowing, zero `any`, zero silent `catch {}`, pure React state updaters. |
| **IV. Native React, Astryx Design System & Tailwind** | PASS | PASS | All new error/warning banners, retry buttons, and captions use `@astryxdesign/core/<ComponentName>` (`Banner`, `Button`, `Text`, `Stack`) and existing theme tokens (`elevation="none"`, hairline/pane styling); Tailwind strictly layout glue. |
| **V. Rust (Tauri v2) Desktop Shell Standards** | PASS | PASS | No Rust changes required; existing `SecretStore` and `open_external_url` least-privilege boundaries remain intact. |
| **VI. Fixture-First Testing & Vertical-Slice Discipline** | PASS | PASS | All fixes verified offline via deterministic mocked HTTP/SSE, mocked keychain/IPC, and Happy DOM tests; zero speculative Feature 06+ gateway capabilities added. |

## Project Structure

### Documentation (this feature)

```text
specs/005-chat-auth-hardening/
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   ├── sidecar-api-contract.md
│   ├── desktop-state-contract.md
│   └── ui-contract-alignment.md
└── checklists/
    └── requirements.md
```

### Source Code (repository root)

```text
packages/ai/
├── src/
│   ├── core/request.ts                     # Canonical single Content-Type: application/json header normalization
│   └── apis/
│       ├── shared/compile-helpers.ts       # Shared JSON header normalization helper for outbound POSTs
│       ├── chat-completions.ts             # Ensure normalized JSON headers on ChatCompletions stream
│       ├── responses.ts                    # Ensure normalized JSON headers on Responses stream
│       ├── messages.ts                     # Ensure normalized JSON headers on Anthropic Messages stream
│       └── gemini.ts                       # Ensure normalized JSON headers on Gemini stream
└── test/unit/
    ├── options-compile.test.ts             # Compiled request Content-Type normalization assertions
    └── protocol-chat-completions.test.ts   # Strict HTTP 415 mock endpoint & multibyte UTF-8 JSON regression test

apps/sidecar/
├── src/
│   ├── model-resolver.ts                   # Reject baseURL override (400) against stored runtimeAuth; remove override precedence
│   ├── auth-workflows.ts                   # Capture priorStatus, implement cancelOAuth(), guard late callbacks, preserve vault secrets
│   ├── provider-routes.ts                  # Add POST /v1/providers/:providerId/oauth/cancel (auth + Origin checked)
│   └── server.ts                           # Ensure chat stream route error mapping & JSON handling stay aligned
└── test/
    ├── sidecar.test.ts                     # Chat HTTP 415 regression, UTF-8 JSON, stored-connection baseURL 400 rejection
    └── providers.test.ts                   # OAuth cancel route auth/Origin/state/late-callback/priorStatus/vault preservation

apps/desktop/
├── src/
│   ├── types/sidecar.ts                    # AssistantMessageMetadata, OAuthCancelResult, ChatMessage.metadata
│   ├── transport/sidecar-client.ts         # Normalize JSON Content-Type headers, add cancelOAuth(providerId, flowId?)
│   ├── provider-auth-session.ts            # New App-level useProviderAuthSession() hook keyed per providerId
│   ├── chat-session.ts                     # receivedFinish + STREAM_INTERRUPTED, immutable AssistantMessageMetadata
│   ├── model-catalogs.ts                   # Shared single-flight promise, forced-refresh supersession, stale guards
│   ├── provider-aliases.ts                 # Pure state updates + persistenceWarning from saveProviderAliases()
│   ├── App.tsx                             # Mount useProviderAuthSession(), ProviderLoadStatus + error, manual selection state
│   └── components/
│       ├── ChatPanel.tsx                   # Disable ComposerModelPicker & Ctrl+/ during streaming; pass load status/retry
│       ├── ChatView.tsx                    # ProviderLoadStatus error + Retry in empty state; message provenance caption
│       ├── SettingsView.tsx                # Thread auth session, load status/retry, manual selection, alias warning
│       └── SettingsModelsTab.tsx           # Consume App auth session, load status/retry, alias warning, manual selection
└── test/
    ├── chat-session.test.tsx               # STREAM_INTERRUPTED (missing finish/EOF/disconnect), provenance invariance, media-type
    ├── chat-streaming.test.tsx             # Mid-stream disabled model picker, provenance caption rendering, error vs abort
    ├── provider-ui.test.tsx                # OAuth cancel API call, App-level auth tracking across nav, load error retry, single-flight catalogs, pure aliases, manual selection
    └── workbench-layout.test.tsx           # Align layout assertions with updated two-column Settings Models + Provider Dropdown contract

specs/005-swiss-workbench-ui/
├── contracts/
│   ├── ui-surface-contract.md              # Replace SET-L02 220px roster with two-column Settings + Provider Dropdown
│   ├── provider-settings-contract.md       # Align PS-01..PS-05, OAuth cancel, PSA-04/07 App-level auth tracking
│   └── chat-session-contract.md            # Align STREAM_INTERRUPTED, provenance metadata, mid-stream picker lock
├── spec.md                                 # Align US2 scenario 2 & FR-010/FR-012/FR-018 references
├── data-model.md                           # Align Settings layout & ChatMessage/AuthFlowSession entities
├── plan.md                                 # Align summary/structure notes if referencing 3-column roster
├── tasks.md                                # Align task descriptions referencing 220px roster
└── quickstart.md                           # Align acceptance verification steps for two-column Settings Models
```

**Structure Decision**: Existing monorepo architecture (`packages/ai`, `apps/sidecar`, `apps/desktop`) plus alignment updates to `specs/005-swiss-workbench-ui/`. No new workspace packages and no Rust/Tauri modifications are introduced.

## Complexity Tracking

> No Constitution Check violations; no complexity exceptions required.
