# Implementation Plan: OpenAgent desktop brand foundation (Reference-Fidelity Revision)

**Branch:** `008-desktop-brand-foundation` · **Date:** 2026-12-09 · **Spec:** [spec.md](spec.md) · **Authoritative Visual Reference:** [preview.html](preview.html) · **Master Brand Mark:** [Logo.svg](../../assets/Logo.svg) · **Supporting Reference:** [brand-design-reference.md](../../docs/brand-design-reference.md)

## Summary

Deliver reference-fidelity desktop UI refinement matching the latest [preview.html](preview.html) across OpenAgent's existing workflows while preserving [Logo.svg](../../assets/Logo.svg) branding, WCAG 2.2 AA accessibility, sidecar execution authority, OS vault isolation, and Constitution v1.2.0 compliance. Work proceeds strictly through **two mandatory blocking pre-implementation gates followed by three vertical slices**:

- **Gate Phase (Blocking Pre-Implementation):**
  - **Gate 1:** Resolve Windows profiling permission blocker (`0xc5585011`), capture the unmodified native streaming `baseline p95` at `1280×720` WebView2 client px via `apps/desktop/test/fixtures/perf-baseline-sidecar.ts`, and record `min(100 ms, baseline p95 × 1.10)` in [baseline.md](baseline.md).
  - **Gate 2:** Produce native-adapted Chat (expanded & collapsed sidebar) and Settings comparison previews at `1280×720` and `1440×900` (representative OpenAgent data, zero browser mockup outer frame), complete the **Visual Deviation Register**, and obtain explicit reviewer approval in [visual-review.md](visual-review.md).
  - **Hard Rule:** **Do NOT modify production UI (`apps/desktop/src/**` or `apps/desktop/src-tauri/**`) until both gates pass.**
- **Slice 1 (P1 — Story 1 MVP):** Consolidate the single Astryx theme authority (`openagentTheme.ts` → `astryx-themes.ts`), retire legacy Swiss/parchment duplicates in `design-tokens.ts` and `tokens.css`, derive `Logo.svg`-based native bundle icons and sidebar mark, implement the flush `#f5f4f2` collapsible sidebar (`240px`/`220px`/`52px` with sidebar-header toggle only), clean `46px` content header, and `6px`-inset `#fdfdfd` main panel (`12px` all-around radius, `1px` `#efeeec` border) across Chat & Settings.
- **Slice 2 (P1 — Story 2):** Refine `ChatView` and `ChatPanel` to match `preview.html` (`820px` thread, `48px` gutters, `10px` / `344px` user bubble, `1.48` line height, `9px` / `58px` action-card styling for real actions, non-interactive running status, `16px` / `87px` `ChatComposer`, `26px` Chat/Agent `SegmentedControl` & model picker, and `30×30px` circular Send ↔ `"Stop response"` swap with `Tooltip` and `Escape` continuity).
- **Slice 3 (P2 — Story 3 & Release Closeout):** Refactor `SettingsView` to render `Models`, `Plugins`, and `Sidecar` exclusively as horizontal `@astryxdesign/core/TabList` tabs (`7px` radius) inside the `#fdfdfd` inset `820px` container while keeping the main left sidebar visible with `Settings` selected; adapt `SettingsModelsTab` inside the `820px` container using available-content-width (`@container`) layout switching between a `220px` nominal provider roster + flexible (`max-width: 640px`, shrinkable `min-w-0`) form and an accessible stacked layout without remounting or losing focus/unsaved values; refine `ComposerModelPicker`, `PluginsPanel`, `SettingsSidecarTab`, and `ErrorBoundary`; verify WCAG 2.2 AA (`200%` text, reduced motion, assistive technology), visual tolerances at `1280×720` & `1440×900`, `min(100 ms, baseline p95 × 1.10)` release performance, pre-merge checks, and all 33 rows in [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation).

## Technical Context

- **Language / Version:** TypeScript 5 (`strict: true`), React 19 (`^19.0.0`), Rust (Tauri v2 desktop shell), CSS / StyleX (`@stylexjs/stylex ^0.19.2`), ESM-only (`"type": "module"`).
- **Primary Dependencies:** `@astryxdesign/core` (`^0.7.20` — including `SideNav`/`List`, `TabList`, `Tooltip`, `Chat`, `SegmentedControl`, `Button`, `IconButton`, `Selector`, `TextInput`, `TextArea`, `AlertDialog`, `Banner`, `StatusDot`, `Markdown`, `CodeBlock`, `Spinner`, `Stack`, `Text`, `Heading`, `Divider`, `Kbd`), `@astryxdesign/theme-neutral` (`^0.7.20`), `@astryxdesign/cli` (`^0.7.20`), `@tailwindcss/vite` (`^4.0.0`), Vite 6 (`^6.2.0`), `@tauri-apps/api` (`^2.4.0`), `@tauri-apps/cli` (`^2.13.0`).
- **Storage:** None added. Presentation tokens, theme CSS, and `Logo.svg` assets are local; OS `SecretStore` and in-memory session/alias handling remain unchanged.
- **Testing:** Bun test (`bun test apps/desktop/test`, `bun test apps/sidecar/test`, `bun test packages/ai/test`) with `@testing-library/react` + `happy-dom`; `bun run typecheck`; `bun run lint`; Rust `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`; `bunx @astryxdesign/cli doctor --built apps/desktop/dist`; plus mandatory native WebView2 visual comparison, WCAG 2.2 AA / assistive-technology review, and clock-correlated compositor latency verification.
- **Target Platform:** Tauri v2 desktop shell on Windows WebView2 primary host (`1280×720` compact and `1440×900` standard WebView2 client viewports, `100%` and `200%` text scaling, `prefers-reduced-motion: reduce`, expanded `240px` / intermediate `220px` / collapsed `52px` sidebar states).
- **Project Type:** Tauri v2 + React presentation layer (`apps/desktop`) paired with local Bun sidecar (`apps/sidecar`) and UI-agnostic SDK (`packages/ai`).
- **Performance Goals:** `candidate p95 ≤ min(100 ms, baseline p95 × 1.10)` across the deterministic 1,000-delta (16 ms) + 100-keystroke workload at `1280×720` WebView2 client px, with zero dropped keystrokes, zero UI freezes, and uninterrupted terminal completion.
- **Constraints:** Single Astryx theme authority (`openagentTheme.ts`); no parallel runtime theme authorities or raw HTML preview controls replacing Astryx primitives; no unauthorized font bundling; WCAG 2.2 AA overrides decorative fidelity (all deviations recorded in the Visual Deviation Register); zero `@openagent/ai` imports or raw secret retention in `apps/desktop`; zero absent reference features fabricated.
- **Scale / Scope:** Existing OpenAgent desktop surfaces only (`Sidebar`, `ChatPanel`, `ChatView`, `ComposerModelPicker`, `SettingsView`, `SettingsModelsTab`, `PluginsPanel`, `SettingsSidecarTab`, `ErrorBoundary`, `openagentTheme.ts`, and `src-tauri/icons/*`).

## Constitution Check

*GATE: Evaluated before Phase 0 research and re-checked post-design. Outstanding pre-implementation gates are explicitly held open — zero waivers or false certifications.*

| Principles | Before research | Post-design review |
|---|---|---|
| **I–II (Process & SDK Isolation)** | Desktop renders sidecar HTTP/SSE events; `@openagent/ai` remains strictly inside `apps/sidecar`. | [Presentation contract](contracts/presentation.md) introduces zero execution authority, zero wire payload changes, zero IPC changes, and zero `@openagent/ai` imports in `apps/desktop`. |
| **III–IV (ES6+, Astryx, Native React)** | Strict TypeScript, typed errors, Astryx `<Theme>` root, per-component `@astryxdesign/core/*` imports, layout-only Tailwind. | Single theme authority in `openagentTheme.ts`; `SWISS_PALETTE`, `WORKBENCH_LAYOUT.minRadius`/`maxRadius`/`shadows`, `--radius-swiss`, and duplicate CSS color/height definitions retired; `TabList`, `Tooltip`, `ChatComposer`, `SegmentedControl`, etc. mapped to `@astryxdesign/core/*`; zero raw HTML preview code or inline mock JS copied. |
| **V–VI (Rust Shell & Vertical Slices)** | Restrict Rust/Tauri changes to bundle icons (`tauri.conf.json` unchanged before baseline); keep `.unwrap()`/`.expect()`/`panic!` absent; offline fixture slices. | [Quickstart](quickstart.md) retains `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`, offline fixtures, and synthetic credential-free testing. |
| **VII (Architecture-Driven Feature Development)** | [Feature matrix](../../docs/architecture-coverage.md#008-desktop-brand-foundation) classifies all 33 concerns (`20` Applicable, `13` Not Applicable). | Full RADIO, visual tolerances, Visual Deviation Register, and surface scope complete. **Open blocking gates:** (1) Gate 1 native performance baseline (`baseline.md`), (2) Gate 2 native-adapted preview & deviation register approval (`visual-review.md`), and (3) `/speckit-tasks` + `/speckit-analyze` before implementation. |

## Mandatory Pre-Implementation Blocking Gates

Production UI code (`apps/desktop/src/**`, `apps/desktop/src-tauri/icons/**`, and `apps/desktop/src-tauri/tauri.conf.json`) MUST NOT be modified until **both** gates below are completed and recorded:

### Gate 1 — Native Performance Baseline Capture (Preserved)

- **Status:** **BLOCKED (Mandatory Pre-Implementation Task)**
- **Budget:** `candidate p95 ≤ min(100 ms, baseline p95 × 1.10)`, zero dropped/reordered keystrokes, zero UI freezes, uninterrupted terminal completion.
- **Windows Profiling Blocker (`0xc5585011`):** On 2026-12-09 (revision `a2722248738f7847e7d3a3058ea8bfa71448801e02d1d4010e6b5ca7658da2fa`), starting WPR GPU presentation profiling failed with Windows error `0xc5585011` (*"failed to enable the policy to profile system performance"*); `PresentMon`/WebDriver binaries were absent from `PATH`, `src-tauri/target` contained debug output only, and no `OPENAGENT_SIDECAR_ENTRY` baseline fixture was wired.
- **Resolution Requirements:** Run in an elevated/profiling-enabled session (`SeSystemProfilePrivilege` or validated QPC-correlated `PresentMon` + OS input capture), build unmodified release desktop (`tauri.conf.json` unchanged at `1024×720`), wire `apps/desktop/test/fixtures/perf-baseline-sidecar.ts` (`OPENAGENT_SIDECAR_ENTRY`), externally size the `"main"` window to WebView2 `1280 × 720` CSS px (`innerWidth × innerHeight`), record outer bounds + DPI scaling, inject 100 real keystrokes during the 1,000-delta (16 ms) stream, and record all raw samples and `releaseCeilingMs` in [baseline.md](baseline.md).

### Gate 2 — Native-Adapted Visual Previews & Visual Deviation Register Approval (Reopened)

- **Status:** **INVALIDATED / PENDING APPROVAL**
- **Required Deliverables before UI Edits:**
  1. Generate native-adapted Chat (expanded `240px` and collapsed `52px` sidebar) and Settings comparison previews using representative OpenAgent data (no `"NBS Team"`/`"BrandViz"`, no browser mockup margins/clipped right edge) at `1280×720` and `1440×900`.
  2. Verify comparison measurements against the **Visual Tolerances** and **Visual Deviation Register** below and record explicit reviewer approval in [visual-review.md](visual-review.md).

## Visual Deviation Register & Measurable Tolerances

### Measurable Visual Comparison Tolerances (`1280×720` & `1440×900` at 100% Text)

| Category | Reference Nominal Target (`preview.html` / `spec.md`) | Allowed Tolerance | Comparison Verification |
|---|---|---|---|
| **Sidebar Widths** | `240px` expanded (`>1050px`), `220px` intermediate (`<=1050px`), `52px` collapsed (`48px` `<=650px`) | `±1px` | Computed box width & comparison screenshot overlay |
| **Inset Main Panel** | `#fdfdfd` fill, `6px` top/right/bottom insets, `12px` all-around radius, `1px` `#efeeec` border | `±1px` inset & radius | Inspected across Chat & Settings (expanded & collapsed) |
| **Header & Nav Row** | `46px` `.topbar` height, `38px` expanded / `55px` collapsed sidebar header, `30.5px` nav row (`7px` radius) | `±1px` | Computed rect heights & baseline alignment |
| **Thread & Bubbles** | `820px` max thread width, `48px` total gutters, `10px` user bubble radius (`344px` max width) | `±1px` | Computed width & horizontal gutter symmetry |
| **Composer & Controls** | `16px` radius, `87px` min height, `1px` compliant border, `26px` mode/model height (`7px` radius), `30×30px` circular Send/`Stop response` | `±1px` at 100% text (non-clipping growth at 200% text) | Zero layout shift when swapping Send ↔ `Stop response` |
| **Typography** | `14px` base (`1.48` leading), `14.5px` topbar/user, `14.7px` answer, `13.3px` nav, `12.5px` mode/model, `24px` settings `h1`, `400`/`500` weights | `±0.5px` size; exact weight | Computed font metrics + fallback check (`100%` & `200%`) |
| **Color Tokens** | Exact `preview.html` `#rrggbb` tokens except entries approved in Visual Deviation Register | Exact `#rrggbb` (0 drift) | Automated theme token & rendered contrast check |

### Visual Deviation Register (Planned Deviations from Raw `preview.html`)

| ID | Surface / Token | Raw `preview.html` Value | Adapted OpenAgent Value | Category & Rationale | Approval |
|---|---|---|---|---|---|
| **VDR-01** | Outer Window Frame | `7.7vh / 6.18vw` margins, `30px` clipped outer shell, `border-right: 0`, `0 29px 55px` shadow | Flush `#f5f4f2` sidebar left/top/bottom; `#fdfdfd` main panel with `6px` top/right/bottom insets & `12px` all-around radius | `native-window-adaptation` (`Q2`, `FR-004`): eliminates browser mockup clipping while keeping layered card geometry. | Pending |
| **VDR-02** | Brand Mark & Copy | `#6654a0` `18×18px` square starburst, `"NBS Team"`, `"Ask BrandViz..."` | Original [Logo.svg](../../assets/Logo.svg) (`#10302b`, `#f4f1ea`, `#e8553a`), `"OpenAgent"` | `brand-preservation` (`FR-001`): preserves canonical OpenAgent identity. | Pending |
| **VDR-03** | Interactive `1px` Borders | `#eae9e7` (`1.19:1`) / `#e8e7e5` (`1.24:1`) on `.field`, `.model-select`, `.secondary`, `.composer` | `#93928e` on `#ffffff`/`#fdfdfd` (`3.11:1`/`3.06:1`) and `#8d8c88` on `#f5f4f2` (`3.06:1`); decorative dividers kept at `#eae9e7`/`#efeeec` | `wcag-contrast` (`Q4`, `FR-002`, `NFR-001`): lightest compliant `1px` warm-neutral border meeting WCAG 1.4.11 (`≥ 3:1`). | Pending |
| **VDR-04** | Low-Contrast Muted Text | `#6d6d6b` on `#eae9e7` (`4.27:1`), `#939391` placeholder (`3.08:1`), `#858583` running (`3.63:1`) | `#626260` (`5.04:1` on `#eae9e7`, `6.11:1` on `#ffffff`, `6.01:1` on `#fdfdfd`) | `wcag-contrast` (`FR-002`, `NFR-001`): uses reference `.status` ink for `≥ 4.5:1` AA compliance. | Pending |
| **VDR-05** | Streaming Stop Control | Inline `#stopRun` inside `.running` transcript row; disabled Send button | Anchored `30×30px` circular Send swaps in-place to `"Stop response"` (`Tooltip` + `Escape`); `.running` stays non-interactive | `native-window-adaptation` (`Q3`, `FR-006`, `Story 2`): keeps Stop reachable regardless of transcript scroll. | Pending |
| **VDR-06** | Absent Reference Controls | Team menu, bell, `Actions` badge/queue, multi-chat history, `Help & Support`, `+`/paperclip attachments, fabricated report steps | Explicitly excluded (`absent` in `SurfaceInventoryItem`) | `absent-scope-exclusion` (`FR-006`): prevents dead controls or fabricated workflows. | Pending |

## Project Structure

### Documentation (this feature)

```text
specs/008-desktop-brand-foundation/
├── spec.md                              # Revised specification (FR-001–008, NFR-001–003, SC-001–005, Q1–Q5)
├── plan.md                              # This file (gates, tolerances, deviation register, RADIO, slices)
├── research.md                          # Phase 0 decisions (AA contrast, native adaptation, collapse, Settings tabs)
├── data-model.md                        # Phase 1 entities (incl. ReferenceToken & VisualDeviationRecord)
├── baseline.md                          # Native baseline capture contract, viewport/DPI rules & 0xc5585011 blocker
├── quickstart.md                        # End-to-end validation guide
├── visual-review.md                     # Invalidated stale captures; awaiting native-adapted Chat & Settings approvals
├── visual-conflict-report.md            # Conflict audit vs. preview.html & downstream regeneration ledger
├── preview.html                         # Authoritative visual reference HTML/CSS
├── checklists/requirements.md           # Specification quality checklist (15/15 passing)
└── contracts/presentation.md            # Boundary contracts, interaction states & surface exclusions
```

### Source Code (repository root)

```text
assets/
├── Logo.svg                             # Canonical master OpenAgent vector mark + wordmark
├── Logo.png / Logo.jpg                  # Raster references

apps/desktop/
├── src/
│   ├── main.tsx                         # Root <Theme> + Astryx CSS imports
│   ├── astryx-themes.ts                 # Generated Astryx theme registry
│   ├── themes/openagent/
│   │   ├── openagentTheme.ts            # Single authoritative theme (preview.html tokens + AA border/text roles + sans/mono stacks)
│   │   └── openagent.{css,js,d.ts}      # Generated Astryx theme outputs
│   ├── design-tokens.ts                 # Retire SWISS_PALETTE, settingsRailWidth, minRadius/maxRadius/shadows; align chatSidebarWidth (240/220/52), transcriptWidth (820), topBarHeight (46); keep providerRosterWidth (220), settingsFormWidth (640 max), shortcuts
│   ├── tokens.css                       # Retire --radius-swiss, --spacing-settings, duplicate color aliases; align --spacing-rail (15rem/240px), --container-transcript (51.25rem/820px), --spacing-topbar (2.875rem/46px); keep --spacing-providers & --container-settings-form (max-width)
│   ├── App.tsx                          # Keep Sidebar mounted across Chat/Settings & collapse (240/220/52px); render inset #fdfdfd main panel
│   ├── chat-session.ts                  # Unchanged presentation session owner (draft, stream, cancellation)
│   ├── transport/
│   │   ├── sidecar-client.ts            # Unchanged authenticated HTTP/SSE client
│   │   └── tauri-ipc.ts                 # Unchanged Tauri IPC bridge
│   └── components/
│       ├── Icons.tsx                    # Replace TerminalGlyph with Logo.svg emblem + crisp 1.55px-stroke reference-matched UI icons
│       ├── Sidebar.tsx                  # Flush #f5f4f2 rail, sidebar-header collapse toggle, Logo.svg, New Chat & Settings (icon-only + Tooltip when 52px)
│       ├── ChatPanel.tsx                # 46px header (zero sidebar toggle), 820px thread, 16px ChatComposer, 26px mode/model, 30×30px Send/Stop swap
│       ├── ChatView.tsx                 # 10px/#f5f4f2 user bubble (344px max), 1.48 prose, Markdown/CodeBlock, real action-card/tool rows, non-interactive running
│       ├── ComposerModelPicker.tsx      # Popover model picker styled with reference tokens & compliant border/focus
│       ├── SettingsView.tsx             # Rendered inside inset #fdfdfd main panel with horizontal @astryxdesign/core/TabList (Models/Plugins/Sidecar)
│       ├── SettingsModelsTab.tsx        # Existing provider roster, auth/alias/URL controls, AlertDialog refined to 8px fields/buttons
│       ├── SettingsSidecarTab.tsx       # Existing sidecar diagnostics table & restart action
│       ├── PluginsPanel.tsx             # Existing plugin table, collapsible form, AlertDialog
│       └── ErrorBoundary.tsx            # Render fault isolation Banner
├── test/
│   ├── fixtures/
│   │   └── perf-baseline-sidecar.ts     # Deterministic OPENAGENT_SIDECAR_ENTRY fixture (/health, /v1/providers, /v1/providers/fixture/models, /v1/chat/stream)
│   ├── workbench-layout.test.tsx        # Single theme authority, 240/52px collapse, 46px header, 6px inset/12px panel, canonical radii, 200% scaling
│   ├── chat-session.test.tsx            # Collapse continuity (zero remount/run), Chat<->Settings focus return, 30×30px Send/Stop idempotent cancel
│   ├── chat-streaming.test.tsx          # 1,000-delta replay, split SSE, EOF, non-interactive running state, inert markup
│   ├── agent-run.test.tsx               # Agent turns, real tool/action-card states, denial cues
│   └── provider-ui.test.tsx             # Horizontal Settings TabList, model picker, AlertDialog containment, redacted diagnostics
└── src-tauri/
    ├── tauri.conf.json                  # Unmodified (1024×720) for Gate 1; bundle icons verified
    ├── icons/                           # Master-derived icon.ico, icon.icns, PNG sizes from Logo.svg
    └── src/                             # Rust shell supervision & SecretStore (unchanged; pre-merge cargo gates)

docs/
├── brand-design-reference.md            # Supporting historical reference (superseded where conflicting with preview.html)
├── frontend-architecture.md             # 33-concept catalog
└── architecture-coverage.md             # Shared feature coverage matrix (#008-desktop-brand-foundation)
```

**Structure Decision:** Evolve `apps/desktop` in place using `@astryxdesign/core/*` (`TabList`, `Tooltip`, `ChatComposer`, `SegmentedControl`, `Button`, `IconButton`, `Selector`, `TextInput`, `TextArea`, `AlertDialog`, `Banner`, `StatusDot`). Keep `apps/sidecar` and `packages/ai` untouched; isolate the native baseline fixture under `apps/desktop/test/fixtures/perf-baseline-sidecar.ts`.

## Complexity Tracking

> No Constitution Check exceptions or speculative abstractions are introduced.

| Violation | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| None | — | — |

## Frontend system design and decisions

Linked feature matrix record: [docs/architecture-coverage.md#008-desktop-brand-foundation](../../docs/architecture-coverage.md#008-desktop-brand-foundation) (`20` Applicable, `13` Not Applicable).

### RADIO design summary

| Dimension | Decision, owners, contracts, and verification |
|---|---|
| **Requirements** | Reproduce [preview.html](preview.html) visual fidelity with [Logo.svg](../../assets/Logo.svg) branding across existing desktop workflows (`Stories 1–3`, `FR-001–008`, `NFR-001–003`). Measurable criteria: `SC-001` (tolerances + Visual Deviation Register + native-adapted previews at `1280×720` & `1440×900`), `SC-002` (WCAG 2.2 AA, keyboard-only, `200%` text, `≥ 3:1` borders & `#7665aa` focus, reduced motion), `SC-003` (behavioral parity, 10 collapse/nav/resize cycles with zero remounts/leaks), `SC-004` (`candidate p95 ≤ min(100 ms, baseline p95 × 1.10)`, 0 dropped keys/freezes, 0 theme commands/secrets), `SC-005` (33 matrix rows + Constitution v1.2.0 pre-merge checks + AT review). |
| **Architecture** | Unidirectional presentation dependency: `openagentTheme.ts` → `astryx-themes.ts` → `<Theme>` → React views. `App.tsx` keeps `<Sidebar>` and `<ChatPanel>`/`<SettingsView>` state owners stable across `240px`↔`52px` sidebar collapse and Chat↔Settings transitions. `chat-session.ts`, `sidecar-client.ts`, `apps/sidecar`, and `src-tauri` remain sole owners of sessions, transport, runs, and OS `SecretStore` (`FE01`, `FE03`, `FE04`, `FE15`, `FE17`). |
| **Data Model** | Static entities (`BrandAsset`, `ReferenceToken`, `SemanticRole`, `VisualDeviationRecord`, `FontSubstitutionRecord`, `SurfaceInventoryItem`) plus gate records (`PreviewApprovalRecord`, `PerformanceBaselineRecord`) in [data-model.md](data-model.md). Zero persistence or storage schema changes (`FE10` Not Applicable). |
| **Interface Design** | Boundary invariants, 8 interaction states, `TabList` Settings structure, `52px` collapsed rail with `Tooltip`s, `30×30px` Send/`"Stop response"` swap, and absent-feature exclusions specified in [contracts/presentation.md](contracts/presentation.md) (`FE02`, `FE06`, `FE08`, `FE14`, `AI01`, `AI03`–`AI06`, `AI08`, `AI15`). |
| **Optimizations** | Measure unmodified baseline under release conditions (`1,000` deltas @ 16 ms + `100` keystrokes at `1280×720` WebView2 CSS px) before UI edits per [baseline.md](baseline.md). Keep styling CSS-token-driven and sidebar collapse non-unmounting; only introduce targeted memoization if release measurements breach `min(100 ms, baseline p95 × 1.10)` (`FE05`, `FE13`, `FE16`, `AI02`). |

### Architecture decisions and alternatives

1. **Astryx theme consolidation, layout token reconciliation & AA border roles (`I1`):** Centralize all `preview.html` colors, radii, typography, and `VDR-03`/`VDR-04` AA semantic substitutions (`#93928e`/`#8d8c88` `1px` interactive borders, `#626260` muted-on-selected/placeholder/running ink) inside `openagentTheme.ts`. Retire `SWISS_PALETTE`, `WORKBENCH_LAYOUT.settingsRailWidth`, `WORKBENCH_LAYOUT.minRadius`/`maxRadius`/`shadows`, `--radius-swiss`, `--spacing-settings`, and duplicate CSS color aliases; update `WORKBENCH_LAYOUT.chatSidebarWidth` (`240px` expanded / `220px` intermediate / `52px` collapsed), `WORKBENCH_LAYOUT.transcriptWidth` (`820px`), `WORKBENCH_LAYOUT.topBarHeight` (`46px`), `--spacing-rail`, `--container-transcript`, and `--spacing-topbar`; preserve `providerRosterWidth` (`220px`) and `settingsFormWidth` (`640px` max-width) for the internal `Models` tab layout. *Rejected alternative:* keeping parallel legacy token constants or `SettingsView` outer-rail sizing tokens.
2. **Non-unmounting collapsible sidebar & responsive `820px` Settings architecture (`Q1`, `Q5`, `U1`):** Keep `<Sidebar>` mounted and transition layout between `240px`/`220px`/`52px` via sidebar-header toggle only. Render `Models`, `Plugins`, and `Sidecar` exclusively as horizontal `@astryxdesign/core/TabList` tabs inside the `#fdfdfd` inset `820px` container (`--container-transcript`), keeping the provider roster inside the `Models` tab. Use container queries (based on available content width rather than viewport width alone) so `SettingsModelsTab` displays a `220px` nominal provider roster alongside a shrinkable (`min-w-0`, `max-width: 640px`) flexible form when width accommodates gaps/padding within `820px`, and adapts cleanly into an accessible single-column stacked layout when available content width is narrower (e.g., `200%` text scaling or expanded sidebar at `1280×720`) without remounting or losing provider selection, field values, focus, or unsaved changes. *Rejected alternative:* fixed-width `640px` form + `220px` roster overflowing `820px`, viewport-only media queries ignoring sidebar state, or unmounting components across breakpoints.
3. **Native `6px`-inset `#fdfdfd` card adaptation (`Q2`):** Float `#fdfdfd` (`12px` all-around radius, `1px` `#efeeec` border, `0 1px 4px` elevation) inside the flush `#f5f4f2` shell. *Rejected alternative:* copying browser mockup margins/clipped right edge or flattening to `0px` dividers.
4. **In-place `30×30px` circular Send ↔ `"Stop response"` swap (`Q3`):** Keep Stop permanently anchored in the composer with `Tooltip`, `Escape`, duplicate-cancel guard, and non-interactive `.running` status. *Rejected alternative:* scrolling Stop out of view inside `.running`.
5. **Strict absent-feature boundary (`FR-006`):** Omit team switcher, bell, `Actions` badge/queue, persistent multi-chat list, `Help & Support`, unimplemented attachment pipelines, and fabricated steps/mock JS.

### Surface inventory (existing capabilities only)

| Surface / File | Astryx & brand composition | Required states & non-color cues | Verification focus |
|---|---|---|---|
| **Native Shell Icons** (`src-tauri/icons/*`) | Master-derived `.ico`, `.icns`, PNGs from `assets/Logo.svg` | Crisp silhouette on light/dark OS taskbar & launcher | Smallest shipped size legibility (`16px`–`32px`) |
| **Root & ErrorBoundary** (`main.tsx`, `ErrorBoundary.tsx`) | `<Theme>` light root, `Banner`, `Button`, `Stack` | Fault recovery text + `Try again` | Single `<Theme>` authority, `role="alert"`, focus recovery |
| **Collapsible Sidebar** (`Sidebar.tsx`, `Icons.tsx`) | `Logo.svg` emblem, sidebar-header collapse toggle, `List`/`Item` or `Button`, `Tooltip`, `StatusDot`, `Text` | `240px`/`220px`/`52px` widths, hover `#eeedeb`, selected `#eae9e7` (`Settings` active when open), centered icon-only `New Chat` & `Settings` with `Tooltip`s + accessible names | Zero topbar toggle, zero remount/execution side effects, preserved selection/focus |
| **Chat Header & Composer** (`ChatPanel.tsx`) | Clean `46px` header (`title` + `StatusDot`/badge), `ChatComposer` (`16px` radius, `1px` `#93928e` border), `SegmentedControl` (`26px` Chat/Agent), `ComposerModelPicker` (`26px`), `30×30px` circular Send ↔ `"Stop response"` + `Tooltip` | Default, hover, focus-visible (`#7665aa`), active, streaming (`Stop response` + `Escape`, zero duplicate cancel), disabled | Zero layout shift on Send/Stop swap, `200%` non-clipping growth, reachable Stop |
| **Transcript & Execution** (`ChatView.tsx`) | `820px` max thread, `10px`/`#f5f4f2`/`344px` user bubble, `Markdown`, `CodeBlock`, `ChatToolCalls` / action-card (`9px` / `58px`) for real actions, non-interactive running status, `Banner` | Empty, loading, streaming, completed, cancelled, timed out, max turns, failed, tool allow/error | Region scroll without moving composer, non-color labels/icons |
| **Model Picker** (`ComposerModelPicker.tsx`) | `Popover`, `TextInput`, `List`/`ListItem`, `IconButton`, `StatusDot` | Open/closed, search, empty, loading, selected (`#eae9e7` + `aria-selected`), disabled | Arrow/Enter/Escape navigation, focus return |
| **Settings Inset Panel & Tabs** (`SettingsView.tsx`, `SettingsModelsTab.tsx`, `PluginsPanel.tsx`, `SettingsSidecarTab.tsx`) | Horizontal `@astryxdesign/core/TabList` (`Models`/`Plugins`/`Sidecar`, `7px` tab radius) inside `820px` container; inside `Models`, container-query responsive `220px` nominal provider roster + flexible `max-w-[640px]` shrinkable form (stacking vertically when content width is insufficient); `8px` `TextInput`/`Selector`/`Button`, `Table`, `Collapsible`, `Banner`, `AlertDialog`, `StatusDot` | Default, hover, focus-visible (`#7665aa`), selected tab/provider, loading, error, `AlertDialog` open/dismiss, restarting, stacked/two-column resize | Main sidebar visible with `Settings` active, zero Settings items in sidebar, zero horizontal overflow at `1280×720` & `1440×900` (`100%`/`200%` text), preserved selection/values/focus/unsaved edits across resize, focus return (`data-settings-trigger="true"`), zero exposed secrets |
| **Absent Reference Surfaces** | *(None created)* | Excluded: `"NBS Team"`/`"BrandViz"` branding, team menu, bell, `Actions` queue, multi-chat history, `Help & Support`, standalone `Models`/`Plugins`/`Sidecar` sidebar items, inline transcript Stop, topbar sidebar toggle, unimplemented attachments | Confirm zero dead controls or speculative routes (`FR-006`) |

### Mandatory verification requirements

- **Native Accessibility (`NFR-001`, `SC-002`, `FE14`):** Keyboard-only end-to-end completion (including sidebar collapse/expand, horizontal Settings `TabList`, `ComposerModelPicker`, `"Stop response"`/`Escape`, `AlertDialog` dismiss) at `1280×720` and `1440×900`; `200%` text scaling with fallback fonts and zero clipped controls; `≥ 4.5:1` text / `≥ 3:1` `#93928e`/`#8d8c88` `1px` interactive borders & `#7665aa` `focus-visible`; `prefers-reduced-motion: reduce`; bounded assistive-technology status announcements (no per-token speech flood).
- **Architectural & Pre-Merge Gates (`SC-003`–`SC-005`):** Astryx CLI component inspection + `doctor --built apps/desktop/dist`; `bun run typecheck`, `bun run lint` (zero `@openagent/ai` in `apps/desktop`), `bun test packages/ai/test`, `bun test apps/sidecar/test`, `bun test apps/desktop/test`, `bun run --cwd apps/desktop build`; `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` in `apps/desktop/src-tauri`; Gate 1 & release `candidate p95 ≤ min(100 ms, baseline p95 × 1.10)`; and full 33-row closure in [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation).

## Vertical-Slice Delivery Outline (For `/speckit-tasks` Regeneration)

1. **Phase 1 — Setup (`T001`–`T003`):** Astryx CLI contract check (`TabList`, `Tooltip`, `SideNav`/`List`, `Chat`, `SegmentedControl`), deterministic `apps/desktop/test/fixtures/perf-baseline-sidecar.ts`, unmodified release build verification.
2. **Phase 2 — Blocking Pre-Implementation Gates (`T004`–`T007`):** Resolve Windows `0xc5585011`, capture unmodified native `baseline p95` at `1280×720` WebView2 px (`baseline.md`), produce native-adapted Chat (expanded & collapsed) and Settings comparison previews + complete Visual Deviation Register + obtain explicit reviewer approval (`visual-review.md`), and run final read-only `/speckit-analyze` gate (`T007`) recording its verdict and evidence links in [visual-review.md](visual-review.md) and [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation) before `T008`.
3. **Phase 3 — Slice 1 (`US1` — P1 MVP):** Author `openagentTheme.ts` (`preview.html` tokens + `VDR-03`/`VDR-04` AA roles + sans/mono stacks), reconcile `design-tokens.ts` and `tokens.css` (retiring `SWISS_PALETTE`, `settingsRailWidth`, `minRadius`/`maxRadius`/`shadows`, `--radius-swiss`, `--spacing-settings`; aligning `chatSidebarWidth` to `240/220/52`, `transcriptWidth` to `820`, `topBarHeight` to `46`, `--spacing-rail`, `--container-transcript`, `--spacing-topbar`; preserving `providerRosterWidth` & `settingsFormWidth` max), derive `Logo.svg` native bundle icons + sidebar emblem, implement flush `#f5f4f2` collapsible sidebar (`240px`/`220px`/`52px` with sidebar-header toggle), clean `46px` header, and `6px`-inset `#fdfdfd` `12px`-radius main panel; run Slice 1 TS/Bun/Astryx/Cargo tests.
4. **Phase 4 — Slice 2 (`US2` — P1):** Implement `ChatView` & `ChatPanel` reference layout (`820px` thread, `10px`/`344px` user bubble, `9px`/`58px` real action-card/tool rows, non-interactive running status, `16px`/`87px` `ChatComposer`, `26px` mode/model, `30×30px` circular Send ↔ `"Stop response"` swap with `Tooltip` + `Escape`); verify 1,000-delta replay, cancel idempotency, EOF, tool denial, inert markup, and 10 collapse/nav/resize cycles.
5. **Phase 5 — Slice 3 (`US3` — P2):** Refactor `SettingsView` into inset `#fdfdfd` `820px` container with horizontal `@astryxdesign/core/TabList` (`Models`, `Plugins`, `Sidecar`, `7px` radius) while keeping main left sidebar visible (`Settings` selected); adapt `SettingsModelsTab` inside the `820px` container via available-width container queries between a `220px` nominal provider roster + flexible `max-w-[640px]` shrinkable form and an accessible stacked layout (preserving selection, field values, focus, and unsaved edits); refine `ComposerModelPicker`, `PluginsPanel`, `SettingsSidecarTab`, and `ErrorBoundary` (`8px` fields/buttons, `#93928e` `1px` borders, `AlertDialog` focus containment, zero horizontal overflow at `1280×720`/`1440×900` including `200%` text, zero exposed secrets).
6. **Phase 6 — Polish & Release Closeout:** Verify visual tolerances & comparison screenshots at `1280×720` & `1440×900`, native WCAG 2.2 AA & AT review (`200%` text, reduced motion, fallback fonts), release `min(100 ms, baseline p95 × 1.10)` capture, full pre-merge TS/Lint/Bun/Astryx/Cargo checks, and 33-row [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation) closure.
