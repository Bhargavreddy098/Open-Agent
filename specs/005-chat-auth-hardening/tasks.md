# Tasks: Chat Stream Reliability, Credential Origin Security, OAuth Cancellation, App-Level Auth/Catalog Hardening, and UI Contract Alignment

**Input**: Design documents from `specs/005-chat-auth-hardening/`
**Prerequisites**: [plan.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/005-chat-auth-hardening/plan.md), [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/005-chat-auth-hardening/spec.md), [research.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/005-chat-auth-hardening/research.md), [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/005-chat-auth-hardening/data-model.md), [contracts/](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/005-chat-auth-hardening/contracts/sidecar-api-contract.md), [quickstart.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/005-chat-auth-hardening/quickstart.md)

**Tests**: Offline deterministic regression, unit, and integration tests are explicitly required by `FR-018` and Feature 05 acceptance criteria. Write or update tests first within each story phase and verify they pass after implementation.

**Organization**: Tasks are grouped by user story (`US1`–`US6`) to enable independent implementation and verification.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: User story identifier (`[US1]`–`[US6]`) for story phases only
- Exact file paths are included in every task description

---

## Phase 1: Setup (Baseline & UI Component Verification)

**Purpose**: Confirm baseline build/test status and verify Astryx component contracts before making edits.

- [X] T001 Run baseline checks (`bun run typecheck`, `bun run lint`, `bun test`) across `packages/ai`, `apps/sidecar`, and `apps/desktop` to record starting state
- [X] T002 [P] Inspect Astryx `@astryxdesign/core` props via `bunx @astryxdesign/cli component Selector` and `bunx @astryxdesign/cli component Text` to confirm styling/disabled props for `apps/desktop/src/`

---

## Phase 2: Foundational (Shared Contracts & Types)

**Purpose**: Shared DTOs, client method signatures, and header normalization primitives consumed by multiple user stories.

- [X] T003 [P] Add shared `normalizeJsonHeaders` helper setting canonical single `"Content-Type": "application/json"` (removing case-insensitive duplicates per `data-model.md` §1.1 `CompiledRequest.headers`) in `packages/ai/src/apis/shared/compile-helpers.ts`
- [X] T004 [P] Add `AssistantMessageMetadata` (`providerId`, `modelId`, `requestId`, `startedAt` per `data-model.md` §2.1 `AssistantMessageMetadata`), `ChatMessage.metadata` (`data-model.md` §2.1), `OAuthCancelResult` (`cancelled`, `provider` per `data-model.md` §1.3 `OAuthCancelResult`), and `ProviderLoadStatus` (`"idle" | "loading" | "success" | "error"` per `data-model.md` §2.4 `ProviderLoadStatus`) in `apps/desktop/src/types/sidecar.ts`
- [X] T005 Normalize outbound JSON `Content-Type: application/json` headers (stripping case-insensitive duplicates per `data-model.md` §1.1) in `apps/desktop/src/transport/sidecar-client.ts`

**Checkpoint**: Shared schemas, normalized header helpers, and `SidecarClient` types are ready for all story slices.

---

## Phase 3: User Story 1 - Reliable Chat Media-Type Delivery & Interrupted Stream Detection (Priority: P1) 🎯 MVP

**Goal**: Eliminate `HTTP 415 Unsupported Media Type` rejections on chat requests across desktop-to-sidecar and sidecar-to-upstream boundaries, and detect unexpected stream EOF / disconnects without `finish` by surfacing `STREAM_INTERRUPTED` with partial text preserved.

**Independent Test**: Run offline unit/integration tests with mocked strict HTTP-415 upstream and local sidecar servers verifying normalized `Content-Type: application/json` + multibyte UTF-8 JSON payloads, and verify `STREAM_INTERRUPTED` on missing `finish`, abrupt EOF, and network disconnects vs clean settlement on `finish`, `event: error`, and intentional `AbortController` cancellation.

### Tests for User Story 1

- [X] T006 [P] [US1] Add unit tests for canonical single `Content-Type: application/json` normalization (including mixed-case overrides) in `packages/ai/test/unit/options-compile.test.ts`
- [X] T007 [P] [US1] Add strict `HTTP 415` mock upstream regression test and multibyte UTF-8 JSON payload test for `openaiCompatible` / `ChatCompletions` in `packages/ai/test/unit/protocol-chat-completions.test.ts`
- [X] T008 [P] [US1] Add end-to-end `POST /v1/chat/stream` media-type normalization and UTF-8 JSON forwarding regression test against a strict `HTTP 415` upstream mock in `apps/sidecar/test/sidecar.test.ts`
- [X] T009 [P] [US1] Add offline tests for `STREAM_INTERRUPTED` on missing `finish`, abrupt EOF, and network disconnect (with partial text preserved), plus error-free intentional abort and preserved `event: error` without duplicate `STREAM_INTERRUPTED`, in `apps/desktop/test/chat-session.test.tsx`

### Implementation for User Story 1

- [X] T010 [US1] Apply `normalizeJsonHeaders` inside `compileRequestBase` in `packages/ai/src/core/request.ts` so every compiled request (`CompiledRequest.headers` per `data-model.md` §1.1) guarantees a single `Content-Type: application/json` header
- [X] T011 [P] [US1] Ensure outbound `fetch` POST calls in `packages/ai/src/apis/chat-completions.ts`, `packages/ai/src/apis/responses.ts`, `packages/ai/src/apis/messages.ts`, and `packages/ai/src/apis/gemini.ts` pass normalized `Content-Type: application/json` headers and valid UTF-8 `JSON.stringify` bodies
- [X] T012 [P] [US1] Ensure `streamChat` in `apps/desktop/src/transport/sidecar-client.ts` serializes valid UTF-8 JSON payloads (including multibyte text) and passes normalized headers from `T005` across desktop-to-sidecar boundaries
- [X] T013 [US1] Track `receivedFinish` and `receivedStreamError` flags inside `useChatSession().send()` in `apps/desktop/src/chat-session.ts` and attach `SidecarSseError` with `code: "STREAM_INTERRUPTED"` (`kind: "transport"`, `isRetryable: true` per `data-model.md` §2.2) while preserving partial `content` when a stream ends unexpectedly without `finish`, prior `error`, or user abort

**Checkpoint**: User Story 1 passes offline media-type and stream-interruption regression tests independently.

---

## Phase 4: User Story 2 - Credential Origin Security on Authenticated Chat Requests (Priority: P1)

**Goal**: Prevent per-request `baseURL` overrides from redirecting stored provider API keys or OAuth tokens to unintended hosts on `POST /v1/chat/stream`.

**Independent Test**: Send `POST /v1/chat/stream` with a stored provider connection and any `baseURL` field (matching or differing) against an instrumented mock upstream server; verify `400 INVALID_REQUEST` rejection and zero outbound requests/credential reads.

### Tests for User Story 2

- [X] T014 [US2] Add regression tests for `POST /v1/chat/stream` rejecting any per-request `baseURL` override (different host and identical URL) with HTTP `400` and zero outbound requests on stored built-in and plugin connections in `apps/sidecar/test/sidecar.test.ts`

### Implementation for User Story 2

- [X] T015 [US2] Reject `ModelResolutionInput.baseURL` (`data-model.md` §1.2) with `SidecarRequestError(400, "INVALID_REQUEST", ...)` whenever `runtimeAuth !== null` (stored provider connection exists) and remove `input.baseURL ?? runtimeAuth.record.baseURL` precedence on both plugin and built-in stored credential paths in `apps/sidecar/src/model-resolver.ts`
- [X] T016 [US2] Audit `POST /v1/chat/stream` handler in `apps/sidecar/src/server.ts` to ensure `400` error mapping propagates cleanly without leaking stored credentials or stack details

**Checkpoint**: Stored provider credentials can never be routed to a caller-supplied `baseURL`.

---

## Phase 5: User Story 3 - Safe OAuth Cancellation & Persistent App-Level Auth Tracking (Priority: P1)

**Goal**: Provide authenticated, Origin-checked `POST /v1/providers/:providerId/oauth/cancel` with safe listener teardown, late-callback rejection, vault preservation, and prior-status restoration, paired with App-level per-provider OAuth/Device Code session tracking that survives Settings navigation.

**Independent Test**: Run sidecar tests for `/v1/providers/:providerId/oauth/cancel` (auth/Origin checks, `flowId` optional/idempotent, late callback rejection, vault secret preservation, `priorStatus` restoration) and desktop UI tests starting OAuth/Device Code flows, closing Settings (`Back to Chat`), switching providers, reopening Settings to verify seamless state resumption, and cancelling OAuth via `/oauth/cancel`.

### Tests for User Story 3

- [X] T017 [P] [US3] Add tests for `POST /v1/providers/:providerId/oauth/cancel` covering Bearer auth (`401`), Origin enforcement (`403`), optional `flowId`, idempotent cancel, callback listener closure, late callback rejection (`410` Gone), preserved vault credentials, and restored `priorStatus` (`disconnected`, `connected`, `expired`, `error`) in `apps/sidecar/test/providers.test.ts`
- [X] T018 [P] [US3] Add tests for `useProviderAuthSession()` and `SettingsModelsTab` covering OAuth cancellation via `POST /v1/providers/:providerId/oauth/cancel` (never `disconnectProvider`), per-`providerId` session survival across `Back to Chat` and provider switching, and immediate UI resumption/completion reflection on Settings reopen in `apps/desktop/test/provider-ui.test.tsx`

### Implementation for User Story 3

- [X] T019 [US3] Capture `priorStatus` and `priorLastError` (`data-model.md` §1.3 `InternalOAuthSession.priorStatus`, `InternalOAuthSession.priorLastError`, `InternalDeviceSession.priorStatus`, `InternalDeviceSession.priorLastError`) before `"connecting"`, implement `cancelOAuth(providerId, flowId?)` (invalidating flow state, calling `closeListener()`, preserving vault secrets, restoring `priorStatus` and `priorLastError`), and guard `/callback` entry and post-token-exchange writes against `session.status !== "pending"` (returning `410` Gone) in `apps/sidecar/src/auth-workflows.ts`
- [X] T020 [US3] Add authenticated, Origin-checked `POST /v1/providers/:providerId/oauth/cancel` route accepting optional `OAuthCancelRequest.flowId` (`data-model.md` §1.3) and returning `200 { cancelled, provider }` (`OAuthCancelResult`) in `apps/sidecar/src/provider-routes.ts`
- [X] T021 [US3] Declare `cancelOAuth(providerId: string, flowId?: string): Promise<OAuthCancelResult>` on `SidecarClient` and implement it on `createSidecarClient` in `apps/desktop/src/transport/sidecar-client.ts`
- [X] T022 [US3] Create App-level `useProviderAuthSession()` hook managing `ProviderAuthSession` entries keyed per `providerId` (`data-model.md` §2.3 `ProviderAuthSession.providerId`, `mode`, `flowId`, `status`, `priorStatus`, `priorAuthMode`, `authorizeUrl`, `redirectUri`, `userCode`, `verificationUri`, `verificationUriComplete`, `intervalSec`, `expiresAt`, `error`), background polling timers, cleanup on unmount/disconnect/restart, and `cancelAuth` calling `client.cancelOAuth` / `client.cancelDeviceAuth` in `apps/desktop/src/provider-auth-session.ts`
- [X] T023 [US3] Mount `useProviderAuthSession()` in `apps/desktop/src/App.tsx` (clearing sessions cleanly on `restartSidecar`) and pass auth session state/actions through `apps/desktop/src/components/SettingsView.tsx`
- [X] T024 [US3] Refactor `apps/desktop/src/components/SettingsModelsTab.tsx` to remove local `flow` state and local polling `useEffect`, consuming App-level `useProviderAuthSession()` state and actions for OAuth PKCE and Device Code start, progress display, completion, and cancellation

**Checkpoint**: OAuth cancellation is server-enforced and credential-safe; OAuth and Device Code tracking persists across Settings navigation and provider switches.

---

## Phase 6: User Story 4 - Immutable Message Provenance, Mid-Stream Model Safety & Explicit Provider Load Retry (Priority: P1)

**Goal**: Capture immutable `AssistantMessageMetadata` at request start, render quiet `provider / model` captions on assistant messages, disable the model picker while streaming, and surface explicit `ProviderLoadStatus` error + Retry UX in both Chat empty state and Settings → Models.

**Independent Test**: Start a stream and verify `AssistantMessageMetadata` is stored at request start, `ChatView` renders `provider / model` provenance invariant across later selections, `ComposerModelPicker` and `Ctrl+/` are disabled while streaming, and simulated provider load failure renders distinct error feedback + working Retry in both Chat empty state and Settings → Models.

### Tests for User Story 4

- [X] T025 [P] [US4] Add tests verifying `AssistantMessageMetadata` (`providerId`, `modelId`, `requestId`, `startedAt`) is stamped immutably at request start in `apps/desktop/test/chat-session.test.tsx`
- [X] T026 [P] [US4] Add tests verifying assistant messages render quiet `provider / model` provenance captions invariant to later selection changes, and `ComposerModelPicker` / `Ctrl+/` are disabled while streaming in `apps/desktop/test/chat-streaming.test.tsx`
- [X] T027 [P] [US4] Add tests verifying `ProviderLoadStatus` (`"idle" | "loading" | "success" | "error"`) renders distinct Astryx `Banner status="error"` + working `Retry` button in both Chat empty state and Settings → Models (never mimicking zero connected providers) in `apps/desktop/test/provider-ui.test.tsx`

### Implementation for User Story 4

- [X] T028 [US4] Populate `ChatMessage.metadata` (`AssistantMessageMetadata.providerId`, `modelId`, `requestId`, `startedAt` per `data-model.md` §2.1) immutably at request start inside `useChatSession().send()` in `apps/desktop/src/chat-session.ts`
- [X] T029 [US4] Track explicit `ProviderLoadStatus` and `providerLoadError` (`data-model.md` §2.4 `ProviderLoadStatus`) in `apps/desktop/src/App.tsx` (replacing silent `catch` swallowing in `reloadProviders`) and pass `providerLoadStatus`, `providerLoadError`, and `onRetryProviders` to `ChatPanel` and `SettingsView`
- [X] T030 [US4] Disable `ComposerModelPicker` when `!isRuntimeReady || isStreaming`, block/close picker on `Ctrl+/` while streaming, and forward `providerLoadStatus`, `providerLoadError`, `onRetryProviders`, and `aliases` to `ChatView` in `apps/desktop/src/components/ChatPanel.tsx`
- [X] T031 [US4] Render quiet `provider / model` provenance caption from `message.metadata` on each assistant message and render Astryx `Banner status="error" elevation="none"` with Retry `Button` in Chat empty state when `providerLoadStatus === "error"` in `apps/desktop/src/components/ChatView.tsx`, and render matching `Banner` + Retry `Button` in `apps/desktop/src/components/SettingsModelsTab.tsx` (updating `SettingsView.tsx` props)

**Checkpoint**: Provenance, mid-stream picker safety, and provider load error recovery work across Chat and Settings.

---

## Phase 7: User Story 5 - Single-Flight Model Catalogs & Stale Request Isolation (Priority: P2)

**Goal**: Share per-provider in-flight catalog Promises across concurrent non-forced callers, allow forced refresh to supersede older in-flight requests cleanly, and return `undefined` without mutating state when a stale request settles after supersession, provider disconnect, plugin removal, or sidecar restart.

**Independent Test**: Run unit/UI tests exercising concurrent `loadCatalog(id, false)` sharing 1 request, `loadCatalog(id, true)` superseding an earlier pending request, and settling stale requests after disconnect (`clearCatalog`), plugin unload, or sidecar restart (`clearAllCatalogs`) returning `undefined` with zero state mutations.

### Tests for User Story 5

- [X] T032 [US5] Add deterministic tests for `useModelCatalogs()` covering concurrent single-flight Promise sharing, forced-refresh supersession, and stale resolve/reject returning `undefined` without state mutation after supersession, `clearCatalog` (disconnect/plugin removal), and `clearAllCatalogs` (sidecar restart) in `apps/desktop/test/provider-ui.test.tsx`

### Implementation for User Story 5

- [X] T033 [US5] Refactor `useModelCatalogs()` in `apps/desktop/src/model-catalogs.ts` to maintain per-provider `InFlightCatalogRequest` (`token`, `promise` per `data-model.md` §2.5), `runtimeGeneration` (`clearAllCatalogs`), and `providerEpochs` (`clearCatalog` and `refresh === true` supersession), returning `undefined` without mutating `catalogs` whenever a settled request is stale
- [X] T034 [US5] Verify `App.tsx` and `SettingsModelsTab.tsx` invoke `clearCatalog(providerId)` on disconnect and plugin removal and `clearAllCatalogs()` on `restartSidecar` in `apps/desktop/src/App.tsx` and `apps/desktop/src/components/SettingsModelsTab.tsx`

**Checkpoint**: Model catalog loading is single-flight, supersession-safe, and immune to stale response races.

---

## Phase 8: User Story 6 - Pure Alias Persistence, Stable Manual Selection & UI Contract Alignment (Priority: P2)

**Goal**: Keep alias state updaters pure with non-blocking persistence failure warnings, lift manual provider selection tracking into App-owned Settings state, and align `ui-surface-contract.md` (`SET-L02`) and Feature 05 docs to the two-column Settings Models workbench with Provider Dropdown.

**Independent Test**: Verify alias edits write outside state updaters and render a non-blocking Astryx warning banner when `localStorage` fails; verify selecting a non-default provider in Settings persists across `Back to Chat` + reopen even as connected providers update; verify `specs/005-swiss-workbench-ui/` docs contain zero conflicting `220px` provider roster requirements.

### Tests for User Story 6

- [X] T035 [P] [US6] Add tests verifying pure alias state updates (compatible with StrictMode double-invocation) and non-blocking warning UI when `saveProviderAliases()` returns `false` in `apps/desktop/test/provider-ui.test.tsx`
- [X] T036 [US6] Add tests verifying manual provider selection in Settings survives closing (`Back to Chat`) and reopening Settings without auto-selection override in `apps/desktop/test/provider-ui.test.tsx`
- [X] T037 [P] [US6] Update/verify two-column Settings Models + Provider Dropdown layout assertions in `apps/desktop/test/workbench-layout.test.tsx`

### Implementation for User Story 6

- [X] T038 [US6] Refactor `useProviderAliases()` in `apps/desktop/src/provider-aliases.ts` to compute `nextAliases` and invoke `saveProviderAliases(nextAliases)` outside `setAliases(...)`, tracking `persistenceWarning` (`data-model.md` §2.6) when `saveProviderAliases` returns `false`
- [X] T039 [US6] Render non-blocking Astryx `Banner status="warning" elevation="none"` when `persistenceWarning` is set (with dismiss support) in `apps/desktop/src/components/SettingsModelsTab.tsx`
- [X] T040 [US6] Lift `SettingsSelectionState` (`selectedProviderId`, `hasManualSelection`, `hasAppliedConnectedDefault` per `data-model.md` §2.6) into App-owned state in `apps/desktop/src/App.tsx` and wire through `apps/desktop/src/components/SettingsView.tsx` and `apps/desktop/src/components/SettingsModelsTab.tsx` so closing/reopening Settings preserves manual selection
- [X] T041 [P] [US6] Update `specs/005-swiss-workbench-ui/contracts/ui-surface-contract.md` (replacing `SET-L02` `220px` provider roster with the two-column `220px` rail + fluid detail pane with `Selector` Provider Dropdown, and updating §3, `SET-L06`, §5.2, §7)
- [X] T042 [P] [US6] Update `specs/005-swiss-workbench-ui/contracts/provider-settings-contract.md` (`PS-01`–`PS-05`, `POST /v1/providers/:providerId/oauth/cancel`, `PSA-04`, `PSA-07`) and `specs/005-swiss-workbench-ui/contracts/chat-session-contract.md` (`STREAM_INTERRUPTED`, `AssistantMessageMetadata`, disabled picker)
- [X] T043 [P] [US6] Update `specs/005-swiss-workbench-ui/spec.md`, `specs/005-swiss-workbench-ui/data-model.md`, `specs/005-swiss-workbench-ui/plan.md`, `specs/005-swiss-workbench-ui/tasks.md`, and `specs/005-swiss-workbench-ui/quickstart.md` to align with the two-column Settings Models + Provider Dropdown workbench and Feature 05 hardening behaviors

**Checkpoint**: Alias persistence, manual selection stability, and Feature 05 UI documentation are fully aligned.

---

## Phase 9: Polish & Cross-Cutting Verification

**Purpose**: Full repository verification across all packages, Astryx lint guardrails, and desktop production build.

- [X] T044 Run `bun run typecheck` across `packages/ai`, `apps/sidecar`, and `apps/desktop` and fix any strict TypeScript issues
- [X] T045 Run `bun run lint` (including Astryx `@astryxdesign/core/*` exclusive UI guardrails and zero `@openagent/ai` presentation-layer checks) and fix any violations
- [X] T046 Run `bun test` offline across `packages/ai`, `apps/sidecar`, and `apps/desktop` and verify 100% pass rate with zero live keys
- [X] T047 Run `bun run --cwd apps/desktop build` to verify clean Vite/Astryx/StyleX/Tailwind production bundle
- [X] T048 Validate all scenarios in `specs/005-chat-auth-hardening/quickstart.md` and confirm zero Rust changes were introduced (or run Cargo checks if any Rust file changed)

---

## Dependencies & Execution Order

### Phase Dependencies

- **Phase 1 (Setup)**: No dependencies — starts immediately.
- **Phase 2 (Foundational)**: Depends on Phase 1 — BLOCKS user stories sharing `sidecar.ts`, `sidecar-client.ts`, and `compile-helpers.ts`.
- **Phase 3 (US1 - P1)**, **Phase 4 (US2 - P1)**, **Phase 5 (US3 - P1)**, **Phase 6 (US4 - P1)**, **Phase 7 (US5 - P2)**, **Phase 8 (US6 - P2)**: All depend on Phase 2 completion.
  - `US1` (media-type + `STREAM_INTERRUPTED`) and `US2` (`baseURL` origin security) can run completely in parallel after Phase 2.
  - `US3` (OAuth cancel + App auth session) can run in parallel with `US1`/`US2` (coordinate `App.tsx` and `SettingsModelsTab.tsx` edits with `US4` and `US6`).
  - `US4` (provenance, disabled picker, `ProviderLoadStatus`), `US5` (single-flight catalogs), and `US6` (pure aliases, manual selection, spec alignment) touch `App.tsx` / `SettingsModelsTab.tsx` sequentially or cleanly per file.
- **Phase 9 (Polish)**: Depends on all desired stories `US1`–`US6` being complete.

### Parallel Opportunities

- Within **Phase 2**: `T003` (`packages/ai`) and `T004` (`apps/desktop/src/types/sidecar.ts`) run in parallel.
- Within **US1**: Test tasks `T006`, `T007`, `T008`, `T009` run in parallel; `T011` (`packages/ai/src/apis/*`) and `T012` (`apps/desktop/src/transport/sidecar-client.ts`) run in parallel once `T010` finishes.
- Within **US3**: `T017` (sidecar tests) and `T018` (desktop tests) run in parallel; backend (`T019`–`T020`) and frontend (`T022`) can proceed in parallel after `T021`.
- Within **US4**: `T025`, `T026`, `T027` run in parallel.
- Within **US6**: `T035`, `T036`, `T037` run in parallel; documentation updates `T041`, `T042`, `T043` run in parallel with implementation tasks.

---

## Parallel Example: User Story 1

```bash
# Run all US1 offline test authoring in parallel:
Task: "T006 [P] [US1] packages/ai/test/unit/options-compile.test.ts"
Task: "T007 [P] [US1] packages/ai/test/unit/protocol-chat-completions.test.ts"
Task: "T008 [P] [US1] apps/sidecar/test/sidecar.test.ts"
Task: "T009 [P] [US1] apps/desktop/test/chat-session.test.tsx"
```

---

## Implementation Strategy

### MVP First (User Story 1 + User Story 2)

1. Complete Phase 1 (Setup) + Phase 2 (Foundational).
2. Complete Phase 3 (**US1** — resolves `HTTP 415` blocker and silent stream truncation) and Phase 4 (**US2** — closes `baseURL` credential-redirect vulnerability).
3. Validate offline tests for `packages/ai`, `apps/sidecar`, and `apps/desktop` chat session.

### Incremental Delivery

1. Deliver **US3** (backend OAuth cancel + App-level per-provider auth tracking).
2. Deliver **US4** (immutable message provenance, mid-stream picker lock, `ProviderLoadStatus` + Retry).
3. Deliver **US5** (single-flight catalogs + stale request guard) and **US6** (pure alias persistence, manual selection state, Feature 05 UI contract alignment).
4. Run Phase 9 full verification (`typecheck`, `lint`, `test`, `apps/desktop` build).
