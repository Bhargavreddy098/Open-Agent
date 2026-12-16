> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.

# Feature Specification: OpenAgent Frontend Design System and Engineering Foundation

**Feature Branch**: `009-frontend-design-foundation`

**Created**: 2026-12-09

**Status**: Clarified (Ready for Planning)

**Input**: User description: "Establish a production-grade, specification-driven frontend foundation for the existing OpenAgent application using OpenCode's design governance, UI/UX engineering discipline, shared component architecture, and testing practices as reference material, adapted to OpenAgent's existing architecture, approved visual design, and product requirements."

## Current State Audit: Existing Capabilities, Gaps, Proposed Improvements, and Unresolved Decisions

Inspection of the existing OpenAgent desktop application (`apps/desktop/src/**`), native shell (`apps/desktop/src-tauri/**`), sidecar runtime (`apps/sidecar/**`), test suites (`apps/desktop/test/**`), and governance artifacts (`docs/frontend-architecture.md`, `docs/architecture-coverage.md`, `docs/brand-design-reference.md`, `specs/008-desktop-brand-foundation/*`) establishes the following baseline:

### Existing Capabilities (Verified in Repository)

- **Runtime & Process Boundaries**: Tauri v2 shell (`apps/desktop/src-tauri`, `1024×720` default window in `tauri.conf.json`) supervises the loopback Bun sidecar (`127.0.0.1:0`, Bearer + Origin auth, `SecretStore` vault). `apps/desktop/src/transport/tauri-ipc.ts` provides typed IPC (`get_sidecar_connection`, `get_sidecar_status`, `restart_sidecar`, `open_external_url`) and `isBrowserPreview` detection (`__TAURI_INTERNALS__`). `apps/desktop/src/transport/sidecar-client.ts` enforces typed HTTP/SSE transport with `AbortSignal`.
- **Theme & Token Authority**: `apps/desktop/src/main.tsx` wraps `<App />` in Astryx `<Theme>` and loads `@astryxdesign/core/reset.css` and `@astryxdesign/core/astryx.css`. `apps/desktop/src/astryx-themes.ts` and `apps/desktop/src/themes/openagent/openagentTheme.ts` (`defineTheme`) define the active `openagent` light theme; `apps/desktop/src/tokens.css` defines CSS `@theme` aliases, thin scrollbar rules, and `#7665aa` `focus-visible` outlines; `apps/desktop/src/design-tokens.ts` defines approved `008` layout constants and platform shortcut helpers; `assets/Logo.svg` and `apps/desktop/src/assets/openagent-mark.svg` hold the canonical brand mark.
- **Application Shell & Views**: `App.tsx` hosts a two-region shell (`Sidebar` + inset `<main>` panel switching between `ChatPanel` and `SettingsView`) plus `ErrorBoundary` and global `⌘,`/`Ctrl+,` and `Esc` handling. `Sidebar.tsx` implements expanded (`240px`), intermediate (`220px` at `<=1050px`), and collapsed (`52px`) rail states with header toggle, `New Chat`, and bottom-anchored `Settings`. `SettingsView.tsx` renders horizontal `Models`, `Plugins`, and `Sidecar` tabs (`TabList`) inside the main panel.
- **Conversation & Provider Workflows**: `chat-session.ts` (`useChatSession`) owns draft, execution mode (`chat` | `agent`), transcript messages, `AbortController`, and agent run/tool state. `ChatPanel.tsx`, `ChatView.tsx`, and `ComposerModelPicker.tsx` render the `46px` header + status pill + token count, empty/preview/error states, user bubbles, `Markdown`, `CodeBlock`, `ChatToolCalls`, `Spinner`, `StatusDot`, `Banner`, HTTPS link confirmation, and `30×30px` Send/Stop swap. `SettingsModelsTab.tsx`, `PluginsPanel.tsx`, `SettingsSidecarTab.tsx`, `provider-aliases.ts`, `model-catalogs.ts`, and `provider-auth-session.ts` own provider auth, alias persistence (`localStorage` v1), model discovery, plugin CRUD, and sidecar diagnostics.
- **Automated Checks & Governance Foundations**: `scripts/lint.ts` enforces ESM, zero `any`, zero `@opencode/ai`, zero `@openagent/ai` in `apps/desktop`, exclusive `@astryxdesign/core/*` imports, and zero raw `<button>`/`<input>`/`<textarea>`/`<select>`/`<dialog>` tags. `apps/desktop/test/` provides `happy-dom`/RTL unit & streaming fixture tests plus native perf scripts (`apps/desktop/test/perf/`). `docs/frontend-architecture.md` and `docs/architecture-coverage.md` define 33 architectural concerns (`FE01`–`FE17`, `AI01`–`AI16`), and `.agents/skills/verify-openagent/SKILL.md` §7.4 defines Tauri WebView2 runtime verification.

### Missing Requirements & Identified Gaps

- **Fragmented Canonical Documentation**: Design, component, UI/UX, accessibility, motion, responsive, state/data-flow, testing, and coding-rule guidance are scattered across `docs/`, `specs/008-desktop-brand-foundation/`, `AGENTS.md`, and `apps/desktop/AGENTS.md`. Root `DESIGN.md` does not exist, and several requested canonical domains lack dedicated authoritative specifications.
- **Token & Asset Governance Gaps**: `openagentTheme.ts` defines `colorModes = ["light"]` without dark-theme semantic pairs or motion tokens; `design-tokens.ts`, `tokens.css`, and `openagentTheme.ts` duplicate overlapping geometry/color definitions; `Icons.tsx` uses inconsistent stroke widths (`1.4`/`1.5`/`1.6`) while `Sidebar.tsx` mixes custom `Icons.tsx` icons with Astryx built-in string icons; no documented `useId()` rule existed prior to Constitution v1.3.0 for SVG `<pattern>`/`gradient` elements.
- **Component Contract & UI/UX Gaps**: Reusable component contracts (props, states, keyboard/ARIA, focus restoration, placement) are not consolidated; split buttons and loading skeletons have no defined contracts; `ChatView.tsx` has no Retry button on retryable error banners (`message.error.isRetryable`), no unified copy-confirmation pattern, no interactive human-in-the-loop tool approval prompt, and no artifact/multi-session navigation UI; `App.tsx` unmounts `ChatPanel` when opening `SettingsView`, losing `ChatView` scroll position and `followStream` state on return.
- **Performance, Motion & Responsive Gaps**: `useChatSession` updates React state per SSE `text-delta` without frame-level batching; long transcripts, large diffs, and huge tool outputs lack windowing/progressive rendering budgets; motion/spring tokens and `prefers-reduced-motion` animation tests are missing; `tauri.conf.json` lacks documented minimum window constraints and full responsive/container-query rules; native Windows WebView2 profiling baseline remains blocked by error `0xc5585011`.
- **Testing & Acceptance Gaps**: Automated visual regression across target desktop viewports/`200%` text scaling, automated accessibility/contrast/focus-restoration assertions, and automated/repeatable actual Desktop runtime E2E verification beyond `happy-dom` unit suites are incomplete.

### Proposed Improvements

- Consolidate a single canonical token and theme authority (retiring duplicate geometry/color declarations across `design-tokens.ts` and `tokens.css`), unify icon stroke/sizing standards, and establish motion, elevation, border, and state tokens.
- Document formal visual, behavioral, and accessibility contracts for all shared primitives and composite components, including missing patterns (split button, skeleton loader, copy confirmation, retry action, and future-ready contracts for approvals/artifacts/sessions).
- Preserve conversation scroll position and active chat state seamlessly across `Chat` <-> `Settings` navigation without remounting or losing focus.
- Introduce frame-level streaming delta batching, bounded output/diff rendering, deterministic subscription/scroll governance, and container-query adaptation (`@container`) inside narrowed panes.
- Establish a complete canonical frontend documentation suite, automated accessibility/visual/stability checks, and repeatable actual Tauri Desktop runtime verification gates.

### Binding Foundation Scope & Deferred Boundaries

All three foundational scope questions (Q1–Q3) are resolved below under `## Clarifications`:

1. **Dark Theme Scope (Q1 — Option A)**: Define the complete semantic theme-token architecture and theme-switching contract so components need no redesign for future dark mode, while retaining **light mode** as the only approved and shipped theme. No dark palette is invented or exposed in UI; dark-mode implementation and visual acceptance are deferred to a dedicated future feature.
2. **Agent & Session Workflows (Q2 — Option A)**: Separate **contract definition** (standardized UI/UX, accessibility, state-ownership, and transport contracts for multi-session navigation, interactive tool approvals, session persistence, and artifact/diff viewing) from **operational implementation** on existing supported surfaces (token consolidation, component reuse, scroll continuity, streaming delta batching, accessibility, Retry/copy contracts, documentation, and testing). Zero speculative backend APIs, fake UI controls, or sidecar/Tauri/gateway/orchestrator/harness/sandbox contract modifications.
3. **Canonical Documentation Topology (Q3 — Option A)**: Establish modular frontend documentation under `docs/frontend/` covering all 11 requested frontend concerns, anchored by root `DESIGN.md` (design governance entry point), root `AGENTS.md`, `apps/desktop/AGENTS.md`, `docs/frontend-architecture.md`, and `docs/architecture-coverage.md`, with exactly one canonical owner per rule, architectural decision, and component contract.

## Clarifications

### Session 2026-12-09

- Q: How should dark theme support be scoped for `009-frontend-design-foundation`? → A: **Option A** — Define a complete semantic theme-token architecture and theme-switching contract while retaining light mode (`colorModes = ["light"]`) as the only approved and shipped theme; preserve all approved Feature `008` visual and branding decisions, ensure shared components need no redesign for future dark mode, do not invent or approve a dark palette, do not expose an incomplete dark-mode switcher, and defer dark palette implementation and visual acceptance to a dedicated future feature.
- Q: Should `009` specify contracts only for missing multi-session, interactive tool approval, retry, and artifact/diff workflows, or implement them in this feature? → A: **Option A** — Treat `009` as a frontend engineering and design-system foundation: define standardized visual, interaction, accessibility, state-ownership, and transport contracts for future multi-session navigation, interactive tool approvals, retry, session persistence, and artifact/diff viewing, while implementing applicable foundation improvements on existing supported surfaces (token consolidation, component reuse, scroll continuity, streaming delta batching, accessibility, Retry/copy contracts over existing endpoints, documentation, and testing) without speculative backend APIs, fake interactive controls, or modifications to sidecar, Tauri, Bifrost gateway, LangGraph orchestrator, OpenAgent harness, or Feature `007` sandbox contracts.
- Q: How should the 13 requested canonical frontend documentation deliverables be structured under `docs/` without duplication? → A: **Option A** — Establish modular frontend documents under `docs/frontend/` covering all 11 requested frontend concerns, using root `DESIGN.md` as the canonical design governance entry point, root `AGENTS.md` for repository-wide agent instructions, `apps/desktop/AGENTS.md` for Desktop-specific engineering and verification rules, and preserving/integrating `docs/frontend-architecture.md` and `docs/architecture-coverage.md` with exactly one canonical owner per rule, architectural decision, and component contract (cross-referencing instead of duplicating normative requirements).

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Future Agents & Designers Follow One Authoritative Frontend Source of Truth (Priority: P1)

A contributor or coding agent planning or modifying any desktop UI feature reads the canonical project documentation (`AGENTS.md`, root `DESIGN.md`, and canonical frontend architecture/design specs) and finds unambiguous semantic tokens, component contracts, UI/UX state rules, dependency boundaries, accessibility targets, and runtime verification procedures with zero conflicting authorities.

**Why this priority**: Without a single consolidated source of truth, every frontend feature drifts toward ad-hoc styling, duplicated components, broken accessibility, and discrepancies between previews and the Desktop app.

**Independent Test**: Can be verified independently by auditing the canonical documentation suite and design-token registry against every existing desktop surface and confirming an agent can trace token authority, state ownership, component contracts, and verification commands without consulting deprecated specs or guessing rules.

**Acceptance Scenarios**:

1. **Given** a contributor needs to add or restyle a desktop control, **When** they consult root `DESIGN.md` and the modular `docs/frontend/` specifications, **Then** every semantic color, typography role, spacing step, radius, border, elevation, icon rule, motion token, and component state contract has one canonical owner with zero contradictory duplicates.
2. **Given** a coding agent modifies presentation code or adds a feature, **When** pre-merge governance checks run, **Then** prohibited imports, unapproved raw controls, duplicate theme authorities, unapproved dark-mode switches, and undocumented deviations are rejected automatically.

---

### User Story 2 - Users Experience Consistent, Accessible, Responsive Desktop Shell & Conversation Workflows (Priority: P1)

A desktop user launches OpenAgent and interacts seamlessly across the collapsible navigation rail, conversation transcript, streaming responses, tool call logs, anchored composer, model selector, and Settings (`Models`, `Plugins`, `Sidecar`) using pointer or keyboard alone, with preserved scroll/draft/session state, clear loading/empty/error/disabled/success feedback, and full WCAG 2.2 AA compliance at `100%` and `200%` text scaling.

**Why this priority**: The desktop shell and conversation workbench are OpenAgent's core user-facing surface; layout shifts, lost scroll/draft state, clipped overlays, or inaccessible controls directly break daily usability.

**Independent Test**: Can be tested independently in both deterministic component/integration fixtures and the actual Tauri Desktop runtime across `1024×720`, `1280×720`, and `1440×900` viewports, `200%` text scaling, reduced motion, and keyboard-only navigation.

**Acceptance Scenarios**:

1. **Given** an active or scrolled conversation in the Chat view, **When** the user collapses/expands the sidebar or switches to Settings and returns to Chat, **Then** the conversation transcript, scroll position, active stream, draft text, and keyboard focus are preserved without restarting requests or jumping scroll.
2. **Given** an assistant response is streaming high-frequency text deltas and tool calls, **When** the user reads, scrolls up to inspect earlier output, types in the composer, or presses `Esc` / clicks Stop, **Then** the UI batches updates smoothly without freezing input, respects manual scroll-away from bottom, cancels idempotently, preserves partial content and draft, and announces status transitions without flooding screen readers.
3. **Given** a keyboard-only user opens a menu, model picker popover, confirmation dialog, or Settings tab, **When** they navigate with `Tab`/Arrow keys and dismiss via `Esc` or selection, **Then** focus stays trapped inside modals, overlays never clip inside scrollable regions, `aria-expanded` reflects open state, and focus returns reliably to the invoking trigger with a `>= 3:1` visible focus indicator.
4. **Given** a failed or retryable reply, empty provider state, loading catalog, or disabled control, **When** the state renders, **Then** accessible status banners, inline copy confirmation, Retry recovery (re-invoking existing sidecar chat/agent endpoints when retryable), loading indicators (`aria-busy`), and disabled states follow standardized UI/UX contracts without dead controls, fake approval buttons, or fabricated placeholder data.

---

### User Story 3 - Engineering & Verification Gates Guarantee Actual Desktop Runtime Fidelity (Priority: P2)

A reviewer or release gate verifies any frontend change using deterministic unit/integration suites, visual and accessibility regression checks, and actual Tauri Desktop runtime execution against the authenticated local sidecar—never relying on HTML previews or compilation alone.

**Why this priority**: Preventing drift between design previews, browser previews (`isPreview === true`), and the shipped Tauri WebView2 desktop app requires repeatable, automated, and runtime-backed acceptance gates.

**Independent Test**: Can be verified by executing the full quality-gate pipeline (`typecheck`, `lint`, offline workspace tests, design-system doctor, Rust checks, accessibility/visual checks, and actual Tauri Desktop runtime verification flows) and confirming revision-scoped evidence and explicit blocker tracking.

**Acceptance Scenarios**:

1. **Given** a frontend change passes compilation (`vite build`, `tsc`, `cargo build`), static HTML preview, or Vite browser preview (`isPreview === true`), **When** release verification runs, **Then** the change MUST NOT be marked complete until end-to-end flows are verified inside the actual supported Tauri v2 WebView2 Desktop runtime connected to the authenticated Bun sidecar (with any environmental limitation explicitly documented as an open gate).
2. **Given** a long transcript, large code block, or rapid streaming session runs on the supported desktop viewport, **When** performance and stability checks execute, **Then** layout shift remains zero, input latency and commit costs remain within budget, and repeated open/cancel/navigation cycles leave zero leaked subscriptions or timers.

---

### Edge Cases

- What happens when a user switches between `Chat` and `Settings` while a long conversation is scrolled above the bottom or actively streaming? (Scroll position, `followStream` intent, active stream, and draft MUST survive without unmounting/losing transcript state.)
- What happens when a user opens the model selector popover or a dropdown menu near a narrow window edge or inside a scrollable container? (Shared placement MUST keep the overlay visible in the top/portal layer without clipping.)
- What happens when high-frequency SSE text deltas, interleaved tool calls, and an interrupted EOF or user `Esc` cancellation arrive concurrently? (Batched rendering MUST flush terminal state cleanly, reject stale deltas, and leave partial text + draft intact.)
- What happens when long unbroken file paths, wide tables, large code blocks, or oversized tool outputs render at `1024×720` or `200%` text scale? (Technical blocks MUST scroll within bounded containers while keeping the composer, Stop control, and navigation reachable with zero horizontal page overflow.)
- What happens when single-key shortcuts or global keys (`Esc`, `⌘,`/`Ctrl+,`, `⌘/`/`Ctrl+/`) are pressed during IME composition, inside text inputs, or while a modal dialog is open? (IME composition MUST be ignored, non-global single-key shortcuts MUST skip editable fields, and modal dialogs MUST consume `Esc` before view-level handlers.)
- What happens when `localStorage` holds corrupt or legacy-versioned UI preferences (e.g., provider aliases or layout preferences)? (Owning persistence boundary MUST validate schema/version and recover safely without storing raw secrets or crashing.)
- What happens when an optional theme-mode token or unshipped feature contract (dark palette, multi-session sidebar list, interactive tool approval, or artifact drawer) is referenced during planning or implementation? (The semantic contract stays documented in canonical specs, while shipped UI keeps `light` mode only and exposes zero incomplete toggles, dead buttons, or speculative backend calls.)
- What happens when desktop verification runs outside Tauri (`isPreview === true`) or when an OS profiling/UIA capability is unavailable? (Preview mode MUST clearly disable/label native-only actions, and missing Desktop runtime checks MUST remain explicitly open rather than marked passed.)

## Requirements *(mandatory)*

### Functional Requirements

#### 1. Design System & Token Authority

- **FR-001 (Single Token & Theme Authority)**: The frontend MUST consolidate all colors, typography roles, spacing (`4px` base rhythm), sizing, borders, radii, elevation shadows, z-index/layering, motion timings, and layout geometry tokens under one canonical theme authority, retiring duplicate/conflicting token definitions across legacy helper files while preserving previously approved Feature `008` visual geometry and palette decisions.
- **FR-002 (Semantic Theme Architecture & Light-Mode Authority)**: The design system MUST define a complete semantic token architecture and theme-switching contract (`ThemeMode` / semantic surface, ink, border, accent, status, focus, and elevation roles) so future dark-mode adoption requires zero component redesign or raw color literals in components. **Light mode** (`colorModes = ["light"]`) MUST remain the **only approved and shipped theme** in `009`, preserving all approved Feature `008` visual and branding decisions. Implementations MUST NOT invent or approve an unreviewed dark color palette, expose an incomplete dark-mode switcher in the UI, or assume hardcoded `#fff`/`#000` values inside components. Dark palette approval and full dark-mode visual acceptance are deferred to a dedicated future feature.
- **FR-003 (Typography & Licensed Fonts)**: The design system MUST define semantic typography roles (display/page headings, section titles, body prose, UI labels, supporting metadata, and monospace code/paths/tabular numbers) using verified, properly licensed or open-source font stacks with documented fallback metrics and `>= 12px` minimum meaningful UI text sizing.
- **FR-004 (Iconography & SVG Hygiene)**: All UI icons MUST resolve from a single shared icon registry or approved design-system icon primitives, rendered in `currentColor` with standardized sizes and stroke weights (`1.5px` standard UI icons, `1.25px` compact chevrons/inline cues where applicable). Any SVG `<pattern>`, `<clipPath>`, or gradient MUST generate a per-instance unique ID to prevent cross-instance paint collisions, and canonical OpenAgent brand marks (`assets/Logo.svg` / `openagent-mark.svg`) MUST be preserved.

#### 2. Component System & Standardized Contracts

- **FR-005 (Exclusive Shared Primitives & Composite Contracts)**: Every UI control MUST reuse approved design-system primitives or documented OpenAgent composite components—prohibiting raw HTML form/dialog controls, competing UI component libraries, and duplicated component markup.
- **FR-006 (Required Component Contract Coverage)**: The Component Specification MUST define standardized visual, behavioral, keyboard, ARIA, focus-management, and state contracts (`default`, `hover`, `focus-visible`, `active`, `selected`, `loading`/`aria-busy`, `empty`, `error`, `disabled`/`aria-disabled`, `success`) for:
  - **Core Controls**: Buttons (primary, secondary, ghost, destructive, icon-only), Split Buttons (joined default action + disclosure trigger, never orphaned chevron), Inputs (text, search, masked secret with transient clear-on-submit), Textareas (auto-sizing bounded composer input), Selects / Comboboxes, Checkboxes, Segmented Controls, and Copy Triggers (with in-place `"Copied"` live-region confirmation).
  - **Navigation & Containers**: Sidebar Navigation Items (expanded label + collapsed icon-only with tooltip), Tabs (`TabList`), Panels / Cards, Dividers, Badges (count/status roles only), and Code Blocks / Markdown / Tool Call Accordions.
  - **Overlays & Feedback**: Popovers / Dropdown Menus (viewport-aware placement and top-layer/portal rendering, icon/label alignment rules), Tooltips (accessible delay, trigger attachment, disabled-safe), Modal Dialogs / AlertDialogs (focus trap, `Esc` dismissal, trigger focus restoration), Banners / Inline Alerts, Spinners, Status Dots, and Content Skeletons (zero-CLS loading placeholders).

#### 3. Application Shell & Navigation

- **FR-007 (Approved Two-Region Desktop Shell)**: The application MUST preserve the approved two-region desktop layout: flush left navigation rail (`240px` expanded, `220px` intermediate below `1050px`, `52px` collapsed icon rail with collapse toggle exclusively in the sidebar header and bottom-anchored `Settings`), `6px`-inset layered main panel (`12px` radius, `1px` hairline border, restrained elevation), `46px` content header (without duplicate sidebar toggle), and `820px` max content width for transcript and Settings containers.
- **FR-008 (Settings & Overlay Navigation)**: `Settings` MUST render `Models`, `Plugins`, and `Sidecar` exclusively as horizontal tabs inside the main panel while keeping the left navigation rail visible. Global shortcuts (`⌘,`/`Ctrl+,`, `⌘/`/`Ctrl+/`, `Esc`) MUST obey modal precedence, IME composition guards, and focus restoration back to the invoking trigger.
- **FR-009 (Shell State Continuity)**: Toggling sidebar collapse, resizing the window, or navigating between `Chat` and `Settings` MUST preserve active conversations, streaming runs, composer draft, scroll position, and selected navigation state without remounting active sessions or firing unintended runtime requests.
- **FR-010 (Panel Resizing Constraints)**: Where resizable panes or split containers are introduced or evaluated, resizing MUST obey explicit minimum/maximum panel widths, persist validated user-chosen widths cleanly, and maintain composer, header, and navigation reachability without overlapping controls.

#### 4. Agent & Conversation UI

- **FR-011 (Streaming Transcript & Tool Execution)**: The conversation surface MUST render user prompts, streaming assistant markdown, bounded code blocks (with copy confirmation), turn/run metadata, active status indicators (non-interactive running indicator), and expandable tool call inputs/outputs ordered deterministically by run and turn identity.
- **FR-012 (Cancellation, Errors, Retry & Copy Confirmation)**: Active chat or agent runs MUST expose an accessible, stationary `30×30px` Send <-> Stop swap (`"Stop response"` label + tooltip) alongside `Esc` cancellation. Cancellation MUST be idempotent across rapid clicks/keystrokes and preserve partial output and user draft. Failed or interrupted replies MUST surface structured, redacted error banners; retryable failures (`isRetryable === true`) MUST implement an accessible client-side Retry action that re-invokes the existing sidecar chat/agent request contract (`POST /v1/chat/stream` or `POST /v1/agent/run`) without modifying backend protocols. Copy actions (such as code block headers) MUST confirm in place via a live-region status cue without layout shift.
- **FR-013 (Contract Definition vs. Implemented Foundation Scope for Agent & Session Workflows)**: The foundation MUST cleanly separate **documented future contracts** from **implemented foundation work**:
  - **Documented Contracts (No Operational Implementation in `009`)**: Canonical frontend specs MUST define standardized visual, interaction, accessibility, state-ownership, and transport contract shapes for future multi-session navigation, session persistence across restarts, interactive human-in-the-loop tool approvals, and dedicated artifact/diff viewing so future features integrate consistently.
  - **Implemented Foundation Work (Existing Supported Surfaces Only)**: Implementation in `009` MUST deliver foundation improvements on existing supported surfaces—single-authority token consolidation, component reuse and contract alignment, `Chat` <-> `Settings` scroll and session continuity, frame-level SSE delta batching, WCAG 2.2 AA accessibility alignment, Retry on retryable failures over existing sidecar endpoints, in-place copy confirmation, canonical documentation, and automated + actual Desktop runtime verification.
  - **Prohibited Premature Work**: `009` MUST NOT introduce speculative backend APIs, fake interactive controls (such as non-functional session lists, fake approval buttons, or placeholder artifact tabs), or any modification to existing sidecar, Tauri, Bifrost gateway, LangGraph orchestrator, OpenAgent harness, or Feature `007` sandbox contracts.

#### 5. UI/UX Engineering & Interaction Consistency

- **FR-014 (Consistent State & Overlay Mechanics)**: Triggers opening popovers, menus, or dialogs MUST bind `aria-expanded` to open state; loading triggers MUST bind `aria-busy`; disabled controls MUST suppress hover/press effects and short-circuit `aria-disabled` handlers. Menus/popovers MUST open via shared viewport-aware placement without clipping in scroll containers and close on `Escape`, outside click, or selection.
- **FR-015 (Scrolling & Scroll Restoration)**: The conversation viewport MUST track user scroll-away intent (`followStream`) without forcing scroll jumps on load or while reading history, and MUST restore scroll position accurately when returning from `Settings` or re-rendering existing messages.
- **FR-016 (Truthful UI & Unshipped Feature Discipline)**: Shipped surfaces MUST NOT contain dead controls, unimplemented placeholder buttons, or fabricated progress/mock data; unshipped capabilities MUST remain explicitly absent or gated behind documented feature flags.

#### 6. Frontend Architecture, State & Data Flow

- **FR-017 (Unidirectional Architecture & Stack Retention)**: The frontend MUST retain the existing `Tauri v2` + `React 19` + `@astryxdesign/core/*` + layout-only `Tailwind CSS` + `Bun` sidecar architecture with explicit unidirectional dependency layers: Shell (`src-tauri` + `App.tsx`) -> Feature Modules (`components/*`) -> Shared Primitives & Tokens (`@astryxdesign/core/*`, `Icons.tsx`, `openagentTheme.ts`) -> State Owners (`chat-session.ts`, `provider-auth-session.ts`, `model-catalogs.ts`, `provider-aliases.ts`) -> Transport (`sidecar-client.ts`, `tauri-ipc.ts`).
- **FR-018 (Authoritative State Ownership & Persistence)**: The specification MUST explicitly assign one authoritative owner and lifecycle boundary for: local UI state (popover open, form inputs, active tab), shared UI state (surface, sidebar collapse, selected provider/model), server/sidecar state (providers, plugins, model catalogs, sidecar status), persistent UI settings (versioned/validated local storage with migration and corrupt-data fallback), active session state (draft, transcript, mode), and transient execution state (`AbortController`, `runId`, streaming deltas).
- **FR-019 (Backend, Gateway, Orchestrator, Harness & Sandbox Preservation)**: `apps/desktop` MUST retain zero `@openagent/ai` imports and zero raw secret storage/logging. All AI execution, Bifrost gateway routing, LangGraph orchestration, OpenAgent harness execution, MCP connections, tool authorization, and Feature `007` secure execution sandbox boundaries MUST remain exclusively inside `apps/sidecar` and `apps/desktop/src-tauri`, accessed solely over authenticated loopback HTTP/SSE and typed Tauri IPC without contract alterations.

#### 7. Accessibility, Responsive Design, Motion & Performance

- **FR-020 (WCAG 2.2 AA Accessibility)**: Every interactive workflow MUST support keyboard-only operation, accurate accessible names, semantic roles, visible `>= 3:1` non-overlapping `focus-visible` outlines, `>= 4.5:1` normal text and `>= 3:1` large/UI contrast, non-color status cues, `aria-hidden="true"` decorative SVGs, modal focus trapping and trigger focus restoration, bounded polite live-region announcements (never per-delta), `200%` text scaling without clipping, and `prefers-reduced-motion: reduce`.
- **FR-021 (Desktop Responsive & Container-Aware Adaptation)**: Responsive rules MUST govern supported desktop window sizes (`1024×720` default minimum target, `1280×720` compact, `1440×900` standard, plus documented minimum usable desktop bounds), sidebar breakpoint adaptation (`240px` / `220px` / `52px`), container-width adaptation (`@container`) inside narrowed workspace/settings panes, and horizontal/vertical overflow containment. Mobile and touch-specific behaviors MUST be explicitly marked **out of scope** unless desktop touch/tablet targets are separately adopted.
- **FR-022 (Motion & Rendering Stability)**: Motion MUST use composite-only properties (`transform`, `opacity`), standardized durations/easings, reduced-motion fallbacks, and off-screen/background pausing. High-frequency SSE streaming MUST batch presentation commits cleanly without dropping control/terminal events, long transcripts/diffs/code blocks MUST enforce bounded rendering or windowing budgets, and all timers, listeners, and `AbortController`s MUST release deterministically on cancel or unmount.

#### 8. Testing, Runtime Verification & Canonical Documentation

- **FR-023 (Multi-Layer Verification & Actual Desktop Runtime Gate)**: Verification MUST combine unit/component tests, transport/contract tests, visual comparison checks, automated accessibility checks, and **Actual Desktop Runtime Verification** inside the supported Tauri v2 WebView2 Desktop shell connected to the authenticated Bun sidecar. Standalone HTML previews, static screenshots, successful compilation (`vite build`, `tsc`, `cargo build`), and browser-only previews (`isPreview === true`) MUST NOT be treated as sufficient evidence of Desktop application completion.
- **FR-024 (Modular Canonical Documentation Suite & Single-Owner Rule)**: Canonical documentation MUST follow a modular, zero-duplication topology with exactly one canonical owner per rule, architectural decision, and component contract (cross-referencing instead of duplicating normative text):
  - **Root `DESIGN.md`**: Canonical design governance entry point and index linking to `docs/frontend/`.
  - **Root `AGENTS.md`**: Repository-wide agent instructions and Spec Kit / architectural gates.
  - **`apps/desktop/AGENTS.md`**: Desktop-specific Astryx, UI engineering, and verification rules.
  - **`docs/frontend-architecture.md` & `docs/architecture-coverage.md`**: Preserved and integrated 33-concept system design catalog and feature coverage matrix.
  - **`docs/frontend/`**: Modular canonical topic documents covering all 11 requested frontend concerns:
    1. Frontend System Design (integrated with `docs/frontend-architecture.md`)
    2. Design System (`docs/frontend/design-system.md`)
    3. Component Specification (`docs/frontend/components.md`)
    4. UI/UX Guidelines (`docs/frontend/ui-ux-guidelines.md`)
    5. Frontend Architecture (`docs/frontend/architecture.md`)
    6. State and Data Flow (`docs/frontend/state-and-data-flow.md`)
    7. Responsive Design (`docs/frontend/responsive-design.md`)
    8. Accessibility (`docs/frontend/accessibility.md`)
    9. Animation System (`docs/frontend/animation-system.md`)
    10. Frontend Testing (`docs/frontend/testing.md`)
    11. Frontend Coding Rules (`docs/frontend/coding-rules.md`)

### Non-Functional Requirements

- **NFR-001 (Constitution v1.3.0 & Prior Feature Preservation)**: All specifications, plans, components, documentation, and tests MUST satisfy OpenAgent Constitution v1.3.0 Core Principles I–VII and Frontend Principles I–X, preserving Feature `007` sandbox/sidecar security boundaries and Feature `008` approved visual and branding decisions.
- **NFR-002 (Visual & Accessibility Precedence)**: Whenever decorative visual fidelity conflicts with WCAG 2.2 AA accessibility or security, accessibility and security MUST take precedence, with every variance recorded in the Visual Deviation Register.
- **NFR-003 (Offline CI Determinism & Revision-Scoped Evidence)**: Automated CI tests MUST run deterministically offline against local fixtures without live provider keys, and feature closure MUST cite revision-scoped commands, scopes, and observed pass results—explicitly marking any blocked or unverified items as open.

### Key Entities

- **Design Token & Theme Authority**: Centralized semantic palette, typography, spacing, radius, border, elevation, layout geometry, and motion definitions governing active `light` surfaces plus the future-ready theme-switching contract without an unapproved dark palette.
- **Component Contract**: Formal specification of a shared primitive or composite component covering variants, interactive states, keyboard/ARIA semantics, focus behavior, and ownership.
- **Workbench Shell State**: Authoritative presentation state covering active surface (`chat` | `settings`), active settings tab, sidebar collapse state, selected provider/model, and saved scroll/focus restoration anchors.
- **Conversation & Execution State**: Authoritative session state covering execution mode, draft prompt, ordered messages, active request `AbortController`, sidecar `runId`, tool call lifecycle entries, and terminal/error states.
- **Verification Evidence Record**: Revision-scoped record linking automated checks, visual/accessibility reviews, and actual Desktop runtime verification outcomes (or open blockers) to matrix concept IDs.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001 (Single Canonical Source of Truth)**: 100% of active desktop design tokens, component contracts, future workflow contracts, UI/UX interaction rules, state owners, accessibility rules, motion rules, and testing gates are documented across root `DESIGN.md`, `AGENTS.md`, `apps/desktop/AGENTS.md`, `docs/frontend/*`, `docs/frontend-architecture.md`, and `docs/architecture-coverage.md` with exactly one canonical owner per normative rule and zero conflicting token values or duplicate component authorities across docs or source files.
- **SC-002 (Component & Boundary Compliance)**: 100% of desktop UI source files pass automated static conformance checks (zero forbidden competing UI libraries, zero unapproved raw HTML interactive controls, zero `@openagent/ai` imports, zero raw secret persistence, zero unapproved dark-mode toggles or fake controls, and 100% shared icon & unique SVG ID compliance).
- **SC-003 (WCAG 2.2 AA & Keyboard Completeness)**: 100% of primary desktop workflows (sidebar toggle, view switching, model selection, prompt send/stop, Settings `Models`/`Plugins`/`Sidecar`, and modal dismissal) are completable by keyboard alone with `>= 4.5:1` normal text contrast, `>= 3:1` UI boundary and `focus-visible` contrast, verified focus restoration, zero clipped or overlapping controls at `200%` text scaling across `1024×720`, `1280×720`, and `1440×900`, and `prefers-reduced-motion: reduce` compliance.
- **SC-004 (Rendering Stability & Streaming Responsiveness)**: Desktop UI achieves zero avoidable cumulative layout shift during load, Send/Stop transitions, and Settings switches; preserves conversation scroll position across navigation; leaks zero active subscriptions, timers, or abort listeners across 10 open/cancel/navigation cycles; and meets measured streaming input-to-render responsiveness budgets (staying within `<= 100 ms` p95 / baseline tolerance on deterministic 1,000-delta streaming + typing workloads).
- **SC-005 (Actual Desktop Runtime & Evidence-Based Closure)**: 100% of applicable concepts in `docs/architecture-coverage.md` (`feature-009-frontend-design-foundation`) have passing revision-scoped automated checks, green workspace build/typecheck/lint/Rust gates, zero uncaught console or page errors, and verified end-to-end execution inside the actual supported Tauri v2 WebView2 Desktop runtime connected to the authenticated local sidecar—never satisfied by standalone HTML previews, browser-only screenshots, or compilation alone (with any unverified environmental check explicitly recorded as open).

## Scope Boundaries & Assumptions

- **In Scope**: Modular canonical documentation (`DESIGN.md`, `AGENTS.md`, `apps/desktop/AGENTS.md`, `docs/frontend/*`, `docs/frontend-architecture.md`, `docs/architecture-coverage.md`), semantic theme-token architecture (light shipped + dark-ready contract), reusable component & future-workflow contracts, and foundation improvements to existing supported desktop surfaces (token consolidation, scroll continuity across `Chat` <-> `Settings`, frame-level SSE delta batching, accessibility alignment, Retry on retryable failures over existing endpoints, in-place copy confirmation, and automated + actual Desktop runtime verification).
- **Explicitly Excluded / Absent**: Implementing dark-mode palettes or exposing an incomplete theme switcher (Q1), implementing multi-session navigation/persistence, interactive human tool-approval flows, or artifact/diff drawers (Q2), modifying `apps/sidecar`, `packages/ai`, `apps/desktop/src-tauri`, Bifrost, LangGraph, harness, or Feature `007` sandbox contracts, mobile/touch platform builds (Android/iOS/mobile web), public marketing-website SEO/static-HTML/funnel analytics patterns, replacing React/Tauri/Astryx, or shipping dead/placeholder UI controls.
- **Assumptions**: Desktop targets Windows/macOS/Linux Tauri v2 WebView shells (`1024×720` minimum default window, `1280×720` and `1440×900` standard verification viewports); browser Vite preview (`isPreview === true`) remains a non-authoritative development convenience only.

### Deferred Features & Future Scope

| Deferred Item | Scope Boundary in `009` | Accountable Trigger for Future Feature |
|---|---|---|
| **Dark Theme Palette & UI Switcher** (Q1) | Semantic token architecture & switching contract defined; `light` stays sole shipped mode | Dedicated dark-theme feature spec with approved dark visual reference and AA contrast verification |
| **Multi-Session Navigation & Persistence** (Q2) | UI/UX, state-ownership, and sidebar/header contracts documented; single in-memory session preserved | Dedicated session-history feature spec defining sidecar persistence and list/search UX |
| **Interactive Human-in-the-Loop Tool Approvals** (Q2) | Approval prompt, denial/expiry, and focus/keyboard contracts documented; no speculative endpoints or fake buttons | Dedicated agent-approval feature spec coordinating sidecar approval protocol and desktop prompt UI |
| **Dedicated Artifact & Diff Viewer Panel** (Q2) | Layout/pane, bounded scrolling, and windowing contracts documented; inline `Markdown`/`CodeBlock` preserved | Dedicated artifact/diff feature spec defining artifact model and workspace panel UX |

## Frontend Architecture Impact *(mandatory for every feature, including backend-only work)*

- **Impact Summary**: This feature establishes the governing modular documentation (`DESIGN.md` + `docs/frontend/*`), semantic theme architecture, component and future-workflow contracts, and targeted presentation-layer improvements across `apps/desktop` (`App.tsx`, `Sidebar`, `ChatPanel`, `ChatView`, `ComposerModelPicker`, `SettingsView`, `SettingsModelsTab`, `PluginsPanel`, `SettingsSidecarTab`, `ErrorBoundary`, `Icons.tsx`, theme/token files, `chat-session.ts`, `provider-auth-session.ts`, `model-catalogs.ts`, `provider-aliases.ts`, `sidecar-client.ts`, `tauri-ipc.ts`) while enforcing AST lint rules and actual Desktop runtime verification. Existing `apps/sidecar` HTTP/SSE, `packages/ai`, Bifrost gateway, LangGraph orchestrator, OpenAgent harness, Feature `007` sandbox, and `apps/desktop/src-tauri` IPC/vault security contracts remain completely unchanged, and Feature `008` approved visual decisions remain preserved.
- **Coverage Matrix Entry**: [docs/architecture-coverage.md#feature-009-frontend-design-foundation](../../docs/architecture-coverage.md#feature-009-frontend-design-foundation) — classifies all 33 concepts (`FE01`–`FE17`, `AI01`–`AI16`) with measurable criteria and planned automated/runtime checks.
- **Reuse & Exclusions**: Reuses and evolves OpenAgent's existing `@astryxdesign/core/*` composition, `openagentTheme.ts` (`defineTheme`), `useChatSession`, `createSidecarClient`, `createTauriIpcBridge`, `scripts/lint.ts`, and `verify-openagent` harness. Explicitly excludes speculative abstractions, competing UI libraries, mobile-only touch paradigms, and website-specific infrastructure.
