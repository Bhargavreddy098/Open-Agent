# Tasks: OpenAgent desktop brand foundation

**Input:** Design documents from `specs/008-desktop-brand-foundation/`
**Prerequisites:** [plan.md](plan.md), [spec.md](spec.md), [research.md](research.md), [data-model.md](data-model.md), [presentation.md](contracts/presentation.md), [baseline.md](baseline.md), [visual-review.md](visual-review.md), [quickstart.md](quickstart.md)

**Tests:** Mandatory under Constitution Principles VI–VII and [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation). Every applicable criterion (`SC-001`–`SC-005`) and matrix concept (`FE01`–`FE06`, `FE08`, `FE13`–`FE17`, `AI01`–`AI06`, `AI08`, `AI15`) maps to automated checks, constitutional pre-merge checks, and mandatory native accessibility and performance gates.

**Organization:** Tasks are grouped into Pre-Implementation Setup, Mandatory Blocking Pre-Implementation Gates, three vertical User Story slices (`US1`, `US2`, `US3`), and Final Release Verification & Matrix Closeout.

## Format: `- [ ] [TaskID] [P?] [Story?] Description with file path`

- **[P]**: Parallelizable (independent files, no dependency on incomplete tasks)
- **[Story]**: User story label (`[US1]`, `[US2]`, `[US3]`) used strictly in User Story phases

---

## Phase 1: Setup (Harness & Inspection Prerequisites — Zero Production UI Edits)

**Purpose:** Prepare the deterministic native performance fixture harness and inspect Astryx component contracts before touching any production UI code.

- [ ] T001 Inspect Astryx component catalog and prop contracts via `bunx @astryxdesign/cli component --list` and `component` queries against `apps/desktop/package.json` and `apps/desktop/AGENTS.md`, recording reusable primitives for `SurfaceInventoryItem.astryxComponents` (`specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T002 [P] Build an isolated deterministic fixture sidecar test entrypoint compatible with `OPENAGENT_SIDECAR_ENTRY` in `apps/desktop/test/fixtures/perf-baseline-sidecar.ts` implementing the `supervisor.rs` stdout `{"type":"ready","host":"127.0.0.1","port":<port>}` handshake, `OPENAGENT_SIDECAR_TOKEN` Bearer auth + Origin/CORS checks, `GET /health` (`{"status":"ok","port":<port>,"uptimeMs":<ms>}`), `GET /v1/providers` (connected synthetic provider), `GET /v1/providers/fixture/models` (`source: "static-fallback"`), `GET /v1/plugins`, and `POST /v1/chat/stream` emitting 1,000 numbered `text-delta` SSE frames at 16 ms intervals + `finish` (`PerformanceBaselineRecord.workloadSpec` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T003 [P] Verify unmodified baseline frontend and release-profile Tauri build prerequisites (`bun run --cwd apps/desktop build` and release target configuration in `apps/desktop/src-tauri/Cargo.toml`) without altering `apps/desktop/src/**`

---

## Phase 2: Foundational — Mandatory Blocking Pre-Implementation Gates

**Purpose:** Resolve the blocked native performance baseline measurement and obtain explicit visual preview approval.

**⚠️ CRITICAL BLOCKING GATE:** Production UI files (`apps/desktop/src/**`, `apps/desktop/src-tauri/icons/**`, `apps/desktop/src-tauri/tauri.conf.json`) **MUST NOT** be modified until **T004, T005, T006, and T007** are all completed and verified. No waiver or DOM/Chromium substitution is permitted.

- [ ] T004 Resolve the Windows profiling permission blocker (`0xc5585011` / `SeSystemProfilePrivilege` in an elevated Administrator or profiling-enabled session, or validated QPC clock-correlated `PresentMon` + OS input capture) and verify clean start/stop capture per `specs/008-desktop-brand-foundation/baseline.md` (`PerformanceBaselineRecord.blockerCode`, `PerformanceBaselineRecord.environmentSpec` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T005 Run the unmodified baseline release build (with `apps/desktop/src-tauri/tauri.conf.json` unchanged) against `apps/desktop/test/fixtures/perf-baseline-sidecar.ts`, externally size the `"main"` window to a WebView2 content viewport of `1280×720` CSS px (`innerWidth × innerHeight`), record outer window bounds, WebView dimensions, and OS DPI scaling, focus the composer, inject 100 real OS keystrokes (1 every 10th delta from delta 10), and record raw timestamps, `samplesMs`, `p95Ms`, derived `releaseCeilingMs` (`min(100 ms, baseline p95 × 1.10)`), `droppedKeystrokes`, `freezesObserved`, `streamTerminalOk`, `traceArtifactPath`, `phase`, and `gateStatus` (`data-model.md` `PerformanceBaselineRecord`) in `specs/008-desktop-brand-foundation/baseline.md`
- [ ] T006 [P] Review `specs/008-desktop-brand-foundation/preview.html` and captures (`chat-1280x720.png`, `chat-1440x900.png`, `settings-1280x720.png`, `settings-1440x900.png`) against `docs/brand-design-reference.md`, `assets/Logo.svg`, and `specs/008-desktop-brand-foundation/b27ee9fa2145bdf7e34a06510bfbce07.webp`, recording explicit Chat and Settings `PreviewApprovalRecord.previewPath`, `referenceScreenshot`, `tokenReference`, `decision`, `reviewer`, and `decisionDate` (`specs/008-desktop-brand-foundation/data-model.md`) in `specs/008-desktop-brand-foundation/visual-review.md`
- [ ] T007 Run read-only `/speckit-analyze` across `specs/008-desktop-brand-foundation/` and `docs/architecture-coverage.md#008-desktop-brand-foundation` and resolve any consistency or gate blockers before starting User Story 1

**Checkpoint:** Valid native `baseline p95` recorded, both visual previews explicitly approved, and read-only analysis clean — production UI implementation may begin.

---

## Phase 3: User Story 1 — Recognize OpenAgent and begin work (Priority: P1) 🎯 MVP

**Goal:** Deliver the canonical OpenAgent mark (in-app and native bundle icons), single authoritative warm light Astryx theme, licensed typography stack, and refined shell/navigation alignment across Chat ↔ Settings while preserving drafts and focus.

**Independent Test:** Launch a fixture workspace from the branded shell, verify canonical primitives/spacing/radii and single token authority, navigate Chat → Settings → Chat, and confirm the draft, selected model, accessible names, and focus restoration survive with zero execution commands emitted by theme changes.

### Tests for User Story 1 (Mandatory — write/update BEFORE implementation) ⚠️

- [ ] T008 [P] [US1] Update token, palette, canonical `1.5/4/8/12 px` radius scale, `56px` aligned header height, restrained elevation, and single-authority assertions (retiring `SWISS_PALETTE`, `WORKBENCH_LAYOUT.minRadius`/`maxRadius`/`shadows`, and `--radius-swiss`; aligning `WORKBENCH_LAYOUT.topBarHeight` to `56`; asserting all 13 canonical primitives and accessible semantic roles) in `apps/desktop/test/workbench-layout.test.tsx` (`FE01`, `FE17`, `SC-001`)
- [ ] T009 [P] [US1] Add shell branding, zero-execution-command-on-theme-render, Chat ↔ Settings draft preservation, and focus restoration assertions in `apps/desktop/test/chat-session.test.tsx` (`FE02`, `FE03`, `FE04`, `FE14`, `SC-001`–`SC-004`)

### Implementation for User Story 1

- [ ] T010 [P] [US1] Author canonical `DesignPrimitive` (`category`, `referenceVersion`, `exactValue`, `unit`), accessible `SemanticRole` (`themeSlug`, `purpose`, `state`, `foregroundToken`, `backgroundToken`, `borderOrFocusToken`, `accessibleSubstitute`, `contrastRatio`), and licensed `FontSubstitutionRecord` (`canonicalStack`, `redistributionRights`, `approvedSubstituteStack`, `openTypeFeatures`, `metricCheckStatus` initialized to `pending` until native fallback verification in `T027`) per `specs/008-desktop-brand-foundation/data-model.md` in `apps/desktop/src/themes/openagent/openagentTheme.ts`, then regenerate `apps/desktop/src/astryx-themes.ts` and `apps/desktop/src/themes/openagent/` via `@astryxdesign/cli`
- [ ] T011 [P] [US1] Derive native bundle icon assets (`icon.ico`, `icon.icns`, `32x32.png`, `128x128.png`, `128x128@2x.png`) from `assets/Logo.svg` (`BrandAsset.masterSource`, `variant`, `intrinsicRatio`, `minSizePx`, `clearSpacePx`, `targetSurface`, `backgroundToken` in `specs/008-desktop-brand-foundation/data-model.md`) in `apps/desktop/src-tauri/icons/` and wire `bundle.icon` paths in `apps/desktop/src-tauri/tauri.conf.json`
- [ ] T012 [US1] Retire `SWISS_PALETTE`, `WORKBENCH_LAYOUT.minRadius`, `WORKBENCH_LAYOUT.maxRadius`, `WORKBENCH_LAYOUT.shadows`, `--radius-swiss`, and duplicate color aliases from `apps/desktop/src/design-tokens.ts` and `apps/desktop/src/tokens.css`, align `WORKBENCH_LAYOUT.topBarHeight` and `--spacing-topbar` (`3.5rem`) to the `56px` header baseline (or consume the Astryx theme header height token directly across `Sidebar.tsx`, `ChatPanel.tsx`, and `SettingsView.tsx`), and keep only structural layout widths, scrollbar styling, focus-visible rules, and OS shortcut helpers (`FE01`, `NFR-002`)
- [ ] T013 [US1] Replace `TerminalGlyph` with an aspect-ratio-preserving OpenAgent brand mark component (`BrandAsset.variant`, `minSizePx`, `clearSpacePx` in `specs/008-desktop-brand-foundation/data-model.md`) in `apps/desktop/src/components/Icons.tsx` and update `apps/desktop/src/components/Sidebar.tsx` (`Bone`/`Parchment` rail, `56px` aligned header, `Linen` selection state, non-color status text + `StatusDot`, implementing `SurfaceInventoryItem.routeOrComponent`, `shippedStatus`, `ownerModule`, `astryxComponents`, `supportedStates`, `semanticRoles`, `nonColorStatusCue`, and `accessibleNameRule` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T014 [US1] Verify root `<Theme>` integration, shell top bar alignment, and Settings ↔ Chat focus/draft continuity in `apps/desktop/src/main.tsx`, `apps/desktop/src/App.tsx`, and `apps/desktop/src/components/ChatPanel.tsx` (`SurfaceInventoryItem.routeOrComponent`, `ownerModule`, `accessibleNameRule` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T015 [US1] Run Slice 1 verification: `bun run typecheck`, `bun run lint`, `bun test apps/desktop/test/workbench-layout.test.tsx apps/desktop/test/chat-session.test.tsx`, `bun run --cwd apps/desktop build`, `bunx @astryxdesign/cli doctor --built apps/desktop/dist`, and `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` in `apps/desktop/src-tauri`, plus packaged icon legibility check at smallest shipped size (`16px`)

**Checkpoint:** User Story 1 (MVP) is complete and independently verified — branded shell, consolidated Astryx theme, and native icons pass offline and Rust gates.

---

## Phase 4: User Story 2 — Follow and stop a running agent (Priority: P1)

**Goal:** Refine streaming chat transcript, markdown/code blocks, tool call outcomes, run progress/terminal states, error/interrupted banners, and the anchored composer with reachable `Stop` and invariant stream ordering.

**Independent Test:** Replay deterministic 1,000-delta streaming, `Stop` / `Esc` cancellation during window resize and Settings navigation, abrupt EOF interruption, tool allow/deny outcomes, inert generated markup, and 10 navigation/resize cycles; confirm exact transcript, terminal state, non-color cues, and zero leaked subscriptions.

### Tests for User Story 2 (Mandatory — write/update BEFORE implementation) ⚠️

- [ ] T016 [P] [US2] Add deterministic 1,000-delta replay, split-SSE frame parsing, abrupt EOF interruption, inert generated markup (`AI15`), and non-color terminal cue assertions in `apps/desktop/test/chat-streaming.test.tsx` (`FE05`, `FE06`, `AI01`–`AI05`, `AI15`, `SC-003`, `SC-004`)
- [ ] T017 [P] [US2] Add `Esc`/button cancellation during resize and Settings navigation, 10 navigation/resize cycle subscription/run stability checks (`FE13`), and allowed vs. denied tool outcome preservation tests (`AI08`) in `apps/desktop/test/chat-session.test.tsx` and `apps/desktop/test/agent-run.test.tsx` (`FE08`, `FE13`, `AI04`, `AI06`, `AI08`, `SC-003`)

### Implementation for User Story 2

- [ ] T018 [US2] Refine transcript column proportions, right-aligned user bubble (`8px` radius, replacing hardcoded `rounded-[2px]`), left-aligned assistant turns, focusable transcript scroll region, `CodeBlock` monospace styling, `ChatToolCalls` allow/error cues, and non-color `StatusDot`/text terminal & interruption `Banner` states in `apps/desktop/src/components/ChatView.tsx` (`SurfaceInventoryItem.supportedStates`, `semanticRoles`, `nonColorStatusCue` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T019 [US2] Refine `ChatPanel` `56px` top bar and anchored `ChatComposer` container (`1px` border, `12px`/`4px` canonical radii replacing hardcoded `rounded-[2px]`, restrained elevation), `SegmentedControl` Chat/Agent mode, reachable `Stop` action, `tabular-nums` usage readout, and bounded status announcements (no per-token live-region chatter) in `apps/desktop/src/components/ChatPanel.tsx` (`SurfaceInventoryItem.astryxComponents`, `accessibleNameRule` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T020 [US2] Run Slice 2 verification: `bun run typecheck`, `bun run lint`, `bun test apps/desktop/test/chat-streaming.test.tsx apps/desktop/test/chat-session.test.tsx apps/desktop/test/agent-run.test.tsx`, `bun test apps/sidecar/test`, and `bun run --cwd apps/desktop build`

**Checkpoint:** User Stories 1 and 2 work end-to-end with invariant streaming, cancellation, tool outcomes, and non-color states.

---

## Phase 5: User Story 3 — Work by keyboard at larger text sizes (Priority: P2)

**Goal:** Refine `ComposerModelPicker`, `SettingsView`, `SettingsModelsTab`, `PluginsPanel`, `SettingsSidecarTab`, and `ErrorBoundary`, guaranteeing keyboard-only completion, focus containment/restoration, non-color status, and clean reflow at `1280×720` and `1440×900` (`100%` and `200%` text, reduced motion, and fallback fonts).

**Independent Test:** Complete model search/selection, provider/plugin/sidecar inspection, `AlertDialog` open/dismiss, and return to chat by keyboard alone at `1280×720` and `1440×900` (`200%` text, reduced motion, fallback font), verifying accessible names, focus return, and zero fixture secret exposure.

### Tests for User Story 3 (Mandatory — write/update BEFORE implementation) ⚠️

- [ ] T021 [P] [US3] Extend `apps/desktop/test/provider-ui.test.tsx` with keyboard-only `ComposerModelPicker` open/search/select/Escape focus return, `SettingsView` focus restoration, `AlertDialog` cancel/confirm focus return, and redacted diagnostics checks (`FE02`, `FE14`, `FE15`, `SC-002`, `SC-004`)
- [ ] T022 [P] [US3] Add `200%` text-scale reflow, `prefers-reduced-motion: reduce`, non-color status, and fallback font zero-clipping regression checks in `apps/desktop/test/workbench-layout.test.tsx` (`FE14`, `SC-002`)

### Implementation for User Story 3

- [ ] T023 [P] [US3] Refine `ComposerModelPicker` popover spacing, `Linen` selected item contrast, search input alignment, and keyboard/focus restoration in `apps/desktop/src/components/ComposerModelPicker.tsx` (`SurfaceInventoryItem.supportedStates`, `semanticRoles` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T024 [P] [US3] Refine `ErrorBoundary` alert presentation, contrast, and recovery button focusability in `apps/desktop/src/components/ErrorBoundary.tsx` (`SurfaceInventoryItem.nonColorStatusCue`, `accessibleNameRule` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T025 [US3] Refine `SettingsView` rail (`56px` aligned header), `Linen` selected tab state, `Back to Chat` alignment, and `SettingsModelsTab`, `PluginsPanel`, and `SettingsSidecarTab` label/field/button rhythm, `1px` borders, `4px` canonical radii, `AlertDialog` containment, and non-color connection/validation states in `apps/desktop/src/components/SettingsView.tsx`, `apps/desktop/src/components/SettingsModelsTab.tsx`, `apps/desktop/src/components/PluginsPanel.tsx`, and `apps/desktop/src/components/SettingsSidecarTab.tsx` (`SurfaceInventoryItem.shippedStatus`, `supportedStates` in `specs/008-desktop-brand-foundation/data-model.md`)
- [ ] T026 [US3] Run Slice 3 verification: `bun run typecheck`, `bun run lint`, `bun test apps/desktop/test/provider-ui.test.tsx apps/desktop/test/workbench-layout.test.tsx`, and `bun run --cwd apps/desktop build`

**Checkpoint:** All three user stories pass offline regression, typecheck, lint, and build gates.

---

## Phase 6: Polish, Native Accessibility, Release Performance & Matrix Closeout

**Purpose:** Execute mandatory native WebView2 accessibility, assistive-technology, font-fallback, release performance, full pre-merge checks, and shared architecture coverage matrix closure (`SC-001`–`SC-005`).

- [ ] T027 Perform mandatory native Tauri WebView2 accessibility and visual verification with the running window sized externally to WebView2 content viewports `1280×720` and `1440×900` CSS px (recording outer bounds and OS DPI scaling, `100%` and `200%` text scaling, `prefers-reduced-motion: reduce`, and fallback font metrics transitioning `FontSubstitutionRecord.metricCheckStatus` from `pending` to `passed` in `specs/008-desktop-brand-foundation/data-model.md`), verifying keyboard-only completion, `≥ 4.5:1` / `≥ 3:1` rendered contrast pairs, non-color status cues, bounded screen-reader/assistive-technology announcements, packaged launcher icon legibility, and zero absent surfaces (`FR-006`); record evidence in `specs/008-desktop-brand-foundation/visual-review.md` (`SC-001`, `SC-002`, `FE14`)
- [ ] T028 Execute the release-candidate native performance capture on the exact same Windows device, OS/WebView2, DPI scaling, outer window bounds / `1280×720` WebView2 CSS content viewport, release build configuration, and `apps/desktop/test/fixtures/perf-baseline-sidecar.ts` workload from `specs/008-desktop-brand-foundation/baseline.md`; verify `p95Ms <= releaseCeilingMs` (`min(100 ms, baseline p95 × 1.10)`), `droppedKeystrokes === 0`, `freezesObserved === 0`, and `streamTerminalOk === true` (`PerformanceBaselineRecord` in `specs/008-desktop-brand-foundation/data-model.md`), recording raw evidence in `specs/008-desktop-brand-foundation/baseline.md` (`SC-004`, `FE05`, `FE16`, `AI02`)
- [ ] T029 Run full constitutional pre-merge verification and `specs/008-desktop-brand-foundation/quickstart.md` validation across the final revision: `bun run typecheck`, `bun run lint`, `bun test packages/ai/test`, `bun test apps/sidecar/test`, `bun test apps/desktop/test`, `bun run --cwd apps/desktop build`, `bunx @astryxdesign/cli doctor --built apps/desktop/dist`, and `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` in `apps/desktop/src-tauri` (`SC-005`, `FE17`)
- [ ] T030 Update all 33 concept rows in `docs/architecture-coverage.md#008-desktop-brand-foundation` with delivered file references, exact tested commit SHA, verification commands, and passing results (leaving any incomplete check explicitly open) (`SC-005`)

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1):** No dependencies — safe to execute without modifying production UI (`T001`–`T003`).
- **Foundational Blocking Gates (Phase 2):** Depends on Phase 1 (`T002`–`T003` feed `T004`–`T005`; `T006` can run in parallel). **BLOCKS all User Story implementation (Phases 3–5).**
- **User Story 1 (Phase 3 — P1 MVP):** Depends on Phase 2 completion (`T004`–`T007`).
- **User Story 2 (Phase 4 — P1):** Depends on Phase 3 theme/shell foundation (`T010`, `T012`, `T014`) so streaming surfaces style against the single Astryx theme authority.
- **User Story 3 (Phase 5 — P2):** Depends on Phase 3 theme/shell foundation (`T010`, `T012`, `T014`); can run in parallel with Phase 4 once Phase 3 completes.
- **Polish & Closeout (Phase 6):** Depends on Phases 3, 4, and 5 completion.

### Parallel Opportunities

- **Phase 1:** `T002` and `T003` can run in parallel alongside `T001`.
- **Phase 2:** `T006` (visual preview approval) can run in parallel with `T004`–`T005` (Windows profiling unblock + native baseline capture).
- **Phase 3 (US1):** `T008` and `T009` (tests) in parallel; `T010` (`openagentTheme.ts`) and `T011` (`src-tauri/icons/*`) in parallel before `T012`–`T014`.
- **Phase 4 (US2):** `T016` and `T017` (tests) in parallel before `T018`–`T019`.
- **Phase 5 (US3):** `T021` and `T022` (tests) in parallel; `T023` (`ComposerModelPicker`) and `T024` (`ErrorBoundary`) in parallel with `T025` (Settings tabs).

---

## Parallel Example: User Story 1

```text
# Tests in parallel (before implementation):
T008: Update token/single-authority assertions in apps/desktop/test/workbench-layout.test.tsx
T009: Add shell branding/draft/focus/theme-isolation tests in apps/desktop/test/chat-session.test.tsx

# Independent asset & theme authoring in parallel (after Phase 2 gates pass):
T010: Author openagentTheme.ts and regenerate Astryx outputs
T011: Derive src-tauri/icons/* from assets/Logo.svg and wire tauri.conf.json
```

---

## Implementation Strategy

### MVP First (Gates + User Story 1)

1. Complete **Phase 1 (Setup)** and **Phase 2 (Blocking Pre-Implementation Gates)** — record valid native `baseline p95` and explicit preview approvals.
2. Complete **Phase 3 (User Story 1 — MVP)** — single Astryx theme authority, canonical primitives, `Logo.svg` shell/bundle icons, and branded navigation.
3. **STOP and VALIDATE:** Run `T015` slice gates and confirm MVP recognition, draft preservation, and zero Rust/TS regressions.

### Incremental Delivery

1. Phase 1 + Phase 2 → Blocking gates satisfied (zero production UI edits beforehand).
2. Add Phase 3 (`US1`) → Test independently → Branded shell MVP ready.
3. Add Phase 4 (`US2`) → Test independently → Streaming chat, cancellation, tool states, and composer refined.
4. Add Phase 5 (`US3`) → Test independently → Model picker and all Settings tabs refined.
5. Complete Phase 6 → Native accessibility/AT review, release `min(100 ms, baseline p95 × 1.10)` capture, full pre-merge gates, and matrix closure.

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
| `FE13` | `SC-003` | US2 | `T018`, `T019` | `T017`, `T020` | `T030` |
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
