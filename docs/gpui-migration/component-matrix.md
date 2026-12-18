# GPUI Kit component migration matrix

This is the authoritative inventory of every user-facing surface in
`apps/desktop/native` and the official GPUI Kit (`gpui-kit = "=1.0.0"`, which
re-exports `gpui_kit::component`, `gpui_kit::base`, `gpui_kit::assets` and
`gpui_kit::platform`) component that owns its presentation.

The component policy is enforced by `ARCH-NATIVE-COMPONENT-POLICY` in
`scripts/architecture/rules.ts` together with `DEP-DENY-10/11/12`.
Raw GPUI layout elements (`div`, `h_flex`, `v_flex`, `img`) are only used for
structural composition and never to recreate an interactive control.

## Application foundation

| Surface | Source | Before | GPUI Kit component | Status | Preserved behaviour |
| --- | --- | --- | --- | --- | --- |
| Application bootstrap, assets, root | `src/app.rs`, `src/platform/assets.rs` | `gpui_kit::application().with_assets(OpenAgentAssets)`, `gpui_kit::init`, `open_window` (Base `Root`) | Official `Root` / `init` / `Assets` | Adopted | Host launch, quit cancellation, window open, bundled brand and provider SVGs |
| Window chrome | `src/platform/mod.rs` | Native Windows title bar via `TitlebarOptions` | Native OS chrome | Adopted (exception) | Dragging, min size, window state, OS controls preserved. `TitleBar::window_options` would replace the native frame and is not required for the native window; documented below |
| Theme, light/dark/system, contrast tokens | `src/platform/preferences.rs`, `src/features/workspace/{mod,accessibility}.rs` | `Theme::change`, `Theme::update`, `ThemeMode`, semantic tokens | Official `Theme`, `ActiveTheme`, `ThemeMode` | Adopted | Persisted appearance, text zoom, reduced motion, WCAG token floor |
| Sidebar | `src/features/workspace/mod.rs` | `Sidebar`, `SidebarMenu`, `SidebarToggleButton`, `Button` | Official `Sidebar`, `SidebarMenu`, `SidebarToggleButton`, `Button`, `Icon` | Adopted | Navigation, collapse, focus, tooltips |
| Research status in Settings | `src/features/workspace/mod.rs` | Hand-built `h_flex` status row | Official `StatusBar` | Adopted | Research availability and version in Web & Research |
| Settings dialog | `src/features/workspace/mod.rs` | `window.open_dialog` + Dialog builder | Official `WindowExt::open_dialog` / `Dialog` | Adopted | Escape dismissal, focus return, settings state continuity |
| Settings page navigation | `src/features/workspace/mod.rs` | Ghost `Button` list per page | Official `Button` (ghost, selected) | Adopted | Keyboard Tab order, page switching, form reset on leave |
| Appearance choice | `src/features/workspace/mod.rs` | Three outline `Button`s with pressed state | Official `RadioGroup` + `Radio` | Adopted | Three-way exclusive choice, persistence, theme switch |
| Motion choice | `src/features/workspace/mod.rs` | Three outline `Button`s | Official `RadioGroup` + `Radio` | Adopted | System/Reduce/Allow semantics, reduce-motion flag |
| Text size | `src/features/workspace/mod.rs` | Row of outline `Button`s per allowed scale | Official `Select`, `SelectState`, `SearchableVec` | Adopted | Allowed scale list, persistence, 200% min-window behaviour |
| Appearance section form | `src/features/workspace/mod.rs` | Hand-built rows | Official `GroupBox`, `Form`, `Field`, `Alert` | Adopted | Visible labels, save-warning alert, field alignment |
| Runtime readiness rows | `src/features/workspace/mod.rs` | Hand-built label/value flex rows | Official `DescriptionList` + `DescriptionItem` | Adopted | Host/vault/sidecar/gateway/provider rows, accessible names, scroll reach to About |
| Managed gateway and restart diagnostics | `src/features/workspace/mod.rs` | Hand-built label/value rows | Official `DescriptionList` | Adopted | Distinct readiness, secret-free diagnostics, ids |
| Web & Research page | `src/features/workspace/mod.rs` | Custom loading/error blocks, hand-built rows | Official `Marker`, `Alert`, `DescriptionList`, `Clipboard`, `Button` | Adopted | Capability snapshot, install command copy, refresh, disabled capability reasons |
| Keyboard shortcuts page | `src/features/workspace/mod.rs` | Plain key text | Official `Kbd` | Adopted | Shortcut list |
| About dialog | `src/features/workspace/mod.rs` | `window.open_dialog` | Official `Dialog` | Adopted | Escape dismissal, content id |

## Conversation

| Surface | Source | Before | GPUI Kit component | Status | Preserved behaviour |
| --- | --- | --- | --- | --- | --- |
| Transcript scroller | `src/features/chat/chat_view.rs` | Official `MessageScroller` | Official `MessageScroller` | Adopted | Virtualization, tail following, bottom fade, long transcript |
| User message | `src/features/chat/turn.rs` | Hand-built muted rounded div bubble | Official `Message` (alignment End), `MessageContent`, `Bubble` (Muted), `MessageFooter` | Adopted | Trailing alignment, 34rem max width, copy action, ids |
| User message attachment | `src/features/chat/turn.rs` | Hand-built bordered chip | Official `Attachment`, `AttachmentMedia`, `AttachmentContent`, `AttachmentTitle`, `AttachmentDescription` | Adopted | Name, page count, truncation summary |
| Assistant message | `src/features/chat/turn.rs` | Hand-built column | Official `Message`, `MessageContent`, `MessageFooter` | Adopted | Reading column, ordered text/activity/sources/details, copy/sources/details actions |
| Markdown and rich responses | `src/features/chat/markdown.rs`, `turn.rs` | Official `TextView` + `TextViewStyle` + `CodeBlock` | Official `TextView`, `CodeBlock`, `Clipboard`, `Button` | Adopted | Paragraphs/headings/lists/tables/code, streaming fade, selectable text, link clicks |
| Streaming status and waiting row | `src/features/chat/chat_view.rs`, `turn.rs` | Custom spinner + text row | Official `Marker` (loading) + `MarkerContent`, `Spinner` | Adopted | Live status labels, waiting indicator, reduced motion |
| Message error notice | `src/features/chat/turn.rs` | Hand-built bordered notice | Official `Alert::error` | Adopted | Title/detail, status role, accessible label |
| Transport error | `src/features/chat/chat_view.rs` | Hand-built bordered error row | Official `Alert::error` | Adopted | Error text, status role |
| Response action bar | `src/features/chat/turn.rs` | Hand-built row | Official `MessageFooter`, `Button`, `Clipboard` | Adopted | Copy response, Sources toggle, Details toggle, expanded state |
| Response details | `src/features/chat/turn.rs` | Hand-built rows | Official `DescriptionList` | Adopted | Model, tokens, duration, turns, tool calls |
| Agent activity group | `src/features/chat/activity.rs` | Hand-built toggle + `when(open)` list | Official `Collapsible`, `Button`, `Marker` | Adopted | Chronological grouping, running/error defaults, collapsed rows absent from tree |
| Tool call row | `src/features/chat/activity.rs` | Hand-built row + bordered pill | Official `Tag`, `Button`, `Spinner`, `Icon` | Adopted | Verb, target pill, duration/detail, inspect toggle, error inline alert |
| Reasoning step | `src/features/chat/activity.rs` | Hand-built row and detail panel | Official `Tag`, `Button`, `Collapsible`, `Icon` | Adopted | Thought-process label, duration, bounded detail |
| Tool inspection panel | `src/features/chat/activity.rs` | Hand-built label/value blocks | Official `GroupBox`, `DescriptionList`, `Alert`, `Button`, `Clipboard` | Adopted | Query, URL, focus, status, search results, crawl pages, generic input/output, partial/failure notices |
| Sources section | `src/features/chat/sources.rs` | Hand-built bordered panel and rows | Official `GroupBox`, `HoverCard`, `Avatar`, `Button`, `Clipboard` | Adopted | Read vs found separation, honest attribution, open/copy, preview on hover |
| Welcome / empty state | `src/features/chat/chat_view.rs` | Hand-built column | Official `Empty`, `EmptyHeader`, `EmptyMedia`, `EmptyTitle`, `EmptyDescription`, `EmptyContent`, `Button` | Adopted | Brand mark, copy, connect-provider action, model hint |
| Host approval dialog | `src/features/workspace/mod.rs` (`render_approval`) | New surface (016C) | Official `Dialog`, `Alert::warning`, `DescriptionList`, `Button` | Adopted | Tool, risk, exact action preview and expiry; Approve once / Approve for session / Deny; Escape dismissal; dialog closes when the run resolves |

## Prompt composer

| Surface | Source | Before | GPUI Kit component | Status | Preserved behaviour |
| --- | --- | --- | --- | --- | --- |
| Multiline prompt input | `src/features/chat/chat_view.rs` | Official `Textarea` + `TextareaState` | Official `Textarea` | Adopted | Auto-grow, Enter/Shift+Enter, focus, draft persistence |
| Send / Stop / Attach | `src/features/chat/chat_view.rs` | Official `Button` icon variants | Official `Button` + `Tooltip` | Adopted | Disabled states, cancellation, labeled PDF and UTF-8 file picker |
| Model selector | `src/features/chat/chat_view.rs` | Official `Popover`, `Input`, `Button` | Official `Popover`, `Input`, `Button`, `Icon` | Adopted | Search filter, disabled while streaming, focus restore, Ctrl+/ shortcut |
| Composer attachment chip | `src/features/chat/chat_view.rs` | Hand-built chip | Official `Attachment` + `AttachmentActions` | Adopted | Loading/failed/ready status, OCR/truncation detail, remove action |

## Models, providers and connections

| Surface | Source | Before | GPUI Kit component | Status | Preserved behaviour |
| --- | --- | --- | --- | --- | --- |
| Provider catalog header actions | `src/features/providers/mod.rs` | Official `Button` | Official `Button`, `Tooltip` | Adopted | Add custom provider, refresh |
| Provider search | `src/features/providers/mod.rs` | Official `Input` | Official `Input` | Adopted | Filter by name or id |
| Catalog idle / empty / search-empty | `src/features/providers/mod.rs` | Custom text blocks | Official `Empty` composition + `Button` | Adopted | Load/retry actions, copy |
| Catalog loading | `src/features/providers/mod.rs` | Spinner + text | Official `Skeleton` | Adopted | Loading state |
| Catalog failure | `src/features/providers/mod.rs` | Red text + retry | Official `Alert::error` + `Button` | Adopted | Message, retry |
| Provider row | `src/features/providers/mod.rs` | Hand-built row and status text | Official `Tag` (Success/Secondary/Warning) + `Button` + provider brand `Icon` | Adopted | Configured / not configured / additional setup, connect action, aria labels |
| Additional setup section | `src/features/providers/mod.rs` | Manual `when` reveal | Official `Collapsible` + `Button` | Adopted | Toggle, collapsed rows absent |
| Connections idle / empty | `src/features/providers/connections_view.rs` | Custom text blocks | Official `Empty` + `Button` | Adopted | Load action, instruction copy |
| Connections loading | `src/features/providers/connections_view.rs` | Spinner + text | Official `Skeleton` | Adopted | Loading state |
| Connections failure + top error | `src/features/providers/connections_view.rs` | Red text | Official `Alert::error` + `Button` | Adopted | Message, retry, safe detail |
| Connection row | `src/features/providers/connections_view.rs` | Hand-built row and status text | Official `Tag` + `Button` + provider badge | Adopted | Rename/rotate/models/recover/reconnect/disconnect/delete actions, busy lock, aria labels |
| Connection form | `src/features/providers/connections_view.rs` | Hand-built field stacks | Official `Form`, `Field`, `Input`, `RadioGroup`, `Alert`, `Button` | Adopted | Connect/rotate/rename/custom/delete flows, transient key clearing, blocked duplicate submit |
| Custom provider protocol choice | `src/features/providers/connections_view.rs` | Two outline `Button`s | Official `RadioGroup` + `Radio` | Adopted | OpenAI/Anthropic-compatible choice, id hooks |
| Model list | `src/features/providers/connections_view.rs` | Hand-built rows; spinner loading | Official `Marker` (loading), `Alert::error`, `Button` | Adopted | Model list, source line, use-in-chat, refresh |

## Catalogue components not needed by current OpenAgent surfaces

These official components are available through `gpui_kit::component` and are
documented here for future features rather than inserted decoratively:
`Accordion`, `AlertDialog`, `Breadcrumb`, `Calendar`/`DatePicker`,
`Carousel`, `Chart`/`Plot`, `Checkbox`, `ColorPicker`, `Combobox`,
`Command`, `Diff`, `Dock`, `GroupBox` variants (adopted where grouping is
real), `List` delegates, `Pagination`, `Progress`, `Questionnaire`,
`Rating`, `Resizable`, `Sheet`, `Slider`, `Speech`, `Stepper`, `Switch`,
`Table`/`DataTable`, `TabBar`, `Toolbar`, `Tree`, `VirtualList`, `Notification`.

## Documented exceptions and their evidence

1. **Native Windows window frame (not GPUI Kit `TitleBar`).** The shell opens a
   normal resizable window with `TitlebarOptions`, preserving OS dragging,
   snapping, minimise/maximise/close and window state. `TitleBar` is the
   optional custom client-side frame
   (`apps/desktop/native/src/platform/mod.rs`); replacing the native frame is
   not required by OpenAgent and would change window behaviour the release
   rehearsal verified.
2. **Settings navigation is an official `Button` list, not `setting::Settings`.**
   `gpui_kit::component::setting::SettingGroup::render` and the page sidebar
   items are crate-private (`pub(super)`) and the sidebar assigns row ids by
   menu position, so the shell cannot keep the stable `settings-*` element ids
   the accessibility tests and the `200%` min-window contract rely on, and its
   fixed `250px` sidebar cannot collapse at the documented `720×520` minimum.
   The settings surface therefore composes the official `Form`, `Field`,
   `GroupBox`, `RadioGroup`, `Select`, `Kbd`, `DescriptionList`, `Alert` and
   `Button` components directly.
3. **Provider brand marks.** `src/features/providers/brand.rs` renders bundled
   provider SVG logos with the official `Icon` component (or initials fallback)
   inside an official row; the logo source is an application asset, not a
   generic component.
4. **Inline delete confirmation.** Deleting a connection keeps the inline
   confirmation panel (official `Alert::warning`, `Field`, `Button`) instead of
   `AlertDialog` so the existing blocking confirmation flow and its tests stay
   intact; nothing is destroyed without an explicit `Delete` activation.
5. **Agent approvals use `Dialog`, questionnaires stay unused.** The host
   approval dialog (`apps/desktop/native/src/features/workspace/mod.rs`
   `render_approval`) composes the official `Dialog`, `Alert::warning`,
   `DescriptionList` and `Button` components for the tool, risk, exact action
   preview and expiry, with Approve once / Approve for session / Deny actions
   and stable ids (`approval-approve-once`, `approval-approve-session`,
   `approval-deny`). `gpui_kit::component::questionnaire` remains available but
   unused because the sidecar exposes no agent questionnaire contract.
