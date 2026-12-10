# Tasks: OpenAgent desktop brand foundation (Reference-Fidelity Revision)

**Input:** Design documents from `specs/008-desktop-brand-foundation/`
**Prerequisites:** [plan.md](plan.md), [spec.md](spec.md), [research.md](research.md), [data-model.md](data-model.md), [presentation.md](contracts/presentation.md), [baseline.md](baseline.md), [visual-review.md](visual-review.md), [visual-conflict-report.md](visual-conflict-report.md), [quickstart.md](quickstart.md)

**Tests:** Mandatory under Constitution Principles VI–VII and [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation). Every applicable criterion (`SC-001`–`SC-005`) and matrix concept (`FE01`–`FE06`, `FE08`, `FE13`–`FE17`, `AI01`–`AI06`, `AI08`, `AI15`) maps to automated checks, constitutional pre-merge checks, visual tolerance verification, and mandatory native accessibility and performance gates.

**Organization:** Tasks are grouped into Pre-Implementation Setup, Mandatory Blocking Pre-Implementation Gates, three vertical User Story slices (`US1`, `US2`, `US3`), and Final Release Verification & Matrix Closeout.

## Format: `- [ ] [TaskID] [P?] [Story?] Description with file path`

- **[P]**: Parallelizable (independent files, no dependency on incomplete tasks)
- **[Story]**: User story label (`[US1]`, `[US2]`, `[US3]`) used strictly in User Story phases

---

## Phase 1: Setup (Harness & Inspection Prerequisites — Zero Production UI Edits)

**Purpose:** Prepare the deterministic native performance fixture harness and inspect Astryx component contracts (`TabList`, `Tooltip`, `SideNav`/`List`, `Chat`, `SegmentedControl`) before modifying production code.

- [X] T001 Inspect Astryx component catalog and prop contracts (`TabList`, `Tooltip`, `SideNav`, `List`, `ChatComposer`, `SegmentedControl`, `Button`, `IconButton`, `Selector`, `TextInput`, `TextArea`, `AlertDialog`, `Banner`, `StatusDot`) via `bunx @astryxdesign/cli component --list` and `component` queries against `apps/desktop/package.json` and `apps/desktop/AGENTS.md`, mapping `SurfaceInventoryItem.astryxComponents` (`specs/008-desktop-brand-foundation/data-model.md`)
- [X] T002 [P] Build an isolated deterministic fixture sidecar test entrypoint compatible with `OPENAGENT_SIDECAR_ENTRY` in `apps/desktop/test/fixtures/perf-baseline-sidecar.ts` implementing the `supervisor.rs` stdout `{"type":"ready","host":"127.0.0.1","port":<port>}` handshake, `OPENAGENT_SIDECAR_TOKEN` Bearer auth + Origin/CORS checks, `GET /health` (`{"status":"ok","port":<port>,"uptimeMs":<ms>}`), `GET /v1/providers` (connected synthetic provider), `GET /v1/providers/fixture/models` (`source: "static-fallback"`), `GET /v1/plugins`, and `POST /v1/chat/stream` emitting 1,000 numbered `text-delta` SSE frames at 16 ms intervals + `finish` (`PerformanceBaselineRecord.workloadSpec` in `specs/008-desktop-brand-foundation/data-model.md`)
- [X] T003 [P] Verify unmodified baseline frontend and release-profile Tauri build prerequisites (`bun run --cwd apps/desktop build` and release target configuration in `apps/desktop/src-tauri/Cargo.toml`) without altering `apps/desktop/src/**` or `apps/desktop/src-tauri/tauri.conf.json`

---

## Phase 2: Foundational — Mandatory Blocking Pre-Implementation Gates

**Purpose:** Resolve the blocked native performance baseline measurement and obtain explicit approval for native-adapted Chat & Settings comparison previews + the Visual Deviation Register.

**⚠️ CRITICAL BLOCKING GATE:** Production UI files (`apps/desktop/src/**`, `apps/desktop/src-tauri/icons/**`, `apps/desktop/src-tauri/tauri.conf.json`) **MUST NOT** be modified until **T004, T005, T006, and T007** are all completed and verified. No waiver or DOM/HTML-only baseline substitution is permitted.

- [ ] T004 Resolve the Windows profiling permission blocker (`0xc5585011` / `SeSystemProfilePrivilege` in an elevated Administrator or profiling-enabled session, or validated QPC clock-correlated `PresentMon` + OS input capture) and verify clean start/stop capture per `specs/008-desktop-brand-foundation/baseline.md` (`PerformanceBaselineRecord.blockerCode`, `PerformanceBaselineRecord.environmentSpec` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T005 Run the unmodified baseline release build (with `apps/desktop/src-tauri/tauri.conf.json` unchanged at `1024×720`) against `apps/desktop/test/fixtures/perf-baseline-sidecar.ts`, externally size the `"main"` window to a WebView2 content viewport of `1280×720` CSS px (`innerWidth × innerHeight`), record outer window bounds, WebView dimensions, and OS DPI scaling, focus the composer, inject 100 real OS keystrokes (1 every 10th delta from delta 10), and record raw timestamps, `samplesMs`, `p95Ms`, derived `releaseCeilingMs` (`min(100 ms, baseline p95 × 1.10)`), `droppedKeystrokes`, `freezesObserved`, `streamTerminalOk`, `traceArtifactPath`, `phase`, and `gateStatus` (`PerformanceBaselineRecord` in `specs/008-desktop-brand-foundation/data-model.md`) in `specs/008-desktop-brand-foundation/baseline.md`
- [ ] T006 [P] Generate native-adapted Chat (expanded `240px` & collapsed `52px` sidebar) and Settings comparison previews using representative OpenAgent data (zero browser mockup outer frame, `6px` inset `#fdfdfd` `12px`-radius panel, flush `#f5f4f2` sidebar, `Logo.svg` mark, horizontal Settings tabs, `30×30px` circular Send/Stop slot) at `1280×720` and `1440×900`; complete `VisualDeviationRecord.surfaceOrToken`, `referenceValue`, `deliveredValue`, `reasonCategory`, `rationale`, `approvalStatus` (`VDR-01`–`VDR-06`) and obtain explicit reviewer `PreviewApprovalRecord.previewPath`, `referenceHtml`, `screenshotPath`, `deviationRegisterRef`, `decision`, `reviewer`, `decisionDate` (`specs/008-desktop-brand-foundation/data-model.md`) in `specs/008-desktop-brand-foundation/visual-review.md`
- [ ] T007 Run the final mandatory read-only `/speckit-analyze` consistency review across `specs/008-desktop-brand-foundation/` and `docs/architecture-coverage.md#008-desktop-brand-foundation` after `T004`–`T006` complete and before `T008` begins; record the final verdict and evidence references in `specs/008-desktop-brand-foundation/visual-review.md` and `docs/architecture-coverage.md#008-desktop-brand-foundation` (`SC-005`)

**Checkpoint:** Valid native `baseline p95` recorded, native-adapted Chat/Settings previews and Visual Deviation Register explicitly approved, and read-only analysis clean — production UI implementation may begin.

---

## Phase 3: User Story 1 — Recognize OpenAgent and launch into the reference-aligned workspace (Priority: P1) 🎯 MVP

**Goal:** Deliver the canonical `Logo.svg` brand identity (in-app and native bundle icons), single authoritative `preview.html`-aligned Astryx theme (with centralized AA border/text substitutions), licensed sans/mono typography, flush `#f5f4f2` collapsible sidebar (`240px`/`220px`/`52px` via sidebar-header toggle only), clean `46px` header, and `6px`-inset `#fdfdfd` `12px`-radius main panel across Chat & Settings.

**Independent Test:** Launch a fixture workspace from the branded shell, verify single theme authority, `preview.html` surface/geometry tokens, `240px` ↔ `52px` sidebar collapse from the sidebar header (zero redundant top-bar toggle), and Chat ↔ Settings transitions; confirm draft, scroll position, selection state, accessible names, and focus survive with zero remounting or execution requests.

### Tests for User Story 1 (Mandatory — write/update BEFORE implementation) ⚠️

- [ ] T008 [P] [US1] Update token, surface palette (`#eeedeb`/`#f5f4f2`/`#fdfdfd`/`#171717`/`#eae9e7`/`#6654a0`/`#7665aa`), AA semantic border/muted substitutions (`#93928e`, `#8d8c88`, `#626260`), layout geometry (`240/220/52px` `chatSidebarWidth`, `820px` `transcriptWidth`, `46px` `topBarHeight`, `6px` inset / `12px` all-around panel, `30.5px` nav row, retired `settingsRailWidth`), component radii (`7/8/9/10/12/16 px`), and single-authority assertions (retiring `SWISS_PALETTE`, `WORKBENCH_LAYOUT.minRadius`/`maxRadius`/`shadows`, and `--radius-swiss`) in `apps/desktop/test/workbench-layout.test.tsx` (`FE01`, `FE17`, `SC-001`)
- [ ] T009 [P] [US1] Add shell branding, `240px` ↔ `52px` sidebar-header collapse continuity (preserving active conversation, streaming, draft, scroll, selection, and focus without remounting or execution requests; confirming zero redundant top-bar toggle), zero theme-triggered execution commands, and Chat ↔ Settings draft/focus restoration tests in `apps/desktop/test/chat-session.test.tsx` (`FE02`, `FE03`, `FE04`, `FE14`, `SC-001`–`SC-004`)

### Implementation for User Story 1

- [ ] T010 [P] [US1] Author `ReferenceToken` (`category`, `sourceRef`, `nominalValue`, `unit`, `toleranceBand`), `SemanticRole` (`themeSlug`, `purpose`, `state`, `foregroundToken`, `backgroundToken`, `borderOrFocusToken`, `accessibleSubstitute`, `contrastRatio` — centralizing `#93928e`/`#8d8c88` `1px` interactive borders and `#626260` AA muted roles while keeping `#eae9e7`/`#efeeec` decorative dividers), and licensed `FontSubstitutionRecord` (`canonicalStack`, `redistributionRights`, `approvedSubstituteStack`, `lineHeightScale`, `metricCheckStatus` initialized to `pending` until `T027`) per `specs/008-desktop-brand-foundation/data-model.md` in `apps/desktop/src/themes/openagent/openagentTheme.ts`, then regenerate `apps/desktop/src/astryx-themes.ts` and `apps/desktop/src/themes/openagent/` via `@astryxdesign/cli`
- [ ] T011 [P] [US1] Derive native bundle icon assets (`icon.ico`, `icon.icns`, `32x32.png`, `128x128.png`, `128x128@2x.png`) from `assets/Logo.svg` (`BrandAsset.masterSource`, `variant`, `intrinsicRatio`, `minSizePx`, `clearSpacePx`, `targetSurface`, `backgroundToken` in `specs/008-desktop-brand-foundation/data-model.md`, preserving original `#10302b`/`#f4f1ea`/`#e8553a` colors) in `apps/desktop/src-tauri/icons/` and wire `bundle.icon` paths in `apps/desktop/src-tauri/tauri.conf.json`
- [ ] T012 [US1] Audit all layout/token consumers (`Sidebar.tsx`, `ChatPanel.tsx`, `ChatView.tsx`, `SettingsView.tsx`, `SettingsModelsTab.tsx`, `PluginsPanel.tsx`, `SettingsSidecarTab.tsx`, `workbench-layout.test.tsx`) to prevent duplicate layout authorities; retire `SWISS_PALETTE`, `WORKBENCH_LAYOUT.settingsRailWidth`, `WORKBENCH_LAYOUT.minRadius`, `WORKBENCH_LAYOUT.maxRadius`, `WORKBENCH_LAYOUT.shadows`, `--radius-swiss`, `--spacing-settings`, and duplicate color aliases from `apps/desktop/src/design-tokens.ts` and `apps/desktop/src/tokens.css`; update `WORKBENCH_LAYOUT.chatSidebarWidth` (`240` expanded / `220` intermediate / `52` collapsed), `WORKBENCH_LAYOUT.transcriptWidth` (`820`), `WORKBENCH_LAYOUT.topBarHeight` (`46`), `--spacing-rail` (`15rem` / `240px`), `--container-transcript` (`51.25rem` / `820px`), and `--spacing-topbar` (`2.875rem` / `46px`); preserve `WORKBENCH_LAYOUT.providerRosterWidth` (`220` nominal) / `--spacing-providers` and `WORKBENCH_LAYOUT.settingsFormWidth` (`640` max-width only) / `--container-settings-form` for the internal `Models` layout, scrollbar styling, `#7665aa` focus-visible rules, and OS shortcut helpers (`FE01`, `NFR-002`)
- [ ] T013 [US1] Replace `TerminalGlyph` with the `Logo.svg`-derived OpenAgent brand mark component (`BrandAsset.variant`, `minSizePx`, `clearSpacePx` in `specs/008-desktop-brand-foundation/data-model.md`) plus crisp reference-matched `1.55px`-stroke icons in `apps/desktop/src/components/Icons.tsx`, and refactor `apps/desktop/src/components/Sidebar.tsx` to the flush `#f5f4f2` collapsible rail (`240px` expanded, `220px` intermediate, `52px` collapsed with centered icon-only `New Chat` and `Settings` buttons wrapped in `@astryxdesign/core/Tooltip`, sidebar-header collapse toggle, `30.5px`/`7px`-radius nav rows, `#eae9e7` selected `Settings` state, and zero standalone `Models`/`Plugins`/`Sidecar` sidebar items, implementing `SurfaceInventoryItem.routeOrComponent`, `shippedStatus`, `ownerModule`, `astryxComponents`, `supportedStates`, `semanticRoles`, `nonColorStatusCue`, and `accessibleNameRule` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T014 [US1] Keep `<Sidebar>` mounted across Chat/Settings and collapse states inside `apps/desktop/src/App.tsx`, wrap the inset `#fdfdfd` main content panel (`6px` top/right/bottom insets, `12px` all-around radius, `1px` `#efeeec` border, `0 1px 4px #00000005` elevation, `prefers-reduced-motion` transition discipline), verify root `<Theme>` entry in `apps/desktop/src/main.tsx`, and remove the redundant sidebar toggle from the `46px` content header in `apps/desktop/src/components/ChatPanel.tsx` (`SurfaceInventoryItem.routeOrComponent`, `ownerModule`, `accessibleNameRule` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T015 [US1] Run Slice 1 verification: `bun run typecheck`, `bun run lint`, `bun test apps/desktop/test/workbench-layout.test.tsx apps/desktop/test/chat-session.test.tsx`, `bun run --cwd apps/desktop build`, `bunx @astryxdesign/cli doctor --built apps/desktop/dist`, and `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` in `apps/desktop/src-tauri`, plus packaged icon legibility check at smallest shipped size (`16px`)

**Checkpoint:** User Story 1 (MVP) is complete and independently verified — branded collapsible shell, inset layered main panel, single Astryx theme authority, and native icons pass offline and Rust gates.

---

## Phase 4: User Story 2 — Follow and stop a running agent with reference-fidelity transcript and composer (Priority: P1)

**Goal:** Refine `ChatView` and `ChatPanel` to match `preview.html`'s `820px` conversation column, `10px`/`344px` user prompt bubble, `1.48` assistant prose, real progress/tool action-cards (`9px`/`58px`), non-interactive running status, and anchored `16px`/`87px` `ChatComposer` with `26px` Chat/Agent `SegmentedControl`, `26px` model selector, and in-place `30×30px` circular Send ↔ `"Stop response"` swap.

**Independent Test:** Replay deterministic 1,000-delta streaming, `"Stop response"` / `Escape` cancellation (verifying zero layout shift, duplicate-cancel prevention, partial text + draft preservation, and Send restoration), abrupt EOF interruption, tool allow/deny outcomes, inert generated markup, and 10 navigation/resize/collapse cycles.

### Tests for User Story 2 (Mandatory — write/update BEFORE implementation) ⚠️

- [ ] T016 [P] [US2] Add deterministic 1,000-delta replay, split-SSE frame parsing, abrupt EOF interruption, non-interactive transcript running indicator check, inert generated markup (`AI15`), and non-color terminal cue assertions in `apps/desktop/test/chat-streaming.test.tsx` (`FE05`, `FE06`, `AI01`–`AI05`, `AI15`, `SC-003`, `SC-004`)
- [ ] T017 [P] [US2] Add `30×30px` circular Send ↔ `"Stop response"` swap tests (preserving `"Stop response"` label/tooltip, `Escape` cancellation, duplicate-cancel guard, partial text + draft preservation, Send restoration on terminal state), 10 collapse/navigation/resize cycle subscription/remount/run stability checks (`FE13`), and allowed vs. denied real tool/action-card outcome tests (`AI08`) in `apps/desktop/test/chat-session.test.tsx` and `apps/desktop/test/agent-run.test.tsx` (`FE08`, `FE13`, `AI04`, `AI06`, `AI08`, `SC-003`)

### Implementation for User Story 2

- [ ] T018 [US2] Refine `apps/desktop/src/components/ChatView.tsx` to match `preview.html` (`820px` max thread, `48px` horizontal gutters, `38px`/`26px` message gap, `#f5f4f2` `10px`-radius `344px`-max user bubble, `1.48` leading assistant prose, `Markdown` & `CodeBlock` monospace styling, real `ChatToolCalls` / action-card presentation at `9px` radius / `58px` min height for existing OpenAgent actions only, non-interactive running indicator with readable `#626260` label, and non-color `StatusDot`/text terminal & interruption `Banner`s; zero hardcoded `rounded-[2px]`) (`SurfaceInventoryItem.supportedStates`, `semanticRoles`, `nonColorStatusCue` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T019 [US2] Refine `apps/desktop/src/components/ChatPanel.tsx` (`46px` header with title/target + inline status badge and zero redundant toggle, `16px`-radius `87px`-min-height `ChatComposer` with `1px` `#93928e` compliant border, `12px 10px 7px 13px` padding, `0 1px 5px #00000006` shadow, `26px` `SegmentedControl` Chat/Agent mode switch, `26px` model picker trigger, and in-place `30×30px` circular Send ↔ `"Stop response"` swap wrapped in `@astryxdesign/core/Tooltip` with duplicate-cancel guard, `Escape` binding, zero layout shift, bounded live announcements, and zero unimplemented attachment controls; zero hardcoded `rounded-[2px]`) (`SurfaceInventoryItem.astryxComponents`, `accessibleNameRule` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T020 [US2] Run Slice 2 verification: `bun run typecheck`, `bun run lint`, `bun test apps/desktop/test/chat-streaming.test.tsx apps/desktop/test/chat-session.test.tsx apps/desktop/test/agent-run.test.tsx`, `bun test apps/sidecar/test`, and `bun run --cwd apps/desktop build`

**Checkpoint:** User Stories 1 and 2 work end-to-end with reference-fidelity transcript/composer, non-shift Send/Stop swap, invariant streaming, and zero unimplemented reference UI.

---

## Phase 5: User Story 3 — Complete all workflows by keyboard at 200% text scaling and Settings views (Priority: P2)

**Goal:** Refactor `SettingsView` inside the `#fdfdfd` inset main panel with horizontal `@astryxdesign/core/TabList` (`Models`, `Plugins`, `Sidecar`, `7px` tab radius) while keeping the main left sidebar visible with `Settings` selected; refine `ComposerModelPicker`, `SettingsModelsTab`, `PluginsPanel`, `SettingsSidecarTab`, and `ErrorBoundary` (`8px` field/button radii, `#93928e` `1px` borders, `#7665aa` focus outlines, keyboard completion, and `200%` non-clipping expansion).

**Independent Test:** Complete sidebar collapse, model search/selection, horizontal `Models`/`Plugins`/`Sidecar` tab switching, `AlertDialog` open/dismiss, and Settings → Chat return by keyboard alone at `1280×720` and `1440×900` (`100%` and `200%` text scaling, reduced motion, fallback font), verifying accessible names, focus restoration, and zero fixture secret exposure.

### Tests for User Story 3 (Mandatory — write/update BEFORE implementation) ⚠️

- [ ] T021 [P] [US3] Extend `apps/desktop/test/provider-ui.test.tsx` to verify main left sidebar remains visible with `Settings` selected (`Models`/`Plugins`/`Sidecar` rendered exclusively as horizontal `TabList` tabs inside the `820px` Settings container), internal `SettingsModelsTab` resize/container transition preserves provider selection, field values, keyboard focus, and unsaved edits across stacked vs. `220px`-roster + flexible-form layouts, keyboard-only `ComposerModelPicker` open/search/select/Escape focus return, `SettingsView` focus restoration (`data-settings-trigger="true"`), `AlertDialog` cancel/confirm focus return, and redacted diagnostics (`FE02`, `FE14`, `FE15`, `SC-002`, `SC-004`)
- [ ] T022 [P] [US3] Add `200%` text-scale non-clipping expansion (across nominal `26px`, `30×30px`, `30.5px`, `58px`, `87px`, `344px`, and `220px`-roster/`640px`-max-form bounds inside `820px`), zero unintended horizontal overflow at `1280×720` and `1440×900` (`100%` and `200%` text), `prefers-reduced-motion: reduce`, and fallback font zero-overflow regression checks in `apps/desktop/test/workbench-layout.test.tsx` (`FE14`, `SC-002`)

### Implementation for User Story 3

- [ ] T023 [P] [US3] Refine `apps/desktop/src/components/ComposerModelPicker.tsx` popover spacing, `10px` radius, `#93928e` `1px` border, `#eae9e7` selected item contrast (`#171717` / `#626260` text), `26px` trigger alignment, and keyboard/focus restoration (`SurfaceInventoryItem.supportedStates`, `semanticRoles` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T024 [P] [US3] Refine `apps/desktop/src/components/ErrorBoundary.tsx` alert presentation, compliant contrast, and recovery button focusability (`SurfaceInventoryItem.nonColorStatusCue`, `accessibleNameRule` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T025 [US3] Refactor `apps/desktop/src/components/SettingsView.tsx` to render inside the `#fdfdfd` inset `820px` (`--container-transcript`) container with horizontal `@astryxdesign/core/TabList` (`Models`, `Plugins`, `Sidecar` at `7px` radius, `46px` topbar header, zero duplicate outer Settings sidebar rail), and refine `apps/desktop/src/components/SettingsModelsTab.tsx`, `apps/desktop/src/components/PluginsPanel.tsx`, and `apps/desktop/src/components/SettingsSidecarTab.tsx`: keep the provider roster inside `Models`, use container queries driven by available content width (not viewport width alone) so `SettingsModelsTab` shows a `220px` nominal roster (`providerRosterWidth`) alongside a shrinkable (`min-w-0`) flexible form (`640px` max-width, never fixed/minimum) accounting for gaps/padding within `820px` and adapts into an accessible stacked layout when narrower without remounting or losing provider selection, field values, keyboard focus, or unsaved edits, with `8px` field/button radii, `#93928e` `1px` interactive borders, `AlertDialog` containment, non-color status cues, and preserved provider/vault/plugin/sidecar behavior (`SurfaceInventoryItem.shippedStatus`, `supportedStates` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T026 [US3] Run Slice 3 verification: `bun run typecheck`, `bun run lint`, `bun test apps/desktop/test/provider-ui.test.tsx apps/desktop/test/workbench-layout.test.tsx`, and `bun run --cwd apps/desktop build`

**Checkpoint:** All three user stories pass offline regression, typecheck, lint, and build gates.

---

## Phase 6: Polish, Native Accessibility, Visual Tolerance, Release Performance & Matrix Closeout

**Purpose:** Verify delivered native screenshots against `preview.html` tolerances and approved Visual Deviation Register, run mandatory native WCAG 2.2 AA & assistive-technology checks, execute release `min(100 ms, baseline p95 × 1.10)` performance capture, run full constitutional pre-merge checks, and close all 33 rows in `docs/architecture-coverage.md`.

- [ ] T027 Perform mandatory native Tauri WebView2 visual-tolerance and accessibility verification sized externally to WebView2 content viewports `1280×720` and `1440×900` CSS px (recording outer bounds and OS DPI scaling, `100%` and `200%` text scaling, `prefers-reduced-motion: reduce`, and fallback font metrics transitioning `FontSubstitutionRecord.metricCheckStatus` from `pending` to `passed` in `specs/008-desktop-brand-foundation/data-model.md`); capture delivered Chat (expanded `240px` & collapsed `52px`) and Settings comparison screenshots, verify `ReferenceToken.toleranceBand` (`±1px` geometry, `±0.5px` typography, exact `#rrggbb` / `VDR-01`–`VDR-06` deviations), verify zero unintended horizontal overflow across Settings (`Models` two-column vs. stacked container adaptation) at `1280×720` and `1440×900` including `200%` text, verify keyboard-only completion, `≥ 4.5:1` / `≥ 3:1` rendered contrast pairs, bounded screen-reader/assistive-technology announcements, packaged `16px` launcher icon legibility, and zero absent reference features (`FR-006`); record evidence in `specs/008-desktop-brand-foundation/visual-review.md` (`SC-001`, `SC-002`, `FE14`)
- [ ] T028 Execute the release-candidate native performance capture on the exact same Windows device, OS/WebView2, DPI scaling, outer window bounds / `1280×720` WebView2 CSS content viewport, release build configuration, and `apps/desktop/test/fixtures/perf-baseline-sidecar.ts` workload from `specs/008-desktop-brand-foundation/baseline.md`; verify `p95Ms <= releaseCeilingMs` (`min(100 ms, baseline p95 × 1.10)`), `droppedKeystrokes === 0`, `freezesObserved === 0`, and `streamTerminalOk === true` (`PerformanceBaselineRecord` in `specs/008-desktop-brand-foundation/data-model.md`), recording raw evidence in `specs/008-desktop-brand-foundation/baseline.md` (`SC-004`, `FE05`, `FE16`, `AI02`)
- [ ] T029 Run full constitutional pre-merge verification and `specs/008-desktop-brand-foundation/quickstart.md` validation across the final revision: `bun run typecheck`, `bun run lint`, `bun test packages/ai/test`, `bun test apps/sidecar/test`, `bun test apps/desktop/test`, `bun run --cwd apps/desktop build`, `bunx @astryxdesign/cli doctor --built apps/desktop/dist`, and `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` in `apps/desktop/src-tauri` (`SC-005`, `FE17`)
- [ ] T030 Update all 33 concept rows in `docs/architecture-coverage.md#008-desktop-brand-foundation` with delivered file references, exact tested commit SHA, verification commands, approved preview/deviation references, and passing results (keeping any incomplete check explicitly open) (`SC-005`)

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1):** No dependencies — zero production UI edits (`T001`–`T003`).
- **Foundational Blocking Gates (Phase 2):** Depends on Phase 1 (`T002`–`T003` feed `T004`–`T005`; `T006` runs in parallel). **BLOCKS all User Story implementation (Phases 3–5).**
- **User Story 1 (Phase 3 — P1 MVP):** Depends on Phase 2 completion (`T004`–`T007`).
- **User Story 2 (Phase 4 — P1):** Depends on Phase 3 theme/shell foundation (`T010`, `T012`, `T014`) so chat & composer style against the single Astryx theme authority and clean `46px` header.
- **User Story 3 (Phase 5 — P2):** Depends on Phase 3 theme/shell foundation (`T010`, `T012`, `T014`); can run in parallel with Phase 4 once Phase 3 completes.
- **Polish & Closeout (Phase 6):** Depends on Phases 3, 4, and 5 completion.

### Parallel Opportunities

- **Phase 1:** `T002` and `T003` alongside `T001`.
- **Phase 2:** `T006` (native-adapted previews & Visual Deviation Register approval) in parallel with `T004`–`T005` (Windows `0xc5585011` unblock + unmodified native baseline capture).
- **Phase 3 (US1):** `T008` and `T009` in parallel; `T010` (`openagentTheme.ts`) and `T011` (`src-tauri/icons/*`) in parallel before `T012`–`T014`.
- **Phase 4 (US2):** `T016` and `T017` in parallel before `T018`–`T019`.
- **Phase 5 (US3):** `T021` and `T022` in parallel; `T023` (`ComposerModelPicker`) and `T024` (`ErrorBoundary`) in parallel with `T025` (Settings inset `TabList` & tabs).

---

## Parallel Example: User Story 1

```text
# Tests in parallel (before implementation):
T008: Update theme/geometry/tolerance assertions in apps/desktop/test/workbench-layout.test.tsx
T009: Add 240/52px collapse continuity & focus restoration tests in apps/desktop/test/chat-session.test.tsx

# Independent asset & theme authoring in parallel (after Phase 2 gates pass):
T010: Author openagentTheme.ts (preview.html tokens + AA border/text roles) and regenerate Astryx outputs
T011: Derive src-tauri/icons/* from assets/Logo.svg and wire tauri.conf.json
```

---

## Implementation Strategy

### MVP First (Gates + User Story 1)

1. Complete **Phase 1 (Setup)** and **Phase 2 (Blocking Pre-Implementation Gates)** — record valid native `baseline p95` and explicit preview + Visual Deviation Register approvals.
2. Complete **Phase 3 (User Story 1 — MVP)** — single Astryx theme authority, `Logo.svg` shell/bundle icons, flush `#f5f4f2` collapsible sidebar (`240px`/`52px`), clean `46px` header, and `6px`-inset `#fdfdfd` `12px`-radius panel.
3. **STOP and VALIDATE:** Run `T015` slice gates and confirm MVP recognition, collapse/draft continuity, and zero Rust/TS regressions.

### Incremental Delivery

1. Phase 1 + Phase 2 → Blocking gates satisfied (zero production UI edits beforehand).
2. Add Phase 3 (`US1`) → Test independently → Reference-aligned collapsible shell MVP ready.
3. Add Phase 4 (`US2`) → Test independently → Transcript, real tool/action-card rows, `16px` composer, and `30×30px` Send/`"Stop response"` swap ready.
4. Add Phase 5 (`US3`) → Test independently → Horizontal Settings `TabList`, model picker, and all Settings tabs ready.
5. Complete Phase 6 → Visual tolerances + native comparison screenshots, WCAG 2.2 AA & AT review, release `min(100 ms, baseline p95 × 1.10)` capture, full pre-merge gates, and 33-row matrix closure.

---

## Architecture Traceability & Closeout

| Concept ID | Criterion | Vertical Slice | Implementation Tasks | Automated Test / Verification Tasks | Documentation & Matrix Closeout |
|---|---|---|---|---|---|
| `FE01` | `SC-001` | US1 | `T010`, `T012` | `T008`, `T015`, `T029` | `T030` |
| `FE02` | `SC-002` | US1, US3 | `T013`, `T014`, `T023`, `T025` | `T009`, `T021`, `T027` | `T030` |
| `FE03` | `SC-003` | US1 | `T014` | `T009`, `T015` | `T030` |
| `FE04` | `SC-004` | US1, US2 | `T014`, `T018`, `T019` | `T009`, `T016`, `T020` | `T030` |
| `FE05` | `SC-004` | Gate, US2, Closeout | `T018`, `T019` | `T005`, `T016`, `T028` | `T030` |
| `FE06` | `SC-003` | US2 | `T018`, `T019` | `T016`, `T020` | `T030` |
| `FE08` | `SC-003` | US2, US3 | `T019`, `T023`, `T025` | `T017`, `T020`, `T021` | `T030` |
| `FE13` | `SC-003` | US2 | `T014`, `T018`, `T019` | `T009`, `T017`, `T020` | `T030` |
| `FE14` | `SC-002` | US1, US2, US3, Closeout | `T010`, `T013`, `T018`, `T019`, `T023`–`T025` | `T009`, `T021`, `T022`, `T027` | `T030` |
| `FE15` | `SC-004` | US1, US2, US3 | `T012`, `T014`, `T025` | `T015`, `T021`, `T029` | `T030` |
| `FE16` | `SC-004` | Gate, Closeout | `T002`, `T018`, `T019` | `T004`, `T005`, `T028` | `T030` |
| `FE17` | `SC-005` | US1, US2, US3, Closeout | `T010`–`T014`, `T018`–`T019`, `T023`–`T025` | `T008`, `T015`, `T020`, `T026`, `T029` | `T030` |
| `AI01` | `SC-003` | US2 | `T018` | `T016`, `T020` | `T030` |
| `AI02` | `SC-004` | Gate, US2, Closeout | `T018`, `T019` | `T005`, `T016`, `T028` | `T030` |
| `AI03` | `SC-003` | US2 | `T018` | `T016`, `T020` | `T030` |
| `AI04` | `SC-003` | US2 | `T018`, `T019` | `T017`, `T020` | `T030` |
| `AI05` | `SC-003` | US2 | `T018` | `T016`, `T020` | `T030` |
| `AI06` | `SC-003` | US1, US2, US3 | `T014`, `T018`, `T025` | `T009`, `T017`, `T026` | `T030` |
| `AI08` | `SC-003` | US2 | `T018` | `T017`, `T020` | `T030` |
| `AI15` | `SC-004` | US2, US3 | `T018`, `T024`, `T025` | `T016`, `T020`, `T026` | `T030` |

- **Not Applicable rows (`FE07`, `FE09`–`FE12`, `AI07`, `AI09`–`AI14`, `AI16`):** Reconfirm during `T007` (`/speckit-analyze`) and `T030` that no out-of-scope caching, persistence, virtualization, multi-agent, editor, or terminal surface was introduced.
