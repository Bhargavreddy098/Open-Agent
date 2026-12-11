# Phase 0 Research: Swiss Modernist Desktop Workbench UI

**Feature**: `005-swiss-workbench-ui` | **Date**: 2026-12-08

**Scope**: Resolve every open technical decision before design. The feature only changes `apps/desktop`; it consumes existing Features 001–004 capabilities. No `NEEDS CLARIFICATION` markers remain.

## Research Inputs

- [spec.md](./spec.md) — authoritative requirements, clarifications, user stories, and success criteria.
- `.specify/memory/constitution.md` — architecture, Astryx, security, and test gates.
- Existing `apps/desktop/src` implementation — `App.tsx`, chat, settings, transport, theme, and tests.
- Astryx CLI 0.7.20 component documentation — `Button`, `ChatComposer`, `Popover`, `List`, `Table`, `TabList`, `StatusDot`, `AlertDialog`, `SegmentedControl`, and theme tokens.
- Existing sidecar client and DTOs — `/v1/providers`, `/v1/providers/:id/connect`, `/disconnect`, OAuth/device endpoints, `/v1/plugins`, `/v1/providers/:id/models`, `/v1/chat/stream`.

## Decisions

### 1. Chat session state is owned by an App-level hook

**Decision**: Introduce `useChatSession` in `apps/desktop/src/chat-session.ts` and mount it once in `App.tsx`. It owns the transcript, draft prompt, token usage, stream status, active request identifier, and `AbortController`. `ChatPanel` becomes a view that renders the session and calls `send`, `stop`, and `reset`. `App` calls `reset` for `New Chat` and aborts on App unmount.

**Rationale**: FR-001 and FR-002 require Chat to be absent from the layout and accessibility tree while Settings is open, while the transcript, draft, usage, and in-flight response survive. The existing Chat state lives inside `ChatPanel` and is destroyed when Settings replaces it; the current `resetVersion` effect also aborts on unmount. Lifting the session to App solves both requirements without keeping hidden DOM. It also gives `Esc` in Chat and `New Chat` a single authoritative stop/clear action.

**Alternatives considered**:
- Keep `ChatPanel` mounted and hide it with `display:none`. Rejected: hidden Chat remains in the DOM, conflicts with the spec's “removed from the visible layout and accessibility tree,” risks duplicate landmarks, and existing tests query by label regardless of visibility.
- Introduce a context provider or external state library. Rejected: one consumer tree and no cross-tree sharing justify a plain hook; the constitution prefers native React and avoids unnecessary state libraries.
- Leave state in `ChatPanel` and pass snapshots upward. Rejected: async stream callbacks would still belong to an unmounted component and the abort lifecycle would be ambiguous.

### 2. Exactly one top-level surface is rendered at a time

**Decision**: `App` conditionally renders either the Chat Workspace or `SettingsView`. Settings is a full-page `<section role="dialog" aria-modal="true">` replacement, not an overlay. `settingsTab` is App-owned so Chat's empty state can open Settings directly on `Models`.

**Rationale**: FR-001 and SC-006 require zero simultaneous Chat/Settings instances and no composer clipping. The existing conditional render already matches this model; only state ownership and tab routing need to move upward. It also keeps the Settings full-page layout independent of Chat's composer.

**Alternatives considered**:
- Full-screen overlay or modal above Chat. Rejected: Chat would remain in the accessibility tree and the composer could be clipped or overlapped.
- CSS grid with both surfaces mounted. Rejected: violates exclusivity and creates focus/landmark duplication.

### 3. Provider display aliases use a versioned localStorage record

**Decision**: Add `provider-aliases.ts` with storage key `openagent.provider-aliases.v1` and envelope `{ version: 1, aliases: Record<string, string> }`. Aliases are trimmed, limited to 80 characters, and keyed by canonical `providerId`. Empty input deletes the entry. Reads and writes are wrapped in `try`/`catch`; malformed JSON, unavailable storage, or an oversized record falls back to canonical names without blocking provider work. Aliases for providers not currently listed are retained but ignored until the provider returns.

**Rationale**: FR-015 requires an editable display alias that survives restarts but never changes provider identity, credentials, connection state, or sidecar data. The alias is non-secret, so `localStorage` is the smallest mechanism available in both the Tauri WebView and browser preview. It needs no new IPC command, dependency, or sidecar contract. A version envelope allows safe future migration.

**Alternatives considered**:
- Add a provider rename field to the sidecar contract. Rejected: explicitly out of scope and forbidden.
- Tauri Store plugin or a new IPC command. Rejected: adds a dependency and native surface for a non-secret label.
- IndexedDB. Rejected: asynchronous complexity with no benefit for a small string map.
- Persist on every keystroke. Rejected: noisy writes and partial aliases; commit on `Save & Fetch Models` and on field blur instead.

### 4. The Swiss design system is expressed through Astryx theme tokens and variants

**Decision**: Update `themes/openagent/openagentTheme.ts`, `design-tokens.ts`, and `tokens.css`:
- Palette: `#FFFFFF` canvas/card/popover, `#F6F6F6` panes, `#E4E4E7` hairlines, `#09090B` ink and primary action, `#52525B` secondary, `#71717A` metadata, `#D92D20` signal vermilion.
- Keep `--color-accent` as ink `#09090B` for primary buttons. Add a local `--openagent-vermilion` token surfaced as `--color-signal` and map destructive/error semantics to vermilion. Use it only for active section rules, `Stop`, and destructive actions such as `Disconnect` / `Remove plugin`.
- Use `Button variant="destructive"` for `Stop`, `Disconnect`, and plugin removal; use `border-l-2 border-signal` for the active Settings rail item.
- Set elevation tokens (`--shadow-low`, `--shadow-med`, `--shadow-high`) and composer shadow to `none`; remove button, popover, dialog, card, and banner shadows. Popovers and dialogs rely on a `1px` hairline border.
- Set `--radius-element`, `--radius-chat`, and composer radius to `2px`; badges, inputs, buttons, cards, dialogs, and popovers use the same sharp geometry; scrollbar thumbs use `0` radius.
- Typography: grotesque UI stack `"Helvetica Neue", Helvetica, Arial, "Segoe UI", system-ui, sans-serif`; tabular monospace stack `"JetBrains Mono", "Cascadia Mono", Consolas, ui-monospace, SFMono-Regular, monospace`; sentence-case labels and no all-caps tracking.
- Status colors: emerald and amber appear only through `StatusDot` for provider connection and sidecar health. Provenance and plugin state use neutral text/tags, not success/warning badges.
- Focus: crisp `2px` ink outline with `2px` offset, no blurred focus shadow.

**Rationale**: FR-021 to FR-026 require a daylight-only Swiss system with zero shadows, `0–2px` radii, a strict palette, and Astryx-only controls. Theme tokens and component variants satisfy this without `astryx swizzle` or global CSS sprawl. Keeping `--color-accent` dark prevents primary actions from becoming vermilion, preserving the “sparingly” rule. Using `destructive` for Stop/Disconnect maps intent to the component's semantics instead of custom styling.

**Alternatives considered**:
- Make `--color-accent` vermilion. Rejected: all primary buttons would become red, violating the accent-only-for-active/destructive rule.
- `astryx swizzle` the composer, buttons, and popover. Rejected: props, theme tokens, and `className` cover the requirements; swizzle is a last resort.
- Raw CSS overrides in `tokens.css` for component internals. Rejected: bypasses theme governance and risks drift.
- Colored provenance badges. Rejected: emerald/amber are reserved for health dots; provenance is informational, not health.

### 5. The model picker moves into the composer; the top bar becomes a non-interactive specification chip

**Decision**: Use `ChatComposer`'s `footerActions` slot for a `ComposerModelPicker` trigger. The picker uses `Popover placement="above"` with a searchable `TextInput`, groups models by connected provider, marks the active model, and closes on selection. The top bar contains only the sidebar toggle, a mono `provider / model` specification chip, and the tabular token counter. The chip is not a button and does not open provider settings.

**Rationale**: FR-005 forbids a duplicate provider action in the top bar; FR-007 requires an upward-opening searchable picker inside the composer. Astryx `ChatComposer` explicitly provides `footerActions` for a model selector, so the change is idiomatic. The existing picker logic already supports search, grouping, provenance, refresh, and active-model marking; it can be extracted and restyled rather than reimplemented.

**Alternatives considered**:
- Keep the picker in the top bar. Rejected: directly violates FR-005/FR-007.
- Put the picker in the composer drawer. Rejected: the drawer is a collapsible content area, not a searchable selection overlay.
- Build a custom dropdown. Rejected: `Popover` + `List` are the approved components and already handle escape/light dismissal/focus.

### 6. Selection reconciliation is derived, not eagerly overwritten

**Decision**: Keep the explicit selection in `App` (`ChatModelSelection | undefined`). `App` derives the effective target from connected providers and loaded catalogs, falling back to the selected provider's `defaultModel` or first catalog model, and passes both the selection and effective target down to `ChatPanel`. `Save & Fetch Models` imports a catalog and auto-selects the first fetched model only when there is no usable active selection. Disconnecting a provider clears its catalog and, if it was selected, lets the derived target fall back to another connected provider or to the model-required empty state. `Use in Chat` sets an explicit selection and returns to Chat.

**Rationale**: Edge cases require that fetching models for another provider never steals the active selection, while disconnecting the selected provider must never stream to an unavailable target. Deriving the target keeps stale selection harmless; explicit auto-selection is limited to the “no active model” case required by FR-014 and SC-002.

**Alternatives considered**:
- Set selection on every catalog load. Rejected: steals the user's model when another provider refreshes.
- Clear selection on every provider list refresh. Rejected: resets Chat unnecessarily and can discard a valid choice.
- Resolve selection only in Settings. Rejected: Chat must remain usable and safe on its own.

### 7. Auth cancellation respects existing sidecar capabilities

**Decision**: Device Code cancellation calls `cancelDeviceAuth(providerId, flowId)` and reloads providers. OAuth PKCE has no cancel endpoint in the existing contract, so cancellation stops the local polling timer, clears the local flow, and reloads providers. If the provider had no prior credential (`authMode === "none"`), call `disconnectProvider` to reset the transient connecting state; if it was already connected, leave the provider state untouched so the existing connection survives.

Polling uses one timer at a time: OAuth approximately every `400ms`; Device Code at `max(1, intervalSec) * 1000ms`, checked against `expiresAt`. Completion is guarded so the roster/catalog refresh runs once. All timers and in-flight status checks are cancelled when the flow is cancelled, the provider changes, Settings unmounts, or the component unmounts. Authorization URLs are validated as `https:` before the IPC call.

**Rationale**: FR-018 and SC-005 require cancellation and safe browser launch using capabilities already implemented. The sidecar exposes an explicit device cancel but no OAuth cancel, so the UI cannot invent one. The prior-credential distinction avoids destroying a working connection merely because a re-auth was abandoned and prevents a stranded “connecting” state for a new connection.

**Alternatives considered**:
- Add an OAuth cancel endpoint. Rejected: changes the sidecar contract, explicitly forbidden.
- Always call `disconnectProvider` on OAuth cancel. Rejected: destroys a previously working credential.
- Continue background polling after navigating away. Rejected: leaks timers and can double-update state.

### 8. Settings uses fixed calibrated columns and dense row components

**Decision**: `SettingsView` owns a `220px` rail (`w-settings`). On `Models`, `SettingsModelsTab` renders a `220px` roster (`w-roster`) with `ListItem` rows (status dot, name, status text, model count) and a fluid detail pane whose form grid is capped at `640px` (`max-w-settings-form`), left-aligned. `Plugins` and `Sidecar` keep the rail and use the remaining width without a roster. Plugins and runtime diagnostics use Astryx `Table` with `textOverflow="wrap"`. The active rail item uses a `2px` vermilion left rule and sentence-case text, not a filled dark bar.

**Rationale**: FR-010 to FR-013 prescribe the exact columns and direct visibility of fields. Astryx guidance says dense uniform data belongs in rows/tables, not cards. `ListItem` provides the interactive row pattern for the roster; `Table` provides the tabular plugin and diagnostics views. Fixed tokens prevent column collapse at `1280×720`.

**Alternatives considered**:
- Cards for providers/plugins. Rejected: duplicate card chrome, poor density, and against Astryx guidance.
- `SideNav` for the Settings rail. Rejected: it is designed for five or more primary destinations; three tabs are better served by explicit tab buttons.
- Fluid roster. Rejected: violates the calibrated `220px` requirement and can squeeze the form.

### 9. Chat rendering remains a centered 768px reading column with Astryx Markdown

**Decision**: Use `max-w-transcript` = `48rem` (`768px`) for the empty state, message list, and composer width. Assistant content uses `Markdown` with `contentWidth="100%"`, incremental `isStreaming`, and the built-in code block Copy action. User messages are right-aligned pane blocks with a `1px` hairline and `2px` radius. The empty state checks for both a connected provider and a usable model; otherwise it explains the prerequisite and routes to `Settings → Models`. Message errors render in an `alert`-role `Banner` inside the assistant message. Streaming status is text plus a spinner, not color alone.

**Rationale**: FR-006 and FR-008 require legible Markdown, monospace code, Copy, ordered deltas, structured errors, and a clean empty state. The existing `Markdown` component supplies code blocks and copy; only width and styling need adjustment. Checking model readiness fixes the current empty state, which treats any provider as ready even when no model is selectable.

**Alternatives considered**:
- Custom Markdown renderer. Rejected: Astryx `Markdown` is the approved component and already handles streaming.
- Fixed-width prose inside the 768px column. Rejected: wastes space and can cause cramped code blocks.
- Hide the composer when no model is ready. Rejected: the spec requires a disabled composer with an explanation, not a missing control.

### 10. Sidecar status, restart, and preview behavior stay App-owned

**Decision**: Keep the existing 2-second status poll and typed IPC calls. Map lifecycle states to sentence-case labels: `Starting`, `Ready`, `Restarting`, `Stopped`, `Error`, plus `Browser preview` outside Tauri. Before restart, abort any active chat stream and keep the transcript. On success, clear the cached sidecar connection and catalogs, reload providers, and let Chat reconcile its target. Restart is serialized (`isRestarting` guard) and disabled only in preview or while already restarting; it remains available from stopped/error states. In preview, render a notice, an offline snapshot, and no restart control; App must not call IPC or HTTP.

**Rationale**: FR-020, FR-027, and the edge cases require readable recovery states and zero preview calls. The existing App already polls status and guards restart; the changes are presentation, label mapping, and stream abort. Keeping restart available from stopped/error is necessary for recovery.

**Alternatives considered**:
- Disable restart outside `running`. Rejected: prevents recovery from stopped/error.
- Render raw lifecycle tokens. Rejected: violates sentence-case readable status and text-as-well-as-color.
- Attempt a preview probe to confirm unavailability. Rejected: preview must make zero IPC/HTTP calls.

### 11. Plugin management uses a table plus an inline declarative form

**Decision**: `PluginsPanel` renders a `Table` with name, monospace identifier, compatibility kind, supported auth modes, discovery capability, initialized state (dot + text), and a destructive remove action. When the registry is empty, the registration form is visible inline; when plugins exist, it remains available through a collapsible `Register a plugin` section. Inputs are declarative only: ID, display name, OpenAI-compatible or Anthropic-compatible kind, base URL, and a discovery checkbox. Validate non-empty ID/name/URL, URL scheme, duplicate/invalid input; surface errors inline. On success, reload plugins and providers so the roster and Chat see the new plugin. On removal, unload, reload both, and reconcile Chat selection.

**Rationale**: FR-019 and US5 require a clean table, inline registration, duplicate/invalid rejection, and no executable code path. Astryx `Table` and `Collapsible` cover the layout; the sidecar contract already supports declarative registration and unload.

**Alternatives considered**:
- Keep the current stacked rows. Rejected: lacks the required uniform table columns.
- Always show the registration form expanded. Rejected: crowds the table once plugins exist; empty state is the exception.
- Accept free-form scripts or headers. Rejected: out of scope and a security hazard.

### 12. Testing stays offline, deterministic, and layout-aware

**Decision**: Extend the existing Bun + happy-dom + Testing Library suite rather than add a browser test dependency. Use mocked `SidecarIpcBridge`, `fetch`, and controlled `ReadableStream` SSE responses. Add:
- `chat-session.test.tsx`: draft/transcript/usage preservation across Settings open/close; hidden stream continues; deltas reattach; no duplicate request; `Esc` in Chat stops; `Esc` in Settings returns without stopping; unmount aborts.
- `workbench-layout.test.tsx`: exclusive surfaces; exact width tokens `232/220/220/768/640`; spacing/radius/shadow tokens; absence of truncation utilities on visible labels and technical values; both `1280×720` and `1440×900` viewport settings; no provider list in the Chat sidebar and no provider action in the top bar.
- Updated `provider-ui.test.tsx` and `chat-streaming.test.tsx` for the composer picker, roster rows, alias persistence, save/fetch auto-selection, provenance, auth cancellation, plugin table, diagnostics table, and preview zero-call behavior.
- A token contract check that imports `design-tokens.ts` / theme tokens so palette and geometry regressions fail the suite.

`happy-dom` does not perform real layout, so pixel acceptance at the two viewport sizes is a manual Tauri check in [quickstart.md](./quickstart.md); the automated suite enforces the structural and token preconditions that make truncation and collapse detectable.

**Rationale**: The constitution mandates fixture-first offline testing and no live keys. Adding Playwright or another browser runner would add a dependency and infrastructure for checks that can be covered by token/structure assertions plus a short manual acceptance pass. Controlled SSE streams already exist in the repository and are sufficient for reattachment and abort behavior.

**Alternatives considered**:
- Add Playwright with real browser screenshots. Rejected: new heavy dependency, not required by the existing stack, and offline CI cost.
- Rely only on manual checks. Rejected: violates deterministic coverage.
- Use `happy-dom` offsetWidth assertions. Rejected: it does not compute layout; assertions would be false confidence.

### 13. Provider Name commits as an alias, never as a sidecar field

**Decision**: The `Provider Name` field edits an alias draft. On `Save & Fetch Models` (and on field blur), the alias is committed to `localStorage`. It is never included in `connectApiKey`, OAuth start, device start, or any other sidecar payload. The detail heading, roster row, Chat specification chip, and picker group label use the alias when present; canonical IDs remain visible in monospace where identity matters. Clearing the field removes the alias and restores the canonical name.

**Rationale**: Clarification 1 and FR-015 require the field to be a frontend-persisted display alias that cannot change provider identity, credentials, or sidecar data. Keeping it out of all request payloads makes that guarantee explicit and testable. Applying it to display surfaces while preserving canonical IDs satisfies both the alias requirement and the monospace identity requirement.

**Alternatives considered**:
- Send `name` to the connect endpoint. Rejected: not part of the contract and would imply a rename.
- Store the alias in React state only. Rejected: does not survive restarts.
- Replace canonical IDs everywhere with aliases. Rejected: loses stable identity in the technical detail pane and contradicts FR-013.

## Resolved Unknowns

| Topic | Resolution |
|---|---|
| Chat state ownership | App-level `useChatSession` hook |
| Surface exclusivity | Conditional render; Settings is a full-page replacement |
| Alias persistence | Versioned `localStorage` keyed by canonical provider ID |
| Theme expression | `defineTheme` tokens + Astryx variants + token-backed layout classes; no swizzle |
| Model picker placement | `ChatComposer footerActions` with upward `Popover` |
| Selection fallback | Derived effective target; auto-select only when no usable selection |
| OAuth cancellation | Stop local polling; disconnect only when no prior credential |
| Settings columns | `220px` rail + `220px` roster + fluid `640px`-capped detail |
| Plugin authoring | Declarative table + inline form; no executable input |
| Preview behavior | Notice + offline snapshot; zero IPC/HTTP |
| Layout verification | Token/structure tests + manual Tauri check at both viewports |

All Technical Context unknowns are resolved. No `NEEDS CLARIFICATION` markers remain.
