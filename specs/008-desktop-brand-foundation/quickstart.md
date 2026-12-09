# Validate the desktop brand foundation

Use a checkout with repository dependencies, Bun, the Rust toolchain, and Tauri v2 desktop build prerequisites installed. Run commands from the repository root unless noted.

## Phase 0 — Mandatory pre-implementation blocking gates

Do **not** modify any production UI files (`apps/desktop/src/**`) until both gates below are completed and recorded:

1. **Gate 1 — Native performance baseline capture (BLOCKED until resolved):**
   - Resolve the Windows `0xc5585011` profiling policy blocker (`SeSystemProfilePrivilege` / elevated Administrator or profiling-enabled session) and follow every requirement in [baseline.md](baseline.md).
   - Build a production-configured native binary on the unmodified baseline revision (`tauri.conf.json` unchanged at default `1024×720`), drive `apps/desktop/test/fixtures/perf-baseline-sidecar.ts` (`OPENAGENT_SIDECAR_ENTRY`) after externally sizing the foreground window to WebView2 `1280 × 720` CSS px (`innerWidth × innerHeight`), record outer bounds, WebView content dimensions, and OS DPI scaling, run 1,000 deltas at 16 ms + 100 real keystrokes, and record raw input/compositor-presented frame timestamps, baseline `p95`, and the release ceiling `min(100 ms, baseline p95 × 1.10)` in [baseline.md](baseline.md).
2. **Gate 2 — Explicit visual preview approval (PENDING):**
   - Review [preview.html](preview.html) and its captures ([chat-1280x720.png](chat-1280x720.png), [chat-1440x900.png](chat-1440x900.png), [settings-1280x720.png](settings-1280x720.png), [settings-1440x900.png](settings-1440x900.png)) against [docs/brand-design-reference.md](../../docs/brand-design-reference.md), [assets/Logo.svg](../../assets/Logo.svg), and [b27ee9fa2145bdf7e34a06510bfbce07.webp](b27ee9fa2145bdf7e34a06510bfbce07.webp).
   - Record explicit Chat and Settings approval in [visual-review.md](visual-review.md) before starting Slice 1.

## Phase 1 — Astryx inspection and slice verification

3. **Inspect Astryx components and theme tooling before UI edits:**
   - Run `bunx @astryxdesign/cli component --list` and `bunx @astryxdesign/cli component <Name>` before editing or introducing any `@astryxdesign/core/*` usage.
   - Regenerate theme artifacts after updating `apps/desktop/src/themes/openagent/openagentTheme.ts`, and run `bunx @astryxdesign/cli doctor --built apps/desktop/dist` on the built output.
4. **Verify deterministic offline suites & continuity (`SC-003` / `SC-005`):**
   - Run `bun test apps/desktop/test` and `bun test apps/sidecar/test` and `bun test packages/ai/test`.
   - Verify streaming transcript order, cancellation (`Esc` and `Stop`), interrupted EOF, tool allow/deny presentation, draft preservation across navigation/resize, 10 navigation/resize cycles with zero extra runs or leaked subscriptions, zero execution commands emitted by theme updates, and zero raw secrets in diagnostics.
5. **Verify constitutional pre-merge quality gates (`SC-005`):**
   - `bun run typecheck`
   - `bun run lint`
   - `bun run --cwd apps/desktop build`
   - From `apps/desktop/src-tauri`: `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test`.

## Phase 2 — Native visual, accessibility, and performance release verification

6. **Verify native visual fidelity and accessibility (`SC-001` / `SC-002`):**
   - Inspect the running native Tauri desktop app (and packaged launcher/taskbar icon at smallest shipped size) sized externally to WebView2 content viewports `1280 × 720` and `1440 × 900` CSS px (recording outer bounds and OS DPI scaling), at both `100%` and `200%` text scaling, with `prefers-reduced-motion: reduce`, and with proprietary fonts unavailable (fallback stack active).
   - Complete the full workflow by keyboard alone (sidebar toggle, model selection, prompt composition, streaming stop, settings navigation, tab/provider switching, dialog cancel/confirm, and focus return).
   - Verify WCAG 2.2 AA contrast (`≥ 4.5:1` normal text, `≥ 3:1` large text, UI borders, icons, and `focus-visible` indicators), non-color status cues, and assistive-technology / screen-reader bounded status announcements (no per-token announcement flood).
7. **Verify release native streaming responsiveness (`SC-004`):**
   - Repeat the exact deterministic 1,000-update + 100-keystroke capture protocol from [baseline.md](baseline.md) on the release candidate using the same device, OS/WebView2, DPI scaling, outer window / `1280 × 720` WebView2 CSS viewport, and release build configuration.
   - Confirm `candidate p95 ≤ min(100 ms, baseline p95 × 1.10)`, all 100 keystrokes appear in order, zero UI freezes, and expected terminal stream completion.
8. **Finalize evidence in the shared matrix (`SC-005`):**
   - Record tested revision, exact commands, results, approved preview versions, native accessibility findings, and baseline/candidate performance evidence in [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation). Keep any unexecuted or failing check open.
