# UI Surface Contract

**Feature**: `005-swiss-workbench-ui` | **Date**: 2026-12-08

**Applies to**: `apps/desktop/src/App.tsx`, `Sidebar.tsx`, `ChatPanel.tsx`, `ChatView.tsx`, `ComposerModelPicker.tsx`, `SettingsView.tsx`, `SettingsModelsTab.tsx`, `SettingsSidecarTab.tsx`, `PluginsPanel.tsx`, `tokens.css`, `themes/openagent/openagentTheme.ts`, `design-tokens.ts`.

This contract fixes the observable structure, geometry, keyboard behavior, and styling rules of the two surfaces. It is normative for implementation and for the layout tests.

---

## 1. Surface Exclusivity

| ID | Rule | Verification |
|---|---|---|
| SURF-01 | `App` renders exactly one of `Chat Workspace` or `Settings Workbench`. Both are never mounted simultaneously, and Chat is never hidden with `display:none` or `visibility:hidden`. | Render App, assert exactly one `main` landmark and exactly one of the Chat/Settings roots; assert no `[hidden]` Chat subtree while Settings is open. |
| SURF-02 | The Settings Workbench is a full-page replacement, not a modal, drawer, sheet, or overlay. It may carry `role="region"` with an accessible name, but must not trap focus or render a backdrop. | No backdrop nodes; no `aria-modal`; page scroll owned by the Settings root. |
| SURF-03 | Switching surfaces must not unmount App-level state: transcript, draft, usage, selection, aliases, catalogs, active per-provider auth sessions, and an in-flight stream survive. | See [chat-session-contract.md](./chat-session-contract.md) §5. |
| SURF-04 | `New Chat` is available only in the Chat sidebar and is the only action that clears the session. It never changes the surface except to return to Chat. | Click `New Chat` from Chat; messages/draft/usage clear, selection remains. |
| SURF-05 | Chat's empty-state prerequisite action routes to Settings with `Models` active. | No ready target → activate empty-state action → Settings renders with Models rail item active. |

**Rejected patterns**: overlay/modal Settings, grid with both surfaces mounted, `display:none` Chat, a Settings route that remounts `App`, or a third top-level surface.

---

## 2. Chat Workspace Geometry

```text
┌──────────────┬──────────────────────────────────────────────────────────┐
│ 232px        │ 48px top bar: [toggle] provider / model      tokens     │
│ sidebar      ├──────────────────────────────────────────────────────────┤
│              │                                                          │
│ OpenAgent    │        centered reading column ≤ 768px                   │
│ + New Chat   │                                                          │
│ In-memory    │                                                          │
│  session     │                                                          │
│              │                                                          │
│              ├──────────────────────────────────────────────────────────┤
│ Settings  ●  │ composer (1px hairline top), ≤ 768px, bottom anchored     │
└──────────────┴──────────────────────────────────────────────────────────┘
```

| ID | Rule | Token |
|---|---|---|
| CHAT-L01 | Sidebar width is exactly `232px` when open; collapsed state removes it from layout and leaves the toggle available in the top bar. | `--openagent-rail-width` |
| CHAT-L02 | Top bar height is exactly `48px` and contains only: sidebar toggle, non-interactive `provider / model` specification chip, token usage counter (when usage exists). | `--openagent-topbar-height` |
| CHAT-L03 | The sidebar contains the `OpenAgent` wordmark, `+ New Chat`, a quiet `In-memory session` note, no provider list, and one full-width `Settings` trigger in the footer with a right-aligned status dot. | Structural assertion |
| CHAT-L04 | The top bar contains no Providers/Settings button, no second navigation action, and no model picker trigger. The specification chip is text, not a control. | Structural assertion |
| CHAT-L05 | Transcript, empty state, and composer share a centered column with `max-width: 768px`. Long content wraps or scrolls inside the column; the page never scrolls horizontally. | `--openagent-transcript-width` |
| CHAT-L06 | The composer is anchored at the bottom, separated by a `1px` hairline, and contains the model picker trigger in `ChatComposer` `footerActions` (disabled alongside `Ctrl+/` while a response stream is active), plus `Send`/`Stop`. | Structural assertion |
| CHAT-L07 | When idle, the model picker opens upward (`Popover placement="above"`), is searchable, groups models by connected provider, marks the active model, and dismisses on selection or `Esc`. While streaming, the trigger is disabled. | Interaction test |
| CHAT-L08 | User messages are right-aligned pane blocks; assistant messages render a quiet `provider / model` provenance caption captured immutably at request dispatch alongside Markdown in the reading column with monospace code blocks and Copy. | DOM assertion |
| CHAT-L09 | Message content is never truncated with ellipsis. Scrolling, wrapping, and copy affordances cover overflow. | Absence of `truncate`/`text-ellipsis`/`overflow-hidden` on content |

---

## 3. Settings Workbench Geometry

```text
┌────────────┬─────────────────────────────────────────────────────────┐
│ 220px rail │ fluid detail pane                                       │
│            │ form grid capped at 640px                               │
│ ← Back     │ Provider: [Selector ▼] (Models tab only)                 │
│ Models  ▎  │ Provider Name                                           │
│ Plugins    │ Base URL                                                │
│ Sidecar    │ API Key            [reveal]                             │
│            │ [Save & Fetch Models]                                   │
└────────────┴─────────────────────────────────────────────────────────┘
```

| ID | Rule | Token |
|---|---|---|
| SET-L01 | Rail width is exactly `220px` on every tab. | `--openagent-settings-rail-width` |
| SET-L02 | `Models`, `Plugins`, and `Sidecar` share a two-column workbench (the `220px` rail plus a fluid detail pane with no middle roster column). On `Models`, provider switching lives in the top `Provider` dropdown inside the `max-width: 640px` form container; `--openagent-provider-roster-width` (`220px`) is retained only as a legacy token export. | `--openagent-provider-roster-width` (legacy) |
| SET-L03 | The detail pane is fluid and its form grid is left-aligned with `max-width: 640px`. | `--openagent-settings-form-width` |
| SET-L04 | `Plugins` and `Sidecar` keep the `220px` rail and consume the remaining fluid width without a provider selector. | Structural assertion |
| SET-L05 | Rail content: `Back to Chat` with OS-aware keycap, then vertical `Models`, `Plugins`, `Sidecar`. Active item uses a `2px` Vermilion left rule; no filled dark bar. | `--openagent-signal` |
| SET-L06 | On `Models`, the inline `Provider` dropdown shows each provider's name and connection status. On initial auto-selection before manual choice, the first connected provider is selected (otherwise the first entry); once the user manually selects a provider, refreshes preserve that selection. Failed provider loads show an inline error `Banner` with a `Retry` action. | Interaction test |
| SET-L07 | Detail pane always shows `Provider Name`, `Base URL`, and (when API-key auth is supported) `API Key` without an accordion. The key is masked with an icon-only reveal toggle. Base URL and canonical provider ID use tabular monospace. | DOM assertion |
| SET-L08 | `Save & Fetch Models` is the primary action and remains visible without scrolling at both acceptance viewports when the detail pane is not in an auth-flow state. | Manual check + token test |
| SET-L09 | No control label, input value, provider identifier, or model identifier is truncated at `1280×720` or `1440×900`; no horizontal page scroll. | Manual check; absence of truncation utilities |

---

## 4. Global Keyboard Contract

| ID | Context | Keys | Result |
|---|---|---|---|
| KEY-01 | Any surface | `Ctrl+,` (Windows/Linux) / `⌘,` (macOS) | Toggle Chat ↔ Settings, preserving session and active stream. |
| KEY-02 | Settings | `Esc` | Return to Chat. Does not cancel an auth flow unless focus is inside that flow's dialog-like control. |
| KEY-03 | Chat with active stream | `Esc` | Abort the active request and return controls to idle; no error message for user abort. |
| KEY-04 | Chat idle | `Esc` | No-op (does not open Settings, does not clear). |
| KEY-05 | Composer | `Enter` | Send when enabled. |
| KEY-06 | Composer | `Shift+Enter` | Insert newline. |
| KEY-07 | Anywhere | `Esc` in an open `Popover`/`AlertDialog` | Close that layer first; surface behavior only applies after the layer closes. |
| KEY-08 | Composition | Any shortcut | Suppressed while `event.isComposing` or an IME composition is active. |

**Keycap rendering**: `Kbd` must display `⌘,` on macOS and `Ctrl+,` on Windows/Linux, `Esc` everywhere. The platform check is a single exported helper so tests can override it.

---

## 5. Styling Contract

### 5.1 Palette (only these semantic values)

| Role | Value | Usage |
|---|---|---|
| Canvas | `#FFFFFF` | Page, cards, popovers, composer |
| Pane | `#F6F6F6` | Sidebar, Settings rail, user message blocks |
| Hairline | `#E4E4E7` | All 1px borders and separators |
| Ink | `#09090B` | Body text, headings, primary buttons, focus ring |
| Secondary | `#52525B` | Secondary labels, inactive rail items |
| Metadata | `#71717A` | Metadata, counts, provenance text |
| Signal | `#D92D20` | Active rail rule, `Stop`, destructive actions |
| Success | emerald (existing token) | `StatusDot` only |
| Warning | amber (existing token) | `StatusDot` only |

| ID | Rule |
|---|---|
| STY-01 | Zero shadows: elevation tokens and composer/card/popover/button shadows resolve to `none`. Depth is expressed only by hairlines and pane fills. |
| STY-02 | Zero gradients and zero backdrop blur/glass effects anywhere. |
| STY-03 | Radii are `0–2px`. Buttons, inputs, badges, cards, dialogs, popovers, user message blocks, and the composer use `2px`; dividers and rules use `0`. Scrollbar thumb radius is `0`. |
| STY-04 | Spacing uses the `4px` base with `8px` steps. Page-level padding is a multiple of `8px`; no arbitrary pixel values. |
| STY-05 | UI type is a grotesque sans stack; headings and body use the same family. Section labels are sentence case, no all-caps tracking. |
| STY-06 | Tabular monospace is used for provider slugs, base URLs, model IDs, verification codes, token counts, and keycaps. Numeric counters use `font-variant-numeric: tabular-nums`. |
| STY-07 | Vermilion appears only on the active rail rule, `Stop`, `Disconnect`, and plugin removal. Primary `Send` and `Save & Fetch Models` use ink. Emerald/amber appear only in status dots. |
| STY-08 | Focus is a crisp `2px` ink outline with `2px` offset. No blurred focus shadows. |
| STY-09 | Status is always text + dot. Color alone never carries meaning. |
| STY-10 | No dark theme, theme toggle, or `prefers-color-scheme` branch. `<Theme mode="light">` is fixed. |

### 5.2 Component Mapping

| Element | Astryx component | Notes |
|---|---|---|
| Buttons and icon buttons | `Button`, `IconButton` | Primary ink; `variant="destructive"` for Stop/Disconnect/Remove |
| Sidebar actions and Settings trigger | `Button` | Full-width footer trigger |
| Rail navigation | `Button` rows | `2px` signal left rule on active |
| Provider selector | `Selector` | Inline provider dropdown with status label |
| Models list | `List` + `ListItem` or `Table` | Monospace IDs, provenance text, row actions |
| Plugins | `Table` | Uniform columns; wrap long values |
| Sidecar diagnostics | `Table` | Status, endpoint, transport, restarts, last error |
| Composer | `ChatComposer` | `footerActions` picker, `isStopShown`/`onStop` |
| Model picker | `Popover` + `TextInput` + `List` | Upward placement, searchable |
| Auth switcher | `SegmentedControl` | Only supported modes |
| Destructive confirmation | `AlertDialog` | Disconnect and plugin removal |
| Status | `StatusDot` + `Text` | Text always adjacent |
| Keycaps | `Kbd` | OS-aware |
| Errors | `Banner` | `role="alert"` for message-level errors |
| Assistant content | `Markdown` | `contentWidth="100%"`, streaming, code Copy |
| Empty state | `Stack` + `Text` + `Button` | No illustration dependency |

No raw `<button>`, `<input>`, `<textarea>`, `<select>`, `<dialog>`, or hand-rolled modal is permitted where an Astryx equivalent exists. Tailwind may only express layout, spacing, and light token-backed overrides.

---

## 6. Accessibility Contract

| ID | Rule |
|---|---|
| A11Y-01 | Chat exposes one `main` landmark; Settings exposes one `main` landmark with an accessible name (`Settings`) and a labelled navigation region. |
| A11Y-02 | Every input has a visible label; icon-only controls have an accessible name; the API-key reveal toggle announces `Show API key`/`Hide API key`. |
| A11Y-03 | The surface switch moves focus to the new surface's primary heading or first focusable control and restores focus on return. |
| A11Y-04 | Streaming updates are announced politely (`aria-live="polite"`) without moving focus; errors use `role="alert"`. |
| A11Y-05 | Rail items expose `aria-current="page"`; the active model row exposes `aria-selected` or an equivalent text marker. |
| A11Y-06 | All controls are reachable and operable by keyboard; no keyboard trap outside `AlertDialog`, which restores focus on close. |
| A11Y-07 | Status text is adjacent to its dot; provenance is text, not color. |
| A11Y-08 | Long technical values remain selectable and readable by screen readers; no `aria-hidden` on data values. |

---

## 7. Test Obligations

- `workbench-layout.test.tsx` asserts SURF-01/02/04, CHAT-L01–L06, SET-L01–L05, and the token values exported by `design-tokens.ts`.
- `chat-streaming.test.tsx` asserts KEY-03/05/06, CHAT-L07–L09, and streaming/error semantics.
- `provider-ui.test.tsx` asserts SET-L06–L09, KEY-01/02, and the settings flows.
- Manual acceptance at `1280×720` and `1440×900` follows [quickstart.md](../quickstart.md) §4.
