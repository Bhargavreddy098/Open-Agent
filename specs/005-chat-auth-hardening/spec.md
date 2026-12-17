> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.

# Feature Specification: Chat Stream Reliability, Credential Origin Security, OAuth Cancellation, App-Level Auth/Catalog Hardening, and UI Contract Alignment

**Feature Branch**: `005-chat-auth-hardening`

**Created**: 2026-12-08

**Status**: Draft

**Input**: User description: "Implement Feature 05: Chat Stream Reliability, Credential Origin Security, OAuth Cancellation, App-Level Auth/Catalog Hardening, and UI Contract Alignment (`005-chat-auth-hardening`) aligned with `.specify/memory/constitution.md` (including Astryx `@astryxdesign/core/*` exclusive UI rules) and building on Features 01–04."

## Clarifications

### Session 2026-12-08

- Q: When an OAuth PKCE or Device Code authentication flow is already running for one provider and the user switches to a different provider in Settings, how should the app manage active authentication sessions? → A: Track active auth sessions per provider (`providerId`), allowing independent polling and cancellation per provider.
- Q: When a chat stream request targets an authenticated stored provider connection, should every per-request endpoint URL override (`baseURL`) be rejected with `400`, or only one that differs from the stored connection's registered endpoint? → A: Reject any per-request `baseURL` on stored connections with `400`, even if it matches the stored URL.
- Q: When loading the provider roster from the local runtime fails, where should the distinct error message and Retry control appear? → A: Surface the load error and Retry action in both the Chat empty state and Settings → Models.
- Q: While a chat response stream is actively generating, how should the composer model picker behave? → A: Disable the composer model picker while a response stream is active (until completion, error, or abort).
- Q: How should an assistant message display its immutable provider and model provenance in the chat transcript? → A: Render a quiet `provider / model` provenance caption on each assistant message from its immutable start-time metadata.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Reliable Chat Media-Type Delivery & Interrupted Stream Detection (Priority: P1)

As a desktop user sending prompts to standard and compatible AI providers, I want every chat request to be serialized with a valid, unambiguous JSON media type across both the desktop-to-runtime and runtime-to-provider boundaries, and I want unexpected stream drops to be reported clearly rather than silently appearing complete, so that chat messages actually succeed and partial responses are never mistaken for finished answers.

**Why this priority**: A media-type mismatch causes an immediate blocker preventing users from sending chat messages to compatible endpoints, and silently swallowing truncated streams leaves users believing an incomplete answer was complete.

**Independent Test**: Can be fully tested offline with mocked local runtime and upstream provider HTTP/SSE servers by sending UTF-8 chat payloads (including multibyte characters), asserting normalized single `Content-Type: application/json` headers at each boundary, and simulating clean stream completion, explicit stream errors, user-initiated aborts, missing terminal completion events, abrupt EOF, and network disconnects.

**Acceptance Scenarios**:

1. **Given** a connected standard or compatible provider endpoint that strictly validates request media types, **When** the user sends a chat prompt, **Then** both the desktop-to-runtime request and the runtime-to-upstream request transmit valid UTF-8 JSON with a normalized single `Content-Type: application/json` header and zero unsupported-media-type rejections.
2. **Given** an active chat response stream, **When** the stream closes unexpectedly due to abrupt EOF or a network disconnect without a terminal completion event (`finish`), without a prior structured stream error event, and without intentional user cancellation, **Then** the affected assistant message preserves any partial text received so far and surfaces an explicit `STREAM_INTERRUPTED` error instead of settling silently to idle.
3. **Given** an active chat response stream, **When** the user intentionally cancels the response (via Stop, `Esc`, New Chat, or session teardown), **Then** the stream terminates cleanly without surfacing an interruption error.

---

### User Story 2 - Credential Origin Security on Authenticated Chat Requests (Priority: P1)

As a security-conscious desktop user, I want my stored provider API keys and OAuth tokens to be sent exclusively to the registered origin of that stored provider connection, so that a per-request endpoint override can never redirect stored credentials to an unintended or attacker-controlled host.

**Why this priority**: Allowing a per-request endpoint override to take precedence when resolving stored vault credentials risks leaking sensitive API keys or OAuth tokens to an arbitrary destination.

**Independent Test**: Can be fully tested offline against the local runtime chat endpoint with a stored provider credential and an instrumented upstream mock server by sending a chat request that includes a per-request endpoint override (`baseURL`) and verifying the request is rejected immediately with a validation error before any credential lookup or outbound upstream call occurs.

**Acceptance Scenarios**:

1. **Given** a chat stream request targeting an authenticated stored provider connection, **When** the request includes a per-request endpoint URL override (`baseURL`), **Then** the local runtime rejects the request with a bad-request (`400`) validation error and performs zero outbound requests using stored credentials.
2. **Given** an authenticated stored provider connection with no per-request endpoint URL override, **When** a chat stream request is submitted, **Then** the runtime routes the request solely to the stored connection's configured endpoint URL and never accepts caller-supplied override precedence over stored credentials.

---

### User Story 3 - Safe OAuth Cancellation & Persistent App-Level Auth Tracking (Priority: P1)

As a desktop user authenticating a provider via OAuth 2.0 PKCE or Device Code, I want cancelling an authentication flow to invalidate the pending server-side flow immediately without wiping my existing stored credentials, and I want active authentication tracking to continue seamlessly if I navigate back to Chat or switch providers while Settings is open.

**Why this priority**: Stopping only client-side polling leaves callback listeners open and allows late browser callbacks to mutate provider state unexpectedly, while tying auth polling to a mounted Settings tab drops in-progress authentication whenever the user navigates back to Chat.

**Independent Test**: Can be fully tested offline with mocked authorization, token, device, and local runtime endpoints by starting OAuth PKCE and Device Code flows, navigating between Settings and Chat (and switching selected providers) while polling is active, returning to Settings to verify immediate state synchronization, and cancelling an active OAuth flow while verifying listener shutdown, late-callback rejection, preservation of existing vault secrets, and restoration of prior provider status.

**Acceptance Scenarios**:

1. **Given** an active OAuth PKCE flow for a provider, **When** the user cancels the flow from the desktop interface, **Then** the frontend calls the authenticated, origin-checked backend OAuth cancellation endpoint (`POST /v1/providers/:providerId/oauth/cancel` with optional `flowId`) rather than only stopping local polling or disconnecting the provider.
2. **Given** an OAuth cancellation request for an active flow, **When** the backend processes cancellation, **Then** it invalidates the pending flow/state, closes any active callback listener or waiter, prevents any late browser callback from persisting tokens or mutating provider state, preserves any previously stored vault credentials, and restores the provider's prior connection status.
3. **Given** an active OAuth PKCE or Device Code flow, **When** the user closes Settings (`Back to Chat`) or switches to another provider in Settings, **Then** app-level authentication session tracking and polling continue cleanly without leaks; when the user reopens Settings or returns to that provider, the pending flow resumes in the interface and reflects backend completion immediately.

---

### User Story 4 - Immutable Message Provenance, Mid-Stream Model Safety & Explicit Provider Load Retry (Priority: P1)

As a desktop user, I want every assistant message to permanently display the exact provider and model that generated it, I want the model selector protected from mid-stream confusion, and I want a backend provider-loading failure to show a clear error with a Retry action instead of pretending zero providers are connected.

**Why this priority**: Changing models mid-stream or losing track of which model produced a reply undermines user trust, and silently swallowing provider load failures misleads users into thinking their configured providers disappeared.

**Independent Test**: Can be fully tested offline in desktop UI tests by starting a chat stream, verifying the model picker is disabled until completion, error, or abort and the assistant message retains its start-time provenance metadata even if selection changes afterward, and by simulating a failed initial provider load and verifying distinct error feedback and successful recovery via Retry.

**Acceptance Scenarios**:

1. **Given** a prompt is submitted to start an assistant response, **When** the assistant message is created and rendered in the transcript, **Then** immutable request provenance (`providerId`, `modelId`, `requestId`, and `startedAt`) is recorded on that message at request start and rendered as a quiet `provider / model` provenance caption that remains invariant regardless of subsequent model selections.
2. **Given** an assistant response stream is active, **When** the user inspects the chat composer, **Then** the model picker is disabled until the stream completes, errors, or is aborted so selection changes cannot create ambiguity about which model is generating the current reply.
3. **Given** the application loads providers from the local runtime, **When** the request fails, **Then** the application records an explicit `error` load state with readable error details (distinct from `idle`, `loading`, and `success`) and renders distinct error feedback with a working Retry action in both the Chat empty state and Settings → Models rather than displaying a zero-connected-providers state.
4. **Given** a provider load error state, **When** the user activates Retry and the backend succeeds, **Then** the provider list populates cleanly and the error state clears.

---

### User Story 5 - Single-Flight Model Catalogs & Stale Request Isolation (Priority: P2)

As a desktop user refreshing or browsing provider model catalogs, I want concurrent catalog loads for the same provider to share one in-flight request, forced refreshes to supersede older requests cleanly, and stale responses arriving after supersession, provider disconnect, plugin removal, or sidecar restart to be ignored safely.

**Why this priority**: Overlapping catalog requests cause race conditions where older or invalidated model lists overwrite newer discovery results or resurrect models for disconnected or removed providers.

**Independent Test**: Can be fully tested offline by triggering concurrent catalog fetches for the same provider (verifying a single underlying request), triggering a forced refresh while an earlier request is pending (verifying the superseded request resolves without mutating state), and disconnecting a provider, removing a plugin, or bumping runtime generation before an in-flight catalog request settles.

**Acceptance Scenarios**:

1. **Given** a non-forced model catalog fetch is already in flight for a provider, **When** another non-forced caller requests that provider's catalog, **Then** both callers share the same in-flight request without issuing duplicate backend calls.
2. **Given** a catalog request is in flight for a provider, **When** a forced refresh is triggered, **Then** the forced refresh executes immediately and supersedes the earlier request rather than skipping.
3. **Given** a catalog request is superseded by a newer forced refresh, or the provider is disconnected, or the plugin is removed, or the local runtime restarts before the request completes, **When** the stale request settles, **Then** it discards its result without mutating catalog state and yields no catalog update.

---

### User Story 6 - Pure Alias Persistence, Stable Manual Selection & UI Contract Alignment (Priority: P2)

As a desktop user and product maintainer, I want provider display-name edits to persist safely with a non-blocking warning if local storage fails, I want my manual provider selection in Settings to stay intact across navigation, and I want the UI specification documents updated to reflect the intentional two-column Settings Models workbench with Provider Dropdown.

**Why this priority**: Side effects inside state updaters cause unpredictable persistence behavior, losing manual provider selection on Settings reopen creates jarring jumps, and documentation drift between the UI surface contract and the implemented workbench creates conflicting verification criteria.

**Independent Test**: Can be fully tested offline by verifying pure alias state updates paired with explicit persistence error surfacing when storage returns `false`, selecting a non-default provider in Settings, closing and reopening Settings to verify selection stability even when connected providers update, and reviewing the updated UI surface contract and companion specs against the two-column Settings layout.

**Acceptance Scenarios**:

1. **Given** the user edits or clears a provider display alias, **When** persistence runs outside the state updater and local storage fails, **Then** the in-memory state updates cleanly without side effects inside state updaters and the UI displays a non-blocking warning while keeping provider configuration usable.
2. **Given** the user manually selects a provider in Settings → Models, **When** the user closes Settings and reopens it (or connected providers refresh), **Then** the user's manual selection is preserved at the App-owned Settings level rather than resetting to the first connected provider.
3. **Given** the UI contract documentation for Feature 05, **When** updated by this feature, **Then** the UI surface contract (replacing the legacy `SET-L02` `220px` provider roster rule) and related specification, data-model, and acceptance documents accurately specify the intentional two-column Settings Models workbench with Provider Dropdown without reverting the interface to a three-column roster.

---

### Edge Cases

- What happens when an outbound HTTP request already carries a mixed-case `content-type` header or charset suffix alongside JSON serialization? Header normalization must yield a single canonical `Content-Type: application/json` header without duplicate header entries or malformed concatenation.
- What happens when a chat prompt contains multibyte UTF-8 characters (emoji, accented text, non-Latin scripts)? Payload encoding and media-type handling must preserve valid UTF-8 JSON across both desktop-to-runtime and runtime-to-upstream hops.
- What happens when a chat request sends a `baseURL` value that happens to match the stored connection's `baseURL` versus a different host? Any per-request `baseURL` override against an authenticated stored provider connection must be rejected with `400` so caller-supplied endpoint overrides are categorically disallowed on stored connections.
- What happens when `POST /v1/providers/:providerId/oauth/cancel` is called without a `flowId`, with an unknown or already-finished `flowId`, or from a disallowed `Origin` / without valid session auth? Unauthenticated or disallowed-origin requests must fail with `401`/`403`; cancelling without `flowId` cancels the active flow for that provider if one exists, while cancelling an already-settled or unknown flow must be safe/idempotent without mutating connected credentials.
- What happens when a user previously had a `connected` or `expired` OAuth provider, initiates re-authentication, and then cancels OAuth before completion? Cancellation must restore the provider's prior connection status (`connected` or `expired` or `disconnected`) and preserve existing stored vault credentials.
- What happens when a browser OAuth callback arrives *after* the user cancelled the flow? The invalidated state/listener must reject the late callback and must never write tokens to the vault or mark the provider connected.
- What happens when a stream closes immediately after the HTTP `200` SSE headers with zero `finish` and zero `error` events? The chat session must surface `STREAM_INTERRUPTED` even when zero partial text deltas arrived.
- What happens when a stream emits `event: error` and then closes without a `finish` event? The existing structured stream error must be preserved without appending a duplicate `STREAM_INTERRUPTED` error.
- What happens when a provider load fails initially while Settings is open or closed, and the user clicks Retry while the sidecar is still `starting` versus `ready`? The explicit `ProviderLoadStatus` transitions cleanly through `loading` to either `success` or `error` with updated diagnostics.
- What happens when a forced catalog refresh runs and finishes, and an older superseded request resolves afterward with either data or an error? Both stale resolution and stale rejection must be ignored without overwriting the newer catalog or flashing a stale error.

## Requirements *(mandatory)*

### Functional Requirements

#### Chat Media-Type & Stream Reliability
- **FR-001**: System MUST guarantee normalized, single `Content-Type: application/json` headers and valid UTF-8 JSON payloads on chat requests across both the desktop-to-sidecar and sidecar-to-upstream HTTP boundaries so compliant and strict `openaiCompatible` endpoints never reject valid chat requests with `HTTP 415 Unsupported Media Type`.
- **FR-002**: Chat session stream handling MUST track whether a terminal `finish` event was received for each request and distinguish intentional user cancellation from unexpected stream termination.
- **FR-003**: When a chat response stream terminates without a `finish` event, without a prior structured stream error event, and without intentional user cancellation (such as abrupt EOF or network disconnect), the session MUST preserve any partial assistant text received and surface an explicit `STREAM_INTERRUPTED` error instead of silently returning to idle.

#### Credential Origin Security
- **FR-004**: `POST /v1/chat/stream` MUST NOT allow request-level `baseURL` overrides to supersede stored provider credentials' configured `baseURL`.
- **FR-005**: When `POST /v1/chat/stream` targets an authenticated stored provider connection and includes any per-request `baseURL` field (even if equal to the stored endpoint URL), the local runtime MUST reject the request with `400` before resolving stored credentials or performing outbound provider requests.

#### OAuth Cancellation & App-Level Auth Tracking
- **FR-006**: The local runtime MUST expose an authenticated, Origin-checked `POST /v1/providers/:providerId/oauth/cancel` endpoint accepting an optional `flowId`.
- **FR-007**: Cancelling an OAuth flow via `POST /v1/providers/:providerId/oauth/cancel` MUST invalidate the pending flow/state, close any active callback waiter or listener, prevent late browser callbacks from persisting tokens or mutating provider state, preserve existing stored vault credentials, and restore the provider's prior connection status.
- **FR-008**: Desktop OAuth cancellation MUST invoke `POST /v1/providers/:providerId/oauth/cancel` rather than only stopping client-side polling or disconnecting the provider.
- **FR-009**: Active OAuth PKCE and Device Code flow state and polling MUST reside at the application root level and be tracked independently per provider (`providerId`) rather than inside a transient Settings tab component, so closing Settings or switching providers preserves active polling and allows independent tracking and cancellation per provider, while reopening Settings or returning to a provider immediately resumes displaying the active or newly completed flow state.

#### Message Provenance, Mid-Stream Safety & Provider Load State
- **FR-010**: Each assistant message MUST store immutable provenance metadata (`providerId`, `modelId`, `requestId`, `startedAt`) captured at request start and render a quiet `provider / model` provenance caption from that metadata so rendered message attribution always matches the provider and model that generated the response.
- **FR-011**: While a chat response stream is active, the composer model picker MUST be disabled until the stream completes, errors, or is aborted to prevent mid-stream model ambiguity.
- **FR-012**: Application provider loading MUST track an explicit `ProviderLoadStatus` (`"idle" | "loading" | "success" | "error"`) and stored error details rather than silently swallowing failures, and the UI MUST render distinct error feedback with a working Retry action in both the Chat empty state and Settings → Models when loading fails so failed backend loads are never confused with zero connected providers.

#### Model Catalog Concurrency & State Hygiene
- **FR-013**: Model catalog management MUST maintain per-provider active in-flight requests shared across concurrent non-forced callers, allow forced refresh requests to supersede older in-flight requests cleanly instead of skipping, and ignore stale completions or rejections (returning no update without mutating state) whenever a request resolves after supersession, provider disconnect, plugin removal, or sidecar restart.
- **FR-014**: Provider alias state updates MUST keep state updaters pure (performing storage writes outside updater callbacks), inspect the boolean persistence result, and surface a non-blocking warning in the UI if alias persistence fails.
- **FR-015**: Manual provider selection tracking in Settings MUST be owned at the application level so closing and reopening Settings preserves the user's selected provider and prevents automatic first-connected-provider selection from overriding an explicit manual choice.

#### UI Contract Alignment & Governance
- **FR-016**: All desktop UI additions or updates for error feedback, warnings, retry actions, and disabled stream controls MUST use the approved design system components and theme tokens exclusively, preserving zero AI SDK imports and zero raw secret storage in the presentation layer.
- **FR-017**: The UI surface contract (`ui-surface-contract.md`) and related Feature 05 specification, data-model, and acceptance artifacts MUST be updated—specifically replacing the `SET-L02` `220px` provider roster rule—to match the intentional two-column Settings Models workbench with Provider Dropdown without reverting the UI to a three-column roster.
- **FR-018**: Every new and updated behavior MUST be verified with deterministic offline tests across core AI, sidecar, and desktop packages alongside typecheck, lint (including design-system guardrails), unit tests, and desktop production build.

### Key Entities

- **Chat Stream Request**: A user-submitted chat request carrying provider, model, messages, and normalized UTF-8 JSON media-type headers, disallowed from overriding the endpoint origin of stored provider credentials.
- **Assistant Message Metadata**: Immutable provenance record (`providerId`, `modelId`, `requestId`, `startedAt`) bound to an assistant message at request start.
- **Provider Auth Session**: Application-level active authentication session keyed by `providerId`, tracking mode (`oauthPkce` or `deviceCode`), flow ID, status, verification details, polling lifecycle, and cancellation state across Settings navigation and provider switching.
- **OAuth Cancellation Result**: Backend outcome confirming invalidation of pending flow state, listener teardown, preservation of prior stored credentials, and restoration of prior provider connection status.
- **Provider Load Status**: Explicit lifecycle state (`"idle" | "loading" | "success" | "error"`) with associated error message and retry capability for initial and manual provider roster loading.
- **Model Catalog In-Flight Entry**: Per-provider active discovery promise and supersession/generation token ensuring single-flight deduplication and stale-response isolation.
- **Settings Selection State**: Application-owned record of the currently selected provider in Settings and whether the selection was made manually by the user.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of chat requests sent to standard and strict compatible endpoints succeed across both local and upstream boundaries without unsupported-media-type rejections (`0` media-type errors).
- **SC-002**: 100% of chat requests targeting stored provider connections that supply a per-request endpoint override are rejected prior to credential lookup or outbound transmission (`0` credentials dispatched to overridden hosts).
- **SC-003**: 100% of cancelled OAuth flows shut down pending callback listeners immediately, reject late callbacks without mutating vault credentials or provider status, and restore the provider's prior connection status.
- **SC-004**: 100% of active OAuth and Device Code authentication sessions survive Settings close/reopen and provider switches without losing polling state or requiring flow restart.
- **SC-005**: 100% of unexpected stream terminations lacking a completion event and lacking a prior stream error surface `STREAM_INTERRUPTED` alongside any partial text, while 100% of user-initiated aborts settle cleanly without false interruption errors.
- **SC-006**: 100% of assistant messages display the exact provider and model captured when generation started, and users cannot change the active model selection while a response is actively streaming.
- **SC-007**: 100% of provider-loading failures display a distinct, actionable error state with a working Retry control rather than appearing as zero connected providers.
- **SC-008**: Concurrent non-forced catalog requests for the same provider trigger at most `1` backend request, forced refreshes always supersede stale requests, and `0` stale catalog responses overwrite newer state or disconnected/removed providers.
- **SC-009**: UI surface contract and Feature 05 documentation contain zero conflicting `220px` provider roster requirements (`SET-L02` updated to the two-column Provider Dropdown layout), and offline verification suites, typecheck, lint, and production build all pass with zero live credentials.

## Assumptions

- This feature builds on Features 01–04 (`packages/ai`, `apps/sidecar`, `apps/desktop/src-tauri`, `apps/desktop`) and refines the Swiss Workbench UI implemented in `specs/005-swiss-workbench-ui`.
- Existing Rust/Tauri keychain bridge (`SecretStore` and vault endpoints) and safe external browser launcher (`open_external_url`) remain authoritative; no Rust modifications are required unless discovered during planning.
- Out of scope for this feature (deferred to Feature 06+): automatic retry/backoff policies, provider failover, intelligent routing, circuit breakers, rate limiting, concurrency limits, cost/budget tracking, persistent observability, OpenAI-compatible inbound API, agent tool-loop endpoints, and provider-specific non-API-key OAuth header adapters unless required for OAuth cancellation.
- Offline deterministic verification uses mocked HTTP/SSE endpoints, mocked IPC, and in-memory/mocked keychain storage without requiring live API keys.
