# Validate the desktop brand foundation (Reference-Fidelity Revision)

Use a checkout with repository dependencies, Bun, the Rust toolchain, and Tauri v2 desktop build prerequisites installed. Run commands from the repository root unless noted.

## Phase 0 — Mandatory pre-implementation blocking gates

Do **not** modify any production UI files (`apps/desktop/src/**` or `apps/desktop/src-tauri/**`) until both gates below are completed and recorded:

1. **Gate 1 — Native performance baseline capture (BLOCKED until resolved):**
   - Resolve the Windows `0xc5585011` profiling policy blocker (`SeSystemProfilePrivilege` / elevated Administrator or validated QPC-correlated compositor capture) per [baseline.md](baseline.md).
   - Build a release-configured native binary on the unmodified baseline revision (`tauri.conf.json` unchanged at default `1024×720`), launch `apps/desktop/test/fixtures/perf-baseline-sidecar.ts` via `OPENAGENT_SIDECAR_ENTRY`, externally resize the foreground window to WebView2 `1280 × 720` CSS px (`innerWidth × innerHeight`), record outer bounds, WebView dimensions, and OS DPI scaling, inject 100 real keystrokes during the 1,000-delta (16 ms) stream, and record `baseline p95` and `min(100 ms, baseline p95 × 1.10)` in [baseline.md](baseline.md).
2. **Gate 2 — Native-adapted preview & Visual Deviation Register approval (REOPENED / PENDING):**
   - Generate native-adapted Chat (expanded & collapsed sidebar) and Settings comparison previews (representative OpenAgent data, `6px` inset `#fdfdfd` main panel, `#f5f4f2` flush sidebar, `Logo.svg` mark, horizontal Settings tabs, `30×30px` Send/Stop slot, no browser mockup outer frame) at `1280×720` and `1440×900`.
   - Record tolerances (`±1px` geometry, `±0.5px` typography) and all WCAG/native adaptations (`#93928e`/`#8d8c88` `1px` interactive borders, `#626260` muted-on-selected/placeholder/running text) in the Visual Deviation Register and obtain explicit approval in [visual-review.md](visual-review.md).

## Phase 1 — Astryx inspection and slice verification

3. **Inspect Astryx components and theme tooling before UI edits:**
   - Inspect `@astryxdesign/core` contracts (`SideNav`/`List`, `TabList`, `Tooltip`, `Chat`, `SegmentedControl`, `Button`, `IconButton`, `TextInput`, `TextArea`, `Selector`, `AlertDialog`, `Banner`, `StatusDot`) before editing `apps/desktop/src/`.
   - Regenerate theme artifacts after updating `apps/desktop/src/themes/openagent/openagentTheme.ts`, and run `bunx @astryxdesign/cli doctor --built apps/desktop/dist` on the built output.
4. **Verify deterministic offline suites & continuity (`SC-003` / `SC-005`):**
   - Run `bun test apps/desktop/test`, `bun test apps/sidecar/test`, and `bun test packages/ai/test`.
   - Verify: `240px`/`52px` sidebar collapse from sidebar header (zero top-bar toggle), preserved draft/scroll/focus/stream across collapse and Chat ↔ Settings transitions, horizontal `Models`/`Plugins`/`Sidecar` Settings tabs inside the `820px` container (never in sidebar), responsive `SettingsModelsTab` container-query transition (`220px` nominal roster + flexible `max-width: 640px` form vs. stacked layout preserving selection/field values/focus/unsaved edits with zero horizontal overflow at `1280×720` and `1440×900` including `200%` text), `30×30px` Send → `"Stop response"` swap (preventing duplicate cancels, keeping `Escape`, restoring Send), non-interactive transcript running indicator, `10` navigation/resize/collapse cycles with zero remounts/extra runs/leaked subscriptions, zero theme execution commands, and zero exposed fixture secrets.
5. **Verify constitutional pre-merge quality gates (`SC-005`):**
   - `bun run typecheck`
   - `bun run lint`
   - `bun run --cwd apps/desktop build`
   - From `apps/desktop/src-tauri`: `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test`.

## Phase 2 — Native visual, accessibility, and performance release verification

6. **Verify native visual fidelity, tolerances, and accessibility (`SC-001` / `SC-002`):**
   - Size the running native Tauri desktop app externally to WebView2 `1280 × 720` and `1440 × 900` CSS px (recording outer bounds and DPI scaling), inspect comparison screenshots against `preview.html` tolerances and Visual Deviation Register, and verify packaged launcher icon at `16px`.
   - Test `100%` and `200%` text scaling (verifying nominal `26px`/`30×30px`/`30.5px`/`58px`/`87px`/`344px` controls expand cleanly without clipping), `prefers-reduced-motion: reduce`, and fallback font metrics (`FontSubstitutionRecord.metricCheckStatus` → `passed`).
   - Complete sidebar collapse, model selection, composition, `"Stop response"`/`Escape`, Settings tabs, and `AlertDialog` dismissal by keyboard alone; verify `≥ 4.5:1` text / `≥ 3:1` interactive borders & `#7665aa` `focus-visible` contrast and screen-reader/assistive-technology bounded announcements.
7. **Verify release native streaming responsiveness (`SC-004`):**
   - Repeat the exact deterministic 1,000-update + 100-keystroke capture protocol from [baseline.md](baseline.md) on the release candidate under identical hardware, DPI scaling, `1280 × 720` WebView2 viewport, and release build flags. Confirm `candidate p95 ≤ min(100 ms, baseline p95 × 1.10)`, zero dropped keystrokes, zero freezes, and expected terminal stream completion.
8. **Finalize evidence in the shared matrix (`SC-005`):**
   - Update all 33 rows in [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation) with tested revision, commands, approved screenshot/deviation references, native accessibility results, and performance evidence. Keep any incomplete check open.
