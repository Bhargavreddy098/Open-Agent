> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.

# Feature Specification: Swiss Modernist Desktop Workbench UI

**Feature Branch**: `005-swiss-workbench-ui`

**Created**: 2026-12-08

**Status**: Draft

**Input**: User description: "Build the OpenAgent Desktop frontend workbench in `apps/desktop` using a Swiss Modernist (International Typographic Style) daylight-only design system, strictly scoped to capabilities already implemented in Features 001–004: sidecar lifecycle health and restart, streaming chat with SSE/abort/errors/usage, provider authentication (API key, OAuth 2.0 PKCE, Device Code), dynamic model discovery with provenance, and the provider plugin registry. Do not touch `packages/ai`, break sidecar contracts, add dark mode, or add placeholder UI for unimplemented features."

## Clarifications

### Session 2026-12-08

- Q: The existing provider contract has no rename capability. What should the `Provider Name` field in the provider detail pane do? → A: It is an editable display alias persisted locally by the frontend across app restarts; it never changes the canonical provider identifier or sidecar data.
- Q: When the user opens Settings during an active conversation or stream, what should happen to the in-memory Chat session? → A: Preserve the transcript, selection, token usage, and in-flight response; the stream continues while Settings is open and reattaches cleanly when Chat returns.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Focused Chat Workspace with Live Streaming (Priority: P1)

As a desktop user, I want a calm, focused chat workspace where I can start a new in-memory conversation, see the active provider and model, choose a model from the composer, send prompts, watch responses stream in, and stop generation, so that I can use connected models without a crowded or clipped interface.

**Why this priority**: Chat is the primary destination of the product and the final step of every provider setup journey; without a clear, resilient chat surface, the rest of the workbench has no payoff.

**Independent Test**: Can be fully tested offline with mocked desktop IPC and mocked SSE streams by starting a new chat, selecting a model from the composer picker, sending prompts, observing incremental text and token usage, stopping a response, triggering a structured error, and verifying that no provider list or duplicate provider action appears in the chat sidebar or top bar.

**Acceptance Scenarios**:

1. **Given** the desktop app is open in the Chat Workspace, **When** it renders, **Then** a `232px` collapsible left sidebar shows the `OpenAgent` wordmark, a `+ New Chat` action with a quiet `In-memory session` note, no provider list, and a single full-width `Settings` trigger with a right-aligned live sidecar status dot.
2. **Given** the Chat Workspace is visible, **When** a provider and model are ready, **Then** a minimal `48px` top bar shows the sidebar toggle, the active `provider / model` specification chip, and a token usage counter when usage is available, with no duplicate Providers button.
3. **Given** a ready model, **When** the user opens the composer model picker, **Then** the picker opens upward, is searchable, groups models by connected provider, identifies the active model, and selecting a model updates the specification chip and the target of subsequent requests.
4. **Given** a prompt is submitted, **When** the response streams, **Then** text deltas render in arrival order inside a centered reading column no wider than `768px`, Markdown is legible, code blocks use monospace type and expose a Copy action, and token usage appears when the finish event reports it.
5. **Given** an active response, **When** the user presses the `Stop` control or `Esc`, starts a new chat, or the application unmounts, **Then** the active request is aborted promptly, stale chunks are discarded, and controls return to an idle state.
6. **Given** no provider or model is ready, **When** the Chat Workspace is empty, **Then** the empty state explains the prerequisite and routes directly to `Settings → Models`, and the composer is disabled rather than silently failing.

---

### User Story 2 - Configure a Provider and Import Models into Chat (Priority: P1)

As a desktop user, I want a full-page settings workbench where I can select a provider, see and edit its name, base URL, and API key, save the configuration, and immediately use the discovered models in chat, so that I can go from first launch to a streaming conversation without restarting the app or hunting through hidden panels.

**Why this priority**: Provider setup is the gateway to every useful outcome; the acceptance-critical flow is configure → save and fetch → auto-import → first streamed reply.

**Independent Test**: Can be fully tested offline with mocked provider/model endpoints by opening Settings from the sidebar and the keyboard shortcut, verifying that Chat is no longer present in the layout, selecting a provider, filling the visible fields, saving, confirming discovered models reach the shared Chat selector, and returning to Chat to stream with the selected model.

**Acceptance Scenarios**:

1. **Given** the Chat Workspace is visible, **When** the user activates `Settings` or presses `Ctrl+,` (`⌘,` on macOS), **Then** Chat is removed from the visible layout and accessibility tree, the full-page Settings Workbench replaces it with no composer clipping or overlay, and returning to Chat restores the transcript, selection, usage, and any in-flight response.
2. **Given** the Settings Workbench is open on `Models`, **When** it renders, **Then** it uses a two-column layout: a `220px` settings rail and a fluid detail pane whose form grid is capped at `640px` with an inline `Provider` `Selector` dropdown at the top; before any manual selection it automatically selects the first connected provider (or the first provider when none is connected), and subsequent refreshes preserve any manual selection.
3. **Given** a provider is selected, **When** its detail pane renders, **Then** the authentication switcher shows only modes supported by that provider, and `Provider Name` and `Base URL` are always directly visible; `API Key` is directly visible whenever API key authentication is available, all without an accordion; the API key is masked with an icon-only reveal toggle, and no value is truncated at `1280×720` or `1440×900`.
4. **Given** a provider with a valid API key and base URL, **When** the user activates `Save & Fetch Models`, **Then** the configuration and credential are saved through the existing provider capabilities, models are refreshed immediately, the shared Chat model state updates without a page reload, and the first fetched model is auto-selected only if Chat has no active model.
5. **Given** discovered models are listed, **When** the user inspects them, **Then** each model ID is shown in monospace with a provenance tag of `Live`, `Cached`, or `Static fallback`; a manual refresh action forces discovery, and `Use in Chat` returns to Chat with that model selected.
6. **Given** a connected provider, **When** the user disconnects it, **Then** stored credentials are removed, its cached models are cleared, its status returns to disconnected, and Chat no longer targets an unavailable provider.
7. **Given** a provider was given an edited display name, **When** the app restarts, **Then** the edited name is restored from local persistence while the provider's canonical identifier, connection state, and credentials remain unchanged.

---

### User Story 3 - Authenticate with OAuth 2.0 PKCE and Device Code (Priority: P2)

As a desktop user, I want to authenticate OAuth-only providers through a browser flow or a device code, see live progress and verification details, and cancel safely at any point, so that I can connect enterprise or token-based providers without leaving the app or exposing credentials.

**Why this priority**: API keys alone do not cover all supported providers; browser and device flows complete the authentication matrix already implemented in the sidecar.

**Independent Test**: Can be fully tested offline with mocked authorization, token, and device endpoints plus a mocked external-URL bridge by starting PKCE and Device Code flows, verifying that only supported methods appear, that the browser URL is opened externally, that codes and polling progress render, that success updates the provider selector and models, and that cancellation cancels the backend flow and restores the prior state.

**Acceptance Scenarios**:

1. **Given** a provider supports multiple authentication modes, **When** the user changes the method, **Then** only API key, OAuth 2.0 PKCE, and Device Code modes that the provider actually supports are offered.
2. **Given** OAuth 2.0 PKCE is selected, **When** the user starts authentication, **Then** the flow starts, the verification URL is opened in the system browser through the safe external-URL capability, progress is visible in the detail pane, and completion updates the provider status and fetches its models.
3. **Given** Device Code is selected, **When** the user starts authentication, **Then** the verification URL and user code are displayed in monospace, polling respects the issued interval, and `Cancel` aborts the flow and restores the provider to its prior state.
4. **Given** an authentication flow fails, expires, or cannot open a browser, **When** the failure is surfaced, **Then** the user sees an actionable message in the detail pane, the provider does not appear connected, and no access or refresh token is displayed.

---

### User Story 4 - Trust and Refresh Model Provenance (Priority: P2)

As a desktop user, I want to know whether a model list is live, cached, or a static fallback, and I want a manual refresh that always tries the provider, so that I can make an informed model choice even when discovery is degraded.

**Why this priority**: Model lists change frequently and discovery can fail; provenance and fallback behavior are the difference between a trustworthy selector and a stale one.

**Independent Test**: Can be fully tested offline by returning remote, cached, and static-fallback catalogs from mocked endpoints, forcing refresh, simulating discovery failure, and confirming that the provenance label, warning, and model availability behave correctly.

**Acceptance Scenarios**:

1. **Given** a model catalog is displayed, **When** it renders, **Then** exactly one provenance tag is visible: `Live` for a fresh remote result, `Cached` for a cache hit, or `Static fallback` for the fallback list.
2. **Given** a catalog, **When** the user activates manual refresh, **Then** a fresh remote discovery is attempted regardless of cache age and the resulting provenance reflects the outcome.
3. **Given** remote discovery fails, **When** static fallback models are available, **Then** those models remain listed and usable with a non-blocking warning rather than an empty or broken pane.
4. **Given** a provider is disconnected, **When** the provider selector or detail pane updates, **Then** its stale model catalog is no longer presented as usable in Chat.

---

### User Story 5 - Manage Provider Plugins (Priority: P2)

As a developer or power user, I want to view registered provider plugins in a clean table, register a compatible endpoint inline, and remove plugins, so that I can extend provider access without editing code or leaving the app.

**Why this priority**: The plugin registry is already implemented in the sidecar and unlocks custom gateways, but it is only useful if it can be operated safely from the workbench.

**Independent Test**: Can be fully tested offline with a mocked plugin registry by opening the Plugins tab, registering a compatible endpoint through the inline form, confirming it appears in the table and Models `Provider` selector, and removing it.

**Acceptance Scenarios**:

1. **Given** the Plugins tab is open, **When** plugins exist, **Then** a clean tabular list shows each plugin's name, monospace identifier, compatibility kind, supported authentication modes, discovery capability, and initialized state.
2. **Given** no plugins exist, **When** the tab renders, **Then** an empty state appears with an inline registration form instead of a dead end.
3. **Given** a valid inline registration, **When** the user submits it, **Then** the plugin is registered, the table refreshes, the Models `Provider` selector includes the new plugin, and invalid or duplicate input produces an inline error.
4. **Given** a registered plugin, **When** the user removes it, **Then** the plugin is unloaded, the table refreshes, and its provider entry is no longer available in Chat; no arbitrary executable code can be entered anywhere in the form.

---

### User Story 6 - Diagnose and Recover the Sidecar Runtime (Priority: P3)

As a desktop user, I want to see the local runtime's health, transport, errors, and restart action in one place, so that I can recover from a stalled or failed sidecar without restarting the whole application.

**Why this priority**: Runtime recovery supports every other flow and is already exposed by the desktop shell; it is lower priority because it is a recovery path rather than a daily action.

**Independent Test**: Can be fully tested offline with mocked IPC states by opening the Sidecar tab in starting, ready, restarting, stopped, and error states, verifying labels and diagnostics, invoking restart, and confirming that the browser-preview state performs no IPC or HTTP calls.

**Acceptance Scenarios**:

1. **Given** the Sidecar tab is open, **When** the runtime is healthy, **Then** it shows a ready status, the loopback endpoint, the local HTTP/SSE transport, and the restart count in a clean diagnostics table.
2. **Given** the runtime is starting, restarting, stopped, or in error, **When** the tab renders, **Then** the status is stated in text as well as a colored dot, and any formatted error details are readable.
3. **Given** the runtime is available, **When** the user activates `Restart Sidecar`, **Then** the restart runs once at a time, the status and connection refresh, and the Chat Workspace becomes ready without an app reload.
4. **Given** the app is running outside the Tauri desktop runtime, **When** the Sidecar tab opens, **Then** a browser-preview notice explains that native controls are unavailable, restart is disabled, and no IPC or HTTP request is attempted.

---

### Edge Cases

- What happens when the sidecar is still `starting` or has failed while the user opens Settings? The workbench must remain navigable, clearly mark unavailable actions, and offer restart/retry without crashing or showing stale ready states.
- What happens when `Save & Fetch Models` is activated twice or a refresh is already in flight? Duplicate submissions must be suppressed, and the pane must not race between old and new catalogs.
- What happens when discovery returns zero models? The pane must show an explicit empty state and must not auto-select a nonexistent model.
- What happens when Chat already has an active model and the user fetches models for another provider? The active selection must not be stolen; only a chat with no active model receives the first fetched model.
- What happens when the active provider is disconnected while selected in Chat? Chat must fall back to another connected provider/model if available, or return to the model-required empty state; it must never stream to a disconnected provider.
- What happens when a provider is in `expired` state? The `Provider` selector and detail pane must show the expired state and prompt re-authentication instead of offering a normal chat selection.
- What happens when the user opens Settings during an active conversation or stream? The transcript, selection, usage, and in-flight response must continue in memory, be absent from the Settings surface, and reattach cleanly when Chat returns; navigation alone must not reset the session or abort the stream.
- What happens when a provider display alias is edited, cleared, or belongs to a provider that is temporarily absent? The alias persists across restarts keyed to the canonical provider identity, clearing it restores the canonical name, and an orphaned alias is ignored until its provider returns.
- What happens when local alias storage is unavailable or corrupted? The workbench must fall back to canonical provider names without blocking provider setup or losing connection state.
- What happens when provider IDs, model IDs, base URLs, or verification URLs are longer than their containers? Values must wrap or scroll inside their pane; buttons and inputs must never clip or ellipsize their content, and the page must not scroll horizontally.
- What happens when an OAuth or Device Code flow finishes after the user has navigated away from that provider? App-level per-provider auth tracking completes polling and updates shared connection/model state once without duplicate flows or background polling leaks.
- What happens when a malformed or failed stream event arrives? The assistant message must end with a structured, readable error, the stream must stop cleanly, and the app must remain usable.
- What happens when the UI runs in a plain browser preview with no Tauri runtime? All native controls must be disabled with a clear notice, and no IPC or HTTP request may be attempted.

## Requirements *(mandatory)*

### View Architecture

- **FR-001**: The app MUST present exactly two top-level surfaces: the Chat Workspace and the full-page Settings Workbench. Exactly one surface may be present in the visible layout and accessibility tree at a time; opening Settings MUST remove Chat from the layout so the composer can never be clipped or overlaid, and returning MUST restore Chat.
- **FR-002**: Opening and closing Settings MUST preserve the in-memory transcript, draft prompt, active provider/model selection, token usage, and any in-flight response. An active stream MUST continue while Settings is open and reattach cleanly when Chat returns; navigation alone MUST NOT reset the session or abort the response. `New Chat` remains the explicit action that clears the session.
- **FR-003**: Global keyboard shortcuts MUST be OS-aware: `Ctrl+,` on Windows/Linux and `⌘,` on macOS toggles Settings; `Esc` returns to Chat from Settings; in Chat, `Esc` stops an active response. Shortcuts MUST NOT fire while text composition is in progress, and displayed keycaps MUST match the operating system.

### Chat Workspace

- **FR-004**: The Chat Workspace MUST use a two-column layout with a `232px` collapsible left sidebar. The sidebar MUST contain the `OpenAgent` wordmark, a `+ New Chat` action, a quiet `In-memory session` note, no provider list, and a single full-width `Settings` trigger in the footer with a right-aligned live sidecar status dot.
- **FR-005**: Chat MUST have a minimal `48px` top bar containing a sidebar toggle, the active `provider / model` specification chip, and a token usage counter when usage is available. It MUST NOT contain a duplicate Providers button.
- **FR-006**: Chat responses MUST render in a centered reading column no wider than `768px`, with legible Markdown, monospace code blocks, and a Copy action for code. The empty state MUST be clean and MUST route to `Settings → Models` when no provider or model is ready.
- **FR-007**: The composer MUST be anchored at the bottom, enclosed by a `1px` hairline border, and MUST contain an upward-opening searchable model picker grouped by connected provider, an active-model indicator, and a `Send` / `Stop` control. `Enter` sends, `Shift+Enter` inserts a newline, and the composer MUST be disabled when no model or runtime is ready.
- **FR-008**: Streaming MUST render text deltas incrementally and in order, display structured errors inside the affected assistant message, display token usage when the finish event reports it, forward multi-turn message history when available, and abort the underlying request promptly on `Stop`, `Esc`, new chat, or unmount. The UI layer MUST contain zero AI SDK imports.
- **FR-009**: `New Chat` MUST clear the in-memory conversation, draft, usage, and errors; abort any active stream; and return to the empty state while retaining the current provider/model selection.

### Settings Workbench

- **FR-010**: The Settings Workbench MUST use a calibrated two-column layout across `Models`, `Plugins`, and `Sidecar`: a `220px` settings rail and a fluid detail/configuration pane whose `Models` form grid (including its top `Provider` dropdown `Selector`) is capped at `640px`.
- **FR-011**: The settings rail MUST contain a `Back to Chat` action with an `Esc` keycap and a vertical navigation list for `Models`, `Plugins`, and `Sidecar`. The active item MUST be marked by a crisp Vermilion left accent rule rather than a heavy solid dark bar.
- **FR-012**: The `Models` inline `Provider` selector MUST list built-in, compatible, and plugin providers with their connection state and fetched model availability, while failed provider discovery renders a distinct error `Banner` with a `Retry` action. On initial entry before manual selection it MUST automatically select the first connected provider (or the first provider when none is connected) so the detail pane is never stranded empty, and subsequent refreshes MUST preserve manual selection.
- **FR-013**: The detail pane MUST show an authentication switcher limited to the provider's supported modes. `Provider Name` and `Base URL` MUST be directly visible, and `API Key` MUST be directly visible whenever API key authentication is available, never hidden in an accordion. The API key MUST be masked with a crisp icon-only reveal toggle, and the Base URL and provider identifier MUST use tabular monospace type.
- **FR-014**: `Save & Fetch Models` MUST be the primary action that saves the provider configuration and credentials through existing capabilities and immediately refreshes models. On success, it MUST indicate that the credential is stored in the operating system vault without revealing it, and discovered models MUST populate the shared top-level Chat state without a reload; the first fetched model MUST be auto-selected only when Chat has no active model. Errors MUST be inline, actionable, and must not add invalid credentials.
- **FR-015**: `Provider Name` MUST be an editable display alias scoped to the canonical provider identity and persisted locally by the frontend across app restarts. Editing or clearing it MUST NOT change the provider identifier, credentials, connection state, or any sidecar data; clearing it MUST restore the canonical name. If local persistence is unavailable or unreadable, the workbench MUST fall back to canonical names without blocking setup.
- **FR-016**: The model list MUST show monospace model IDs, a provenance tag of `Live`, `Cached`, or `Static fallback`, a manual refresh action, and a `Use in Chat` action that selects the model and returns to Chat. Loading, empty, error, and fallback-warning states MUST be explicit.
- **FR-017**: Disconnecting a provider MUST confirm the destructive action, remove the stored credential, clear its cached models, reset its status, and leave Chat in a safe state that never targets the disconnected provider.
- **FR-018**: Authentication flows MUST support whichever of API key, OAuth 2.0 PKCE, and Device Code the provider declares. PKCE MUST open a verified HTTPS authorization URL through the safe external-URL capability and show progress; Device Code MUST show the user code and verification URL in monospace, poll at the issued interval, and offer explicit cancellation (calling the sidecar OAuth cancel endpoint for active OAuth/Device flows). Success MUST update the provider selector and fetch models; cancellation MUST restore the prior state; active flows MUST survive navigation at App level without exposing raw tokens or secrets.
- **FR-019**: The `Plugins` tab MUST show a clean tabular list of registered plugins with name, monospace identifier, compatibility kind, supported authentication modes, discovery capability, and initialized state. It MUST provide an inline registration form for declarative compatible endpoints and a remove action; it MUST reject invalid or duplicate input and MUST NOT accept executable code.
- **FR-020**: The `Sidecar` tab MUST show a clean runtime diagnostics table with lifecycle status, loopback endpoint when available, local transport mode, restart count, and formatted error details, plus a `Restart Sidecar` action. Restart MUST be serialized and disabled while unavailable. Outside the Tauri runtime it MUST show a browser-preview notice and disable native actions.

### Visual & Interaction Standards

- **FR-021**: The design system MUST be daylight-only Swiss Modernist. The primary canvas MUST be stark white (`#FFFFFF`), secondary panes quiet alabaster (`#F6F6F6`), and structural hairlines `1px` (`#E4E4E7`). The UI MUST use zero drop shadows, zero glassmorphism, zero gradients, and sharp geometry with a `0px–2px` border radius.
- **FR-022**: Primary content MUST use graphite/black ink (`#09090B`), secondary labels neutral mid-grey (`#52525B`), and metadata muted grey (`#71717A`). Swiss Signal Vermilion (`#D92D20`) MUST be used sparingly for active section indicator rules and destructive/stop actions only. Emerald and amber MUST be reserved for live connection and sidecar health status dots.
- **FR-023**: Typography MUST use a grotesque sans for UI headings and body copy with sentence-case section labels and no loud all-caps tracking. Tabular monospace MUST be used for provider slugs, base URLs, model IDs, verification codes, token counts, and OS-aware keyboard keycaps (`Ctrl+,` on Windows/Linux, `⌘,` on macOS, `Esc`).
- **FR-024**: Layout MUST follow a strict `4px/8px` spacing grid with left-aligned asymmetric discipline. At `1280×720` and `1440×900`, no button label or input value may be truncated, no fixed column may collapse, and no horizontal page scrolling may occur; long technical values must wrap or scroll within their own pane.
- **FR-025**: The interface MUST be keyboard operable with visible focus, semantic landmarks, labelled inputs, and status communicated by text as well as color. Streaming updates and errors MUST be discoverable to assistive technology without stealing focus.
- **FR-026**: All interactive controls MUST come from the approved component system and theme tokens; hand-rolled controls, competing component libraries, and ad-hoc global CSS are forbidden. Layout utilities may be used only for grid, flex, spacing, and light overrides on approved components.

### Security, Resilience & Scope

- **FR-027**: In a plain browser preview without the Tauri runtime, the UI MUST show a clear notice, disable native controls, display an offline sidecar state, and make zero IPC or HTTP requests.
- **FR-028**: Rendering faults MUST be isolated by an error boundary with a recovery action. All async work MUST clean up timers, listeners, readers, and abort controllers; failures in discovery, streaming, authentication, plugins, or restart MUST produce readable states without uncaught rejections.
- **FR-029**: The feature MUST NOT modify `packages/ai`, add or change sidecar API contracts, or add UI for MCP, SQLite history, routing policies, multi-agent orchestration, permissions, compaction, or other unimplemented capabilities. Dark mode, theme toggles, provider lists in the chat sidebar, and duplicate provider actions are explicitly forbidden.
- **FR-030**: Offline deterministic verification MUST cover every flow in this specification with mocked IPC, HTTP, and SSE inputs, including `1280×720` and `1440×900` layout checks, and the frontend MUST typecheck, lint, and build with zero `@openagent/ai` imports.

### Key Entities

- **Chat Session State**: The in-memory conversation, draft prompt, active provider/model selection, token usage, stream status, and structured error for the current session.
- **View State**: The active top-level surface (Chat or Settings), active settings tab (`Models`, `Plugins`, `Sidecar`), selected provider, and sidebar/rail visibility.
- **Provider Roster Entry**: A provider's identifier, display name, source (built-in, compatible, or plugin), connection status, supported authentication modes, and fetched model count.
- **Provider Configuration Draft**: The transient form values for provider display name, base URL, authentication mode, and API key (cleared on submission).
- **Provider Display Alias**: A frontend-persisted, user-editable label keyed to a canonical provider identifier; it never changes provider identity, credentials, or runtime state.
- **Discovered Model Catalog**: The provider's model records plus fetch time, provenance (`Live`, `Cached`, `Static fallback`), and any non-fatal discovery warning.
- **Auth Flow Session**: The active authentication method, flow identifier, status, verification URL, user code, polling interval, expiry, and error for OAuth PKCE or Device Code.
- **Plugin Registry Entry**: A registered plugin's identifier, name, compatibility kind, supported authentication modes, discovery capability, and initialized state.
- **Sidecar Runtime Snapshot**: The lifecycle state, loopback endpoint, transport mode, restart count, last error, and browser-preview flag for the local runtime.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: At both `1280×720` and `1440×900`, 100% of primary action labels, input values, provider identifiers, and model identifiers are fully readable with zero truncation, zero horizontal page scrolling, and zero composer clipping when switching to Settings.
- **SC-002**: A user can configure a provider with a name, base URL, and API key, save and fetch models, have the first model auto-selected when no model was active, and receive a streamed reply in one uninterrupted session with no app or sidecar restart.
- **SC-003**: 100% of streamed responses render deltas in order, show usage when reported, and stop within `1 second` of `Stop` or `Esc`; 100% of stream, discovery, authentication, plugin, and runtime failures produce a readable, structured state.
- **SC-004**: 100% of model catalogs display exactly one provenance tag; every manual refresh attempts a live discovery; and a discovery failure still leaves at least one static fallback model selectable.
- **SC-005**: 100% of OAuth PKCE and Device Code flows can be cancelled from the detail pane, every external browser launch targets `https`, and zero raw secrets or tokens are displayed or retained in UI state.
- **SC-006**: 0 instances of Chat and Settings appearing simultaneously, 0 provider lists in the chat sidebar, and 0 duplicate provider actions in the chat top bar.
- **SC-007**: 0 placeholder controls or navigation entries for out-of-scope capabilities, 0 dark-mode or theme-toggle controls, and 0 changes to the AI runtime or existing local service contracts.
- **SC-008**: The offline verification suite passes with zero live provider keys, and frontend typecheck, lint, and production build complete with zero errors and zero presentation-layer dependencies on the AI runtime.
- **SC-009**: An edited provider display name survives an app restart and never changes the provider's canonical identifier, connection state, or credentials; if local alias storage fails, canonical names appear and provider setup still completes.

## Assumptions

- This feature builds on Features 001–004 and consumes their existing capabilities exactly as implemented; no new sidecar endpoints, fields, or contract changes are introduced.
- The mandated component system and theme-token mechanism can express the required sharp geometry, hairlines, palette, typography, and spacing; a customization escape hatch is used only where props or tokens cannot meet the requirement.
- `Provider Name` is a frontend-persisted display alias keyed to the canonical provider identifier. It is non-secret, survives app restarts, and never alters provider identity, credentials, or sidecar state; clearing it restores the canonical name.
- Opening Settings preserves the Chat session and keeps an in-flight response running in memory; `New Chat` remains the only action that intentionally clears the conversation.
- The desktop acceptance targets are `1280×720` and `1440×900`; smaller window sizes must remain usable but are not pixel-certified.
- Sidecar internal states map to user-facing labels such as `Starting`, `Ready`, `Restarting`, `Stopped`, and `Error`; the display uses sentence case rather than all-caps styling.
- `Live` provenance corresponds to a fresh remote discovery, `Cached` to a cache hit, and `Static fallback` to the provider's known default models.
- Provider model counts reflect the catalogs already loaded by the workbench; a provider with no loaded catalog shows a neutral or zero count rather than triggering background work on its own.
- Chat history remains in memory only; persistent conversation storage is out of scope.
- The application remains light-only; the operating system's dark mode preference does not change the interface.
- Declarative HTTP registration is the only plugin authoring path exposed in the UI; arbitrary scripts, code evaluation, MCP configuration, and multi-agent settings are out of scope.
