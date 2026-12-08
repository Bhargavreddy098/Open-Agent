# Tasks: Swiss Modernist Desktop Workbench UI

**Input**: Design documents from `specs/005-swiss-workbench-ui/`

**Prerequisites**: `plan.md`, `spec.md`, `research.md`, `data-model.md`, `contracts/`, `quickstart.md`

**Tests**: REQUIRED for this feature. FR-030 and SC-008 mandate offline deterministic coverage of every flow with mocked IPC, HTTP, and SSE inputs, including both acceptance viewports. Test tasks are written first and must fail before implementation.

**Organization**: Tasks are grouped by user story so each increment is independently implementable and testable. This feature's stories share the two-surface App shell and the Settings model pane, so the dependency order is US1 → US2 → (US3, US4, US5, US6) → Polish.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: Which user story this task belongs to (`US1`–`US6`)
- Every task includes the exact file path it changes or the test file it validates

## Path Conventions

- Application source: `apps/desktop/src/`
- Tests: `apps/desktop/test/`
- Feature docs: `specs/005-swiss-workbench-ui/`

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Establish the Swiss design tokens, theme, provenance labels, and remove duplicate components that conflict with the two-surface architecture.

- [X] T001 Create `apps/desktop/src/design-tokens.ts` exporting `WORKBENCH_LAYOUT` (232px Chat sidebar, 220px Settings rail, 220px provider roster, 768px transcript, 640px form, 4/8px spacing, 0–2px radii, no shadows), `SWISS_PALETTE`, viewport presets (`1280×720`, `1440×900`), and an OS-aware `settingsShortcutLabel()` helper (field constraints: `data-model.md` WorkbenchLayout.chatSidebarWidth, .settingsRailWidth, .providerRosterWidth, .transcriptWidth, .settingsFormWidth, .spacingUnit, .minRadius, .maxRadius, .shadows, .canvas, .pane, .hairline, .ink, .secondary, .metadata, .signal).
- [X] T002 [P] Update `apps/desktop/src/themes/openagent/openagentTheme.ts` to the Swiss palette, grotesque UI stack plus tabular monospace stack, zero elevation/composer shadows, 0–2px radii, ink primary actions, Vermilion destructive signal, crisp 2px focus outline, and status colors reserved for dots (field constraints: `data-model.md` WorkbenchLayout.canvas, .pane, .hairline, .ink, .secondary, .metadata, .signal, .minRadius, .maxRadius, .shadows).
- [X] T003 [P] Update `apps/desktop/src/tokens.css` to bridge the new widths, signal/pane/metadata colors, 4/8px spacing, 0–2px radii, zero shadows, focus ring, and square scrollbar thumbs to Tailwind tokens; remove the old composer shadow and large-radius tokens (field constraints: `data-model.md` WorkbenchLayout.spacingUnit, .minRadius, .maxRadius, .shadows).
- [X] T004 [P] Update `apps/desktop/src/model-catalogs.ts` so `CATALOG_LABELS` maps `remote → Live`, `cache → Cached`, `static-fallback → Static fallback`, and export a single `provenanceLabel(source)` helper used by every catalog surface (field constraints: `data-model.md` DiscoveredModelCatalog.source, .models).
- [X] T005 [P] Delete the unused duplicates `apps/desktop/src/components/ProvidersWorkbench.tsx`, `apps/desktop/src/components/ProviderDetail.tsx`, and `apps/desktop/src/components/LeftRail.tsx`; confirm no remaining imports reference them.

**Checkpoint**: Design tokens and labels are in place; no duplicate provider-list components remain.

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Lock the token contract and deterministic test environment that every story depends on.

**⚠️ CRITICAL**: No user story work can begin until this phase is complete.

- [X] T006 [P] Create `apps/desktop/test/workbench-layout.test.tsx` with token-contract assertions for the exact width/palette/spacing/radius/no-shadow values, the two viewport presets, and the absence of a dark-mode branch (field constraints: `data-model.md` WorkbenchLayout.chatSidebarWidth, .settingsRailWidth, .providerRosterWidth, .transcriptWidth, .settingsFormWidth, .spacingUnit, .minRadius, .maxRadius, .shadows, .canvas, .pane, .hairline, .ink, .secondary, .metadata, .signal).
- [X] T007 [P] Update `apps/desktop/test/setup.ts` to clear `localStorage` between tests and reset platform/viewport overrides so OS-aware keycaps and alias persistence are deterministic across the suite.

**Checkpoint**: Token contract and test isolation are ready; user stories can begin.

---

## Phase 3: User Story 1 — Focused Chat Workspace with Live Streaming (Priority: P1) 🎯 MVP

**Goal**: Deliver the 232px sidebar, 48px top bar, 768px reading column, composer model picker, and resilient streaming chat on an App-owned session that survives Settings navigation.

**Independent Test**: With mocked IPC and SSE, start a new chat, select a model from the composer picker, send prompts, observe ordered deltas and usage, stop with `Stop`/`Esc`, trigger a structured error, and verify no provider list or duplicate provider action appears in Chat.

### Tests for User Story 1

- [X] T008 [P] [US1] Create `apps/desktop/test/chat-session.test.tsx` covering send guards, multi-turn `messages` payloads, delta ordering, finish usage, structured errors, stop/reset, unmount cleanup, and stream reattachment after Settings opens and closes (field constraints: `data-model.md` ChatSessionState.messages, .draft, .usage, .status, .activeRequestId, .activeAssistantMessageId; ChatMessage.id, .role, .content, .isStreaming, .error; TokenUsage.inputTokens, .outputTokens, .totalTokens).
- [X] T009 [P] [US1] Update `apps/desktop/test/chat-streaming.test.tsx` for the composer picker, `Enter`/`Shift+Enter`, `Stop`/`Esc`, the `isComposing` shortcut guard, stale-chunk discard, structured error banner, Error Boundary recovery, and preview behavior (field constraints: `data-model.md` ChatSessionState.status, .messages; ChatMessage.content, .isStreaming, .error; TokenUsage.totalTokens).
- [X] T010 [P] [US1] Extend `apps/desktop/test/workbench-layout.test.tsx` with Chat assertions: exactly one surface, 232px sidebar, 48px top bar, ≤768px centered column/composer, no provider list in the sidebar, no duplicate provider action in the top bar, and no truncation utilities on visible content (field constraints: `data-model.md` WorkbenchLayout.chatSidebarWidth, .transcriptWidth, .canvas, .pane, .hairline, .shadows, .maxRadius).

### Implementation for User Story 1

> **Note**: T011–T016 form one vertical slice. Intermediate states may not typecheck until T016 wires the new Chat props into `App.tsx`; land the slice before running T017.

- [X] T011 [US1] Create `apps/desktop/src/chat-session.ts` with `useChatSession`, typed state, request-identity guards, one in-flight stream, SSE event handling, finish-only usage (never fabricated), abort/reset, and unmount cleanup; use only desktop DTOs and never import `@openagent/ai` (field constraints: `data-model.md` ChatSessionState.messages, .draft, .usage, .status, .activeRequestId, .activeAssistantMessageId, .controller; ChatMessage.id, .role, .content, .isStreaming, .error; TokenUsage.inputTokens, .outputTokens, .totalTokens; ModelSelection.provider, .model).
- [X] T012 [P] [US1] Rewrite `apps/desktop/src/components/Sidebar.tsx` as the 232px collapsible rail with the `OpenAgent` wordmark, `+ New Chat`, quiet `In-memory session` note, no provider list, and a single full-width `Settings` footer trigger with a right-aligned live status dot (field constraints: `data-model.md` WorkbenchLayout.chatSidebarWidth; AppViewState.isSidebarOpen).
- [X] T013 [P] [US1] Rewrite `apps/desktop/src/components/ChatView.tsx` as a centered ≤768px reading column with legible Markdown, monospace code + Copy, right-aligned user blocks, polite streaming status, structured error banner, usage-free empty copy, and tail-follow that does not yank a scrolled-up reader (field constraints: `data-model.md` ChatMessage.content, .isStreaming, .error; TokenUsage.totalTokens; WorkbenchLayout.transcriptWidth).
- [X] T014 [P] [US1] Create `apps/desktop/src/components/ComposerModelPicker.tsx` using an upward `Popover`, searchable `TextInput`, connected-provider grouping, active-model marker, and selection callback; never list disconnected providers (field constraints: `data-model.md` ModelSelection.provider, .model; EffectiveChatTarget.provider, .model, .catalog; ProviderRosterEntry.providerId, .displayName, .status).
- [X] T015 [US1] Rewrite `apps/desktop/src/components/ChatPanel.tsx` to render the 48px top bar (toggle, non-interactive `provider / model` chip, token counter), bind the shared draft/status, place the picker in `ChatComposer.footerActions`, and expose `Send`/`Stop` with `Esc` handling (field constraints: `data-model.md` ChatSessionState.draft, .status; ChatMessage.id).
- [X] T016 [US1] Rewrite `apps/desktop/src/App.tsx` to own `surface`, `settingsTab`, sidebar state, model selection, providers, catalogs, aliases, sidecar status, and shortcuts; mount `useChatSession` once; render Chat or Settings exclusively; derive the effective target and pass it to Chat; abort on unmount, with restart abort owned by T039 (field constraints: `data-model.md` AppViewState.surface, .settingsTab, .isSidebarOpen, .selectedProviderId; ModelSelection.provider, .model; EffectiveChatTarget.provider, .model, .catalog; ProviderRosterEntry.providerId, .displayName, .source, .status, .modelCount; SidecarRuntimeSnapshot.isPreview, .state, .label, .canRestart).
- [X] T017 [US1] Run the US1 checks in `apps/desktop/test/chat-session.test.tsx`, `apps/desktop/test/chat-streaming.test.tsx`, and `apps/desktop/test/workbench-layout.test.tsx`; fix failures until the three suites pass with mocks only.

**Checkpoint**: US1 is fully functional and independently testable. Chat survives Settings open/close and streams correctly.

---

## Phase 4: User Story 2 — Configure a Provider and Import Models into Chat (Priority: P1)

**Goal**: Deliver the full-page two-column Settings Workbench (`220px` rail + `640px`-capped detail pane with inline `Provider` `Selector`), editable provider alias, visible name/base URL/API key, `Save & Fetch Models`, shared Chat model state, `Use in Chat`, and safe disconnect.

**Independent Test**: With mocked provider/model endpoints, open Settings from the sidebar and shortcut, verify Chat is absent, select a provider, edit alias/base URL/key, save and fetch, confirm the discovered model reaches Chat, return, and stream without a reload.

### Tests for User Story 2

- [X] T018 [P] [US2] Extend `apps/desktop/test/provider-ui.test.tsx` with provider selector ordering/auto-selection, manual selection persistence, alias commit/clear/corrupt-storage fallback, masked key reveal and clear-on-submit, `Save & Fetch Models`, first-model-only-when-no-target, selection-stealing prevention, `Use in Chat`, and disconnect confirmation (field constraints: `data-model.md` ProviderRosterEntry.providerId, .canonicalName, .displayName, .source, .status, .statusLabel, .supportedAuthModes, .authMode, .baseURL, .defaultModel, .modelCount, .lastError; ProviderDisplayAliases.aliases).
- [X] T019 [P] [US2] Extend `apps/desktop/test/workbench-layout.test.tsx` with Settings assertions: 220px rail, two-column `Models` layout with inline `Provider` dropdown (retaining legacy `.providerRosterWidth` token export), 640px-capped form, controlled tab, active Vermilion rule, no truncation/horizontal scroll at both viewports, and OS-aware `Ctrl+,`/`⌘,` keycap plus Settings-toggle assertions (field constraints: `data-model.md` WorkbenchLayout.settingsRailWidth, .providerRosterWidth, .settingsFormWidth, .spacingUnit, .maxRadius).

### Implementation for User Story 2

> **Note**: T021–T023 are a coupled slice: rewriting `SettingsView` changes the tab contract, and `App.tsx` must adopt it before the tree typechecks. Land all three before T024.

- [X] T020 [P] [US2] Create `apps/desktop/src/provider-aliases.ts` with `openagent.provider-aliases.v1`, a `{ version: 1, aliases }` envelope, trim/80-character/control-character validation, empty-deletes, blur/save commits, and safe fallback for corrupt or unavailable storage (field constraints: `data-model.md` ProviderDisplayAliases.version, .aliases).
- [X] T021 [P] [US2] Rewrite `apps/desktop/src/components/SettingsView.tsx` as a full-page 220px rail with `Back to Chat` + Esc keycap, controlled `Models`/`Plugins`/`Sidecar` tabs, a 2px Vermilion active rule, and no dialog/backdrop or internal tab state (field constraints: `data-model.md` AppViewState.settingsTab; WorkbenchLayout.settingsRailWidth).
- [X] T022 [US2] Rewrite `apps/desktop/src/components/SettingsModelsTab.tsx` as a two-column detail pane capped at 640px with an inline `Provider` `Selector` dropdown (superseding the earlier `220px` middle roster under `005-chat-auth-hardening`) that auto-selects the first connected provider, or the first entry when none is connected, before manual choice, and resets key input, method override, reveal state, and local form errors when the selected provider changes (PS-02); show always-visible `Provider Name`, canonical ID, `Base URL`, an API-key field visible whenever API-key auth is supported with icon reveal that clears on submit, vault indicator, `Save & Fetch Models`, basic model list, `Use in Chat`, and destructive disconnect (field constraints: `data-model.md` ProviderRosterEntry.providerId, .canonicalName, .displayName, .source, .status, .statusLabel, .supportedAuthModes, .authMode, .baseURL, .defaultModel, .modelCount, .lastError; ProviderConfigurationDraft.providerId, .displayName, .baseURL, .authMethod, .apiKey, .priorStatus, .priorAuthMode; DiscoveredModelCatalog.models, .source; ProviderDisplayAliases.aliases).
- [X] T023 [US2] Extend `apps/desktop/src/App.tsx` to apply aliases to display surfaces, import catalogs into shared state, auto-select the first fetched model only when no usable target exists, reconcile selection after disconnect, and drive the Settings tab from the Chat empty state (field constraints: `data-model.md` ProviderRosterEntry.providerId, .displayName, .status, .modelCount; EffectiveChatTarget.provider, .model, .catalog; ModelSelection.provider, .model; ProviderDisplayAliases.aliases; ProviderConfigurationDraft.providerId).
- [X] T024 [US2] Run the US2 checks in `apps/desktop/test/provider-ui.test.tsx` and `apps/desktop/test/workbench-layout.test.tsx`; fix failures until roster, alias, save/fetch, selection, and disconnect flows pass offline.

**Checkpoint**: US1 and US2 form the end-to-end MVP: configure a provider, fetch models, return to Chat, and stream without a reload.

---

## Phase 5: User Story 3 — Authenticate with OAuth 2.0 PKCE and Device Code (Priority: P2)

**Goal**: Offer only supported auth modes, launch verified HTTPS browser flows, show live PKCE/Device progress, poll at the issued interval, and cancel safely.

**Independent Test**: With mocked authorization/token/device endpoints and a mocked external-URL bridge, start PKCE and Device Code flows, verify only supported modes appear, the browser URL is opened externally, codes/progress render, success updates the roster and models, and cancellation restores the prior state.

### Tests for User Story 3

- [X] T025 [US3] Extend `apps/desktop/test/provider-ui.test.tsx` with supported-mode filtering, PKCE start/launch/poll/success, Device Code code/URL/interval/cancel, failure/expiry, prior-connection preservation on cancel, HTTPS-only launch, and no-token-display assertions (field constraints: `data-model.md` AuthFlowSession.mode, .flowId, .providerId, .status, .authorizeUrl, .userCode, .verificationUri, .verificationUriComplete, .intervalSec, .expiresAt, .priorStatus, .priorAuthMode, .startedAt).

### Implementation for User Story 3

- [X] T026 [US3] Add the auth switcher and mode-specific panels to `apps/desktop/src/components/SettingsModelsTab.tsx`, showing only declared modes and disabling the form while a flow is active (field constraints: `data-model.md` ProviderConfigurationDraft.authMethod, .priorStatus, .priorAuthMode; AuthFlowSession.mode, .status).
- [X] T027 [US3] Implement PKCE and Device Code lifecycle (lifted into App-level `useProviderAuthSession` per `005-chat-auth-hardening` for per-provider tracking across navigation and explicit sidecar OAuth cancel): one poll timer per provider, Device interval/expiry handling, guarded single completion, explicit cancel (`POST /v1/providers/:providerId/oauth/cancel`), and prior-state restore (field constraints: `data-model.md` AuthFlowSession.mode, .flowId, .providerId, .status, .userCode, .verificationUri, .verificationUriComplete, .intervalSec, .expiresAt, .priorStatus, .priorAuthMode, .startedAt).
- [X] T028 [US3] Wire verified HTTPS launches through `SidecarIpcBridge.openExternalUrl` and refresh providers/catalogs once on success in `apps/desktop/src/components/SettingsModelsTab.tsx` and `apps/desktop/src/App.tsx`; never render or retain tokens (field constraints: `data-model.md` AuthFlowSession.authorizeUrl, .verificationUri, .verificationUriComplete).
- [X] T029 [US3] Run the US3 checks in `apps/desktop/test/provider-ui.test.tsx`; fix failures until both flows, cancellation, and failure states pass offline.

**Checkpoint**: OAuth PKCE and Device Code are fully operable and cancellable without exposing secrets.

---

## Phase 6: User Story 4 — Trust and Refresh Model Provenance (Priority: P2)

**Goal**: Show exactly one provenance tag per catalog, force live discovery on refresh, keep fallback models usable with a warning, and never present stale models for a disconnected provider.

**Independent Test**: Return remote, cached, and static-fallback catalogs from mocked endpoints, force refresh, simulate discovery failure, and confirm provenance, warning, and availability behave correctly.

### Tests for User Story 4

- [X] T030 [US4] Extend `apps/desktop/test/provider-ui.test.tsx` with exactly-one provenance tag, forced refresh, discovery failure with fallback warning, zero-model empty state, and disconnected-catalog clearing assertions (field constraints: `data-model.md` DiscoveredModelCatalog.providerId, .models, .fetchedAt, .source, .warning).

### Implementation for User Story 4

- [X] T031 [US4] Complete the model-list behavior in `apps/desktop/src/components/SettingsModelsTab.tsx` and `apps/desktop/src/model-catalogs.ts`: one provenance tag, manual `refresh = true`, single-flight refresh, preserved list during refresh, unique model IDs, explicit empty/error/fallback-warning states, and catalog clearing on disconnect (field constraints: `data-model.md` DiscoveredModelCatalog.providerId, .models, .fetchedAt, .source, .warning; ProviderRosterEntry.modelCount).
- [X] T032 [US4] Run the US4 checks in `apps/desktop/test/provider-ui.test.tsx`; fix failures until provenance, refresh, fallback, and disconnected states pass offline.

**Checkpoint**: Every catalog tells the truth about freshness and remains usable when discovery degrades.

---

## Phase 7: User Story 5 — Manage Provider Plugins (Priority: P2)

**Goal**: Show a clean plugin table, register declarative compatible endpoints inline with validation, and remove plugins safely.

**Independent Test**: With a mocked registry, open Plugins, register a valid endpoint, confirm the table and provider roster update, reject invalid/duplicate input, and remove the plugin.

### Tests for User Story 5

- [X] T033 [US5] Extend `apps/desktop/test/provider-ui.test.tsx` with plugin table columns, empty-state inline form, valid registration, duplicate/invalid rejection, removal confirmation, provider-roster refresh, and no-executable-input assertions (field constraints: `data-model.md` PluginRegistryEntry.id, .name, .kind, .supportedAuthModes, .supportsDiscovery, .initialized).

### Implementation for User Story 5

- [X] T034 [US5] Rewrite `apps/desktop/src/components/PluginsPanel.tsx` as an Astryx `Table` plus inline declarative form (`id`, `name`, `kind`, `baseURL`, discovery), with wrapping cells, inline validation (ID matching `^[a-z0-9][a-z0-9-]*$` at max 48 characters, duplicate rejection, 80-character names, absolute `http:`/`https:` URLs), collapsible form when plugins exist, and destructive remove confirmation (field constraints: `data-model.md` PluginRegistryEntry.id, .name, .kind, .supportedAuthModes, .supportsDiscovery, .initialized).
- [X] T035 [US5] Wire plugin registration/removal through `apps/desktop/src/App.tsx` and `apps/desktop/src/components/SettingsView.tsx` so plugins and providers reload and Chat reconciliation runs without a page reload (field constraints: `data-model.md` ProviderRosterEntry.source, .status; EffectiveChatTarget.provider).
- [X] T036 [US5] Run the US5 checks in `apps/desktop/test/provider-ui.test.tsx`; fix failures until plugin management passes offline.

**Checkpoint**: Plugins can be registered, inspected, and removed entirely from the workbench.

---

## Phase 8: User Story 6 — Diagnose and Recover the Sidecar Runtime (Priority: P3)

**Goal**: Present runtime diagnostics in a table, serialize restart, keep Chat recoverable, and show a zero-call browser-preview state.

**Independent Test**: With mocked IPC states, open Sidecar in starting/ready/restarting/stopped/error, verify labels/diagnostics, invoke restart, confirm recovery without app reload, and verify preview performs no IPC/HTTP calls.

### Tests for User Story 6

- [X] T037 [US6] Extend `apps/desktop/test/chat-streaming.test.tsx` with restart interruption assertions, and `apps/desktop/test/provider-ui.test.tsx` with Sidecar browser-preview zero-call, diagnostics, status, and restart serialization assertions (field constraints: `data-model.md` SidecarRuntimeSnapshot.isPreview, .state, .label, .port, .endpoint, .transport, .restartCount, .lastError, .canRestart).

### Implementation for User Story 6

- [X] T038 [US6] Create `apps/desktop/src/components/SettingsSidecarTab.tsx` with an Astryx `Table` for status text + dot, endpoint, transport, restart count, and wrapped last error; a serialized `Restart Sidecar` action; and the browser-preview notice with disabled native controls (field constraints: `data-model.md` SidecarRuntimeSnapshot.isPreview, .state, .label, .port, .endpoint, .transport, .restartCount, .lastError, .canRestart).
- [X] T039 [US6] Update `apps/desktop/src/components/SettingsView.tsx` to render the new Sidecar tab and `apps/desktop/src/App.tsx` to own abort-before-restart (stop any active stream before invoking restart), clear the cached connection/catalogs on success, reload providers, and keep the transcript (field constraints: `data-model.md` SidecarRuntimeSnapshot.isPreview, .state, .canRestart; ChatSessionState.status).
- [X] T040 [US6] Run the US6 checks in `apps/desktop/test/chat-streaming.test.tsx` and `apps/desktop/test/provider-ui.test.tsx`; fix failures until diagnostics, restart, recovery, and preview pass offline.

**Checkpoint**: All six stories are independently functional; runtime recovery and preview safety are verified.

---

## Phase 9: Polish & Cross-Cutting Concerns

**Purpose**: Remove dead code, close accessibility and styling gaps, and complete the full validation gate.

- [X] T041 Remove obsolete/dead code from `apps/desktop/src/App.tsx`, `apps/desktop/src/components/ChatPanel.tsx`, and `apps/desktop/src/components/SettingsView.tsx` (old local chat state, top-bar provider action, unused imports/props, and any leftover duplicate provider components).
- [X] T042 Perform an accessibility pass across `apps/desktop/src/components/Sidebar.tsx`, `ChatView.tsx`, `SettingsView.tsx`, `SettingsModelsTab.tsx`, and `PluginsPanel.tsx`: labels, roles, `aria-current`, `aria-live`, focus restore, text-plus-dot status, and keyboard operability.
- [X] T043 Perform a styling audit across `apps/desktop/src/tokens.css`, `apps/desktop/src/themes/openagent/openagentTheme.ts`, and the components: zero shadows/gradients/glass, 0–2px radii, 4/8px spacing, exact widths, Vermilion usage limited to active rules and destructive actions, and no truncation or horizontal page scroll.
- [X] T044 Add regression tests for any polish fixes to `apps/desktop/test/workbench-layout.test.tsx` and the relevant story test file; keep the offline suite deterministic.
- [X] T045 Run the full offline gate from `apps/desktop`: `bun run typecheck`, repository `bun run lint`, `bun test`, and `bun run build`; fix all failures before proceeding.
- [X] T046 Execute the §4–§5 manual pass in `specs/005-swiss-workbench-ui/quickstart.md` at exactly 1280×720 and 1440×900, plus the browser-preview zero-call check; record pass/fail for every item.
- [X] T047 Final scope audit: confirm `git diff --stat` shows no changes under `packages/ai`, `apps/sidecar`, or `apps/desktop/src-tauri`; confirm zero `@openagent/ai` imports, zero dark-mode/theme controls, and zero out-of-scope placeholder UI.

**Checkpoint**: Feature is complete, verified offline, and manually accepted at both viewports.

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: No dependencies; T001 must precede T002/T003, while T004/T005 can run immediately.
- **Foundational (Phase 2)**: Depends on Setup; T006 depends on T001, T007 is independent; blocks all stories.
- **US1 (Phase 3)**: Depends on Foundational; first deliverable slice.
- **US2 (Phase 4)**: Depends on US1 because it extends the App shell and shared Chat catalog/selection state.
- **US3 (Phase 5)**: Depends on US2 because it extends the Settings detail pane and provider list.
- **US4 (Phase 6)**: Depends on US2; shares `SettingsModelsTab.tsx` and `provider-ui.test.tsx`, so run after US3 or serialize edits.
- **US5 (Phase 7)**: Depends on US2; touches `PluginsPanel.tsx`, `SettingsView.tsx`, and App provider reload, so run after US3/US4 or serialize shared files.
- **US6 (Phase 8)**: Depends on US2; can run in parallel with US3–US5 only if `SettingsView.tsx`, `App.tsx`, and `provider-ui.test.tsx` edits are coordinated.
- **Polish (Phase 9)**: Depends on all desired stories.

### User Story Dependencies

- **US1 (P1)**: No story dependencies; MVP chat slice.
- **US2 (P1)**: Depends on US1 for shared Chat state and the two-surface App shell.
- **US3 (P2)**: Depends on US2 for the Settings detail pane and provider list.
- **US4 (P2)**: Depends on US2 for the model list; can follow US3.
- **US5 (P2)**: Depends on US2 for the provider list and App reload path.
- **US6 (P3)**: Depends on US1/US2 for the App shell and Settings rail.

### Within Each User Story

- Tests are written first and must fail before implementation.
- Shared hook/state before view wiring.
- Components before App integration.
- Story validation before moving to the next priority.

### Parallel Opportunities

- Setup: T002, T003, T004, T005 can run in parallel after T001.
- Foundational: T006 and T007 can run in parallel.
- US1 tests: T008, T009, T010 can run in parallel (different files).
- US1 components: T012, T013, T014 can run in parallel after T011.
- US2 tests: T018 and T019 can run in parallel.
- US2 components: T020 and T021 can run in parallel; T022 follows T021.
- US3–US6: limited by shared `SettingsModelsTab.tsx`, `SettingsView.tsx`, `App.tsx`, and `provider-ui.test.tsx`; parallelize only across disjoint files or coordinate edits.

---

## Parallel Example: User Story 1

```bash
# Write the US1 tests together (they must fail first):
Task: "Create apps/desktop/test/chat-session.test.tsx"
Task: "Update apps/desktop/test/chat-streaming.test.tsx"
Task: "Extend apps/desktop/test/workbench-layout.test.tsx with Chat assertions"

# Build the independent US1 components together after chat-session.ts:
Task: "Rewrite apps/desktop/src/components/Sidebar.tsx"
Task: "Rewrite apps/desktop/src/components/ChatView.tsx"
Task: "Create apps/desktop/src/components/ComposerModelPicker.tsx"

# Then wire the shared shell:
Task: "Rewrite apps/desktop/src/components/ChatPanel.tsx"
Task: "Rewrite apps/desktop/src/App.tsx"
```

## Parallel Example: User Story 2

```bash
# Tests in parallel:
Task: "Extend apps/desktop/test/provider-ui.test.tsx with provider configuration flows"
Task: "Extend apps/desktop/test/workbench-layout.test.tsx with Settings columns"

# Independent modules in parallel:
Task: "Create apps/desktop/src/provider-aliases.ts"
Task: "Rewrite apps/desktop/src/components/SettingsView.tsx"

# Then the shared detail pane and App integration:
Task: "Rewrite apps/desktop/src/components/SettingsModelsTab.tsx"
Task: "Extend apps/desktop/src/App.tsx for aliases, catalogs, and selection"
```

## Parallel Example: User Stories 3–6

```bash
# US3 and US4 are intentionally serial: each implementation task spans the
# shared SettingsModelsTab.tsx plus provider-ui.test.tsx. Write tests first.

# US5 can split across disjoint files after its test task:
Task: "Rewrite apps/desktop/src/components/PluginsPanel.tsx"
Task: "Wire plugin reload and Chat reconciliation in apps/desktop/src/App.tsx and SettingsView.tsx"

# US6 can split across disjoint files after its test task:
Task: "Create apps/desktop/src/components/SettingsSidecarTab.tsx"
Task: "Wire the tab and restart recovery in apps/desktop/src/components/SettingsView.tsx and App.tsx"
```

---

## Implementation Strategy

### MVP First (US1 + US2)

1. Complete Phase 1: Setup.
2. Complete Phase 2: Foundational.
3. Complete Phase 3 (US1): Chat shell, streaming, composer picker, session preservation.
4. **STOP and VALIDATE**: run the US1 suites and demo the chat surface.
5. Complete Phase 4 (US2): Settings Workbench, alias, save/fetch, shared models.
6. **STOP and VALIDATE**: configure → fetch → return → stream with no reload (SC-002). This is the end-to-end MVP; both P1 stories are required for first-run value.

### Incremental Delivery

1. Setup + Foundational → design system and test harness ready.
2. US1 → test independently → demo Chat.
3. US2 → test independently → demo provider setup to first stream.
4. US3 → test independently → demo OAuth/Device flows.
5. US4 → test independently → demo provenance/refresh/fallback.
6. US5 → test independently → demo plugin registration/removal.
7. US6 → test independently → demo runtime recovery and preview safety.
8. Polish → full offline gate and manual acceptance.

### Parallel Team Strategy

With multiple developers after US2:

- Developer A: US3 auth flows in `SettingsModelsTab.tsx`.
- Developer B: US4 provenance/refresh in `model-catalogs.ts` and the model list section.
- Developer C: US5 plugins in `PluginsPanel.tsx`.
- Developer D: US6 sidecar in `SettingsSidecarTab.tsx` and App restart handling.
- Coordinate edits to `SettingsView.tsx`, `App.tsx`, and `provider-ui.test.tsx`; otherwise serialize those files.

---

## Notes

- `[P]` means different files and no dependency on incomplete work; shared-file tasks are intentionally not marked parallel.
- `[US#]` maps each task to the spec's user stories for traceability.
- Tests must fail before implementation and pass with mocked IPC/HTTP/SSE only; no live provider keys.
- Commit after each task or logical group; stop at each checkpoint to validate independently.
- Never modify `packages/ai`, `apps/sidecar`, or `apps/desktop/src-tauri`; never add dark mode, provider lists in Chat, duplicate provider actions, or out-of-scope placeholder UI.
- Field constraints are cited from `data-model.md`; do not duplicate or contradict them in implementation.
