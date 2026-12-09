# Implementation Plan: OpenAgent desktop brand foundation

**Branch:** `008-desktop-brand-foundation` · **Date:** 2026-12-09 · **Spec:** [spec.md](spec.md) · **Design Reference:** [brand-design-reference.md](../../docs/brand-design-reference.md) · **Visual Reference:** [b27ee9fa2145bdf7e34a06510bfbce07.webp](b27ee9fa2145bdf7e34a06510bfbce07.webp)

## Summary

Apply the canonical OpenAgent mark ([Logo.svg](../../assets/Logo.svg)), warm light palette, refined typography, and calm layout proportions to all existing desktop workflows without altering sidecar execution authority, transport contracts, or security boundaries. Deliver work through **a mandatory blocking pre-implementation gate phase followed by three vertical slices**:

- **Gate Phase (Blocking Pre-Implementation):** Resolve the Windows profiling permission blocker (`0xc5585011`), record the valid unmodified native streaming input-to-presentation `p95` baseline in [baseline.md](baseline.md), and obtain explicit reviewer approval of both representative previews (Chat and Settings in [preview.html](preview.html) and [visual-review.md](visual-review.md)). **Do NOT modify production UI (`apps/desktop/src/**` or native bundle UI/icons) until both blocking gates are completed.**
- **Slice 1 (P1 — Story 1):** Consolidate theme authority under [openagentTheme.ts](../../apps/desktop/src/themes/openagent/openagentTheme.ts), derive native Tauri bundle icons from `assets/Logo.svg`, replace placeholder shell marks, and refine the branded shell, sidebar rail, top bar, and navigation.
- **Slice 2 (P1 — Story 2):** Refine streaming chat presentation, execution/tool progress, interruption/denial non-color cues, long technical output scrolling, and the anchored composer while keeping stop reachability and stream ordering invariant.
- **Slice 3 (P2 — Story 3 & Release Verification):** Refine Settings (`Models`, `Plugins`, `Sidecar`), `ComposerModelPicker`, `ErrorBoundary`, and empty/loading/error states, then execute mandatory cross-surface native accessibility, assistive-technology, architectural matrix, pre-merge, and `min(100 ms, baseline p95 × 1.10)` release performance gates.

## Technical Context

- **Language / Version:** TypeScript 5 (`strict: true`), React 19 (`^19.0.0`), Rust (Tauri v2 desktop shell), CSS / StyleX (`@stylexjs/stylex ^0.19.2`), ESM-only (`"type": "module"`).
- **Primary Dependencies:** `@astryxdesign/core` (`^0.7.20`), `@astryxdesign/theme-neutral` (`^0.7.20`), `@astryxdesign/cli` (`^0.7.20`), `@tailwindcss/vite` (`^4.0.0`), Vite 6 (`^6.2.0`), `@tauri-apps/api` (`^2.4.0`), `@tauri-apps/cli` (`^2.13.0`).
- **Storage:** None added. Theme tokens and brand assets are static local assets; existing OS keychain (`SecretStore`) and in-memory session/alias handling remain unchanged.
- **Testing:** Bun test (`bun test apps/desktop/test`, `bun test apps/sidecar/test`, `bun test packages/ai/test`) with `@testing-library/react` and `happy-dom`; TypeScript & lint gates (`bun run typecheck`, `bun run lint`); Rust shell gates (`cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`); Astryx build check (`astryx doctor --built apps/desktop/dist`); plus mandatory native WebView2 visual, keyboard/assistive-technology, and clock-correlated compositor latency verification.
- **Target Platform:** Desktop application (Tauri v2 WebView shell on Windows WebView2 primary verification host, `1280×720` compact and `1440×900` standard presets, including `200%` text scaling and `prefers-reduced-motion: reduce`).
- **Project Type:** Tauri v2 + React presentation layer (`apps/desktop`) paired with local Bun sidecar (`apps/sidecar`) and UI-agnostic SDK (`packages/ai`).
- **Performance Goals:** Release candidate streaming p95 input-to-visible-render latency MUST satisfy `candidate p95 ≤ min(100 ms, baseline p95 × 1.10)` across the deterministic 1,000-delta (16 ms interval) + 100-keystroke workload at `1280×720`, with zero dropped keystrokes, zero UI freezes, and uninterrupted terminal stream completion.
- **Constraints:** Preserve all 13 canonical color primitives, spacing scale (`4..64 px`), radii (`1.5, 4, 8, 12 px`), and canonical typography/shadow tokens; zero unauthorized proprietary font bundling; single Astryx token authority (no parallel palettes or competing UI libraries); zero `@openagent/ai` imports or raw secret retention in `apps/desktop`; zero speculative workflows beyond existing shipped capabilities; WCAG 2.2 AA compliance.
- **Scale / Scope:** Existing desktop presentation surfaces only (`Sidebar`, `ChatPanel`, `ChatView`, `ComposerModelPicker`, `SettingsView`, `SettingsModelsTab`, `SettingsSidecarTab`, `PluginsPanel`, `ErrorBoundary`, theme tokens, and native bundle icons).

## Constitution Check

*GATE: Evaluated before Phase 0 research and re-checked post-design. Outstanding pre-implementation gates are explicitly held open — zero waivers or false certifications.*

| Principles | Before research | Post-design review |
|---|---|---|
| **I–II (Process & SDK Isolation)** | Desktop renders sidecar HTTP/SSE events; `@openagent/ai` stays strictly inside `apps/sidecar`. | [Presentation contract](contracts/presentation.md) introduces zero execution authority, zero wire payload changes, zero IPC changes, and zero `@openagent/ai` imports in `apps/desktop`. |
| **III–IV (ES6+, Astryx, Native React)** | Preserve strict TypeScript, typed errors, Astryx `<Theme>` root, per-component `@astryxdesign/core/*` imports, and layout-only Tailwind. | Single theme authority consolidated in `openagentTheme.ts`; duplicate `SWISS_PALETTE` and `:root`/color overrides slated for migration/removal; Astryx CLI component inspection required before any component edits; zero competing UI libraries or speculative state stores. |
| **V–VI (Rust Shell & Vertical Slices)** | Restrict Rust/Tauri changes to icon/bundle metadata; keep `.unwrap()`/`.expect()`/`panic!` out of production paths; use offline fixture-first slices. | [Quickstart](quickstart.md) enforces `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`, offline fixtures, and credential-free synthetic workspace testing. |
| **VII (Architecture-Driven Feature Development)** | [Feature matrix](../../docs/architecture-coverage.md#008-desktop-brand-foundation) classifies all 33 concerns (20 Applicable, 13 Not Applicable). | All five RADIO dimensions, state ownership, surface inventory, and verification strategies are complete. **Open blocking pre-implementation gates:** (1) valid native performance baseline capture in [baseline.md](baseline.md), and (2) explicit approval of both visual previews in [visual-review.md](visual-review.md). Implementation MUST NOT start until both are recorded. |

## Mandatory Pre-Implementation Blocking Gates

Production UI code (`apps/desktop/src/**`) and native UI/icon bundle resources MUST NOT be modified until **both** blocking gates below are satisfied and recorded:

### Gate 1 — Mandatory Blocking Pre-Implementation Task: Native Performance Baseline Capture

- **Status:** **BLOCKED (Moved to Mandatory Pre-Implementation Task)**
- **Preserved Performance Budget:** `candidate p95 ≤ min(100 ms, baseline p95 × 1.10)`, with zero dropped/reordered keystrokes, zero UI freezes, and uninterrupted completion to the expected terminal event.
- **Documented Windows Profiling Permission Blocker:**
  - On 2026-12-09 (baseline revision `a2722248738f7847e7d3a3058ea8bfa71448801e02d1d4010e6b5ca7658da2fa`), `OpenInputDesktop` succeeded and WPR (`wpr.exe`) was available, but starting the GPU presentation profile failed with **Windows error `0xc5585011`** (*"failed to enable the policy to profile system performance"*).
  - Additionally, `PresentMon`, Edge WebDriver (`msedgedriver`), and Tauri WebDriver (`tauri-driver`) were absent from `PATH`, `apps/desktop/src-tauri/target` contained debug output only, and no production-native fixture entrypoint was wired for `OPENAGENT_SIDECAR_ENTRY`.
- **Requirements to Resolve and Unblock:**
  1. Execute capture in an elevated Administrator session or under a Windows account granted `SeSystemProfilePrivilege` (*Profile system performance*) so WPR/ETW GPU & input profiling starts cleanly without `0xc5585011` (or use a validated clock-correlated compositor frame tool such as `PresentMon` + OS input timestamps on the same monotonic QPC clock in a profiling-permitted session).
  2. Build a release-configured Tauri v2 desktop binary (`apps/desktop/src-tauri`) with production frontend assets (`bun run --cwd apps/desktop build`) on the **unmodified** baseline revision (`tauri.conf.json` unchanged at default `1024×720`).
  3. Wire the isolated deterministic test sidecar `apps/desktop/test/fixtures/perf-baseline-sidecar.ts` (`T002`) via `OPENAGENT_SIDECAR_ENTRY` (implementing the stdout `ready` handshake, Bearer-authenticated `GET /health`, `GET /v1/providers`, `GET /v1/providers/fixture/models`, and `POST /v1/chat/stream` SSE contract documented in [baseline.md](baseline.md) with zero real secrets) emitting **1,000 numbered deltas at 16 ms intervals** followed by the terminal `finish` event.
  4. Size the running `"main"` window externally (via OS/WebView harness without modifying production code) so the **WebView2 client content viewport** is **`1280 × 720` CSS pixels** (`innerWidth × innerHeight`), distinguish outer physical bounds from inner WebView dimensions, keep the composer focused, and inject **100 real OS keyboard inputs** (1 lowercase ASCII character every 10th delta starting at delta 10), measuring each character from OS input timestamp to first compositor-presented frame displaying that character.
  5. Record full environment metadata (including DPI scaling, outer window bounds, and WebView content dimensions), raw timestamps, frame IDs, sorted 100-sample `p95`, derived release ceiling `min(100 ms, baseline p95 × 1.10)`, draft order check, zero-freeze proof, and terminal completion in [baseline.md](baseline.md). `happy-dom` and Chromium `preview.html` timings are invalid substitutes.

### Gate 2 — Mandatory Blocking Pre-Implementation Task: Explicit Visual Preview Approval

- **Status:** **PENDING EXPLICIT APPROVAL**
- **Artifacts for Review:** [preview.html](preview.html), [chat-1280x720.png](chat-1280x720.png), [chat-1440x900.png](chat-1440x900.png), [settings-1280x720.png](settings-1280x720.png), [settings-1440x900.png](settings-1440x900.png), reviewed against [docs/brand-design-reference.md](../../docs/brand-design-reference.md), [assets/Logo.svg](../../assets/Logo.svg), and [b27ee9fa2145bdf7e34a06510bfbce07.webp](b27ee9fa2145bdf7e34a06510bfbce07.webp).
- **Requirement:** Explicit approval decisions for both Chat and Settings previews (with reviewer and date) MUST be recorded in [visual-review.md](visual-review.md) before Slice 1 begins.

## Project Structure

### Documentation (this feature)

```text
specs/008-desktop-brand-foundation/
├── spec.md                              # Feature specification (FR-001–008, NFR-001–003, SC-001–005)
├── plan.md                              # This file (RADIO, gates, blockers, slice plan)
├── research.md                          # Phase 0 decisions (tokens, contrast, fonts, icons, baseline)
├── data-model.md                        # Phase 1 static design entities & verification records
├── baseline.md                          # Native performance baseline protocol & 0xc5585011 blocker
├── quickstart.md                        # End-to-end gate, slice, a11y, and performance validation guide
├── visual-review.md                     # Preview captures, contrast probe, and approval ledger
├── preview.html                         # Standalone HTML/CSS approval preview (Chat & Settings)
├── chat-1280x720.png                    # Compact Chat preview capture
├── chat-1440x900.png                    # Standard Chat preview capture
├── settings-1280x720.png                # Compact Settings preview capture
├── settings-1440x900.png                # Standard Settings preview capture
├── b27ee9fa2145bdf7e34a06510bfbce07.webp # Visual layout & typography reference screenshot
├── checklists/
│   └── requirements.md                  # Spec quality checklist
└── contracts/
    └── presentation.md                  # Boundary contracts, state matrix & surface scope
```

### Source Code (repository root)

```text
assets/
├── Logo.svg                             # Canonical master OpenAgent vector mark + wordmark
├── Logo.png                             # Raster master reference
└── Logo.jpg                             # Raster reference

apps/desktop/
├── src/
│   ├── main.tsx                         # Root <Theme> + Astryx CSS imports (entry point)
│   ├── astryx-themes.ts                 # Generated Astryx theme registry (do not hand-edit)
│   ├── themes/openagent/
│   │   ├── openagentTheme.ts            # Single authoritative authored Astryx theme (colors, fonts, radii, shadows)
│   │   └── openagent.{css,js,d.ts}      # Generated Astryx theme outputs
│   ├── design-tokens.ts                 # Retire SWISS_PALETTE, minRadius/maxRadius/shadows; align topBarHeight (56px) & layout/shortcut helpers
│   ├── tokens.css                       # Retire --radius-swiss & duplicate palette aliases; align --spacing-topbar (3.5rem) / focus-visible glue
│   ├── App.tsx                          # Top-level Chat <-> Settings surface & focus restoration
│   ├── chat-session.ts                  # Authoritative presentation session owner (draft, stream, stop)
│   ├── transport/
│   │   ├── sidecar-client.ts            # Authenticated HTTP/SSE client (unchanged contract)
│   │   └── tauri-ipc.ts                 # Least-privilege Tauri IPC bridge (unchanged contract)
│   └── components/
│       ├── Icons.tsx                    # Replace placeholder TerminalGlyph with Logo.svg emblem/mark
│       ├── Sidebar.tsx                  # Branded pale rail, session notice, Settings trigger + status
│       ├── ChatPanel.tsx                # Compact top bar, transcript host, anchored ChatComposer & Stop
│       ├── ChatView.tsx                 # Empty/onboarding states, transcript scroll, Markdown/CodeBlock/Tools/Banners
│       ├── ComposerModelPicker.tsx      # Model search popover, refresh, keyboard navigation & selection
│       ├── SettingsView.tsx             # Settings rail, Back to Chat, Models / Plugins / Sidecar tabs
│       ├── SettingsModelsTab.tsx        # Provider roster, connection/auth/alias/base URL, disconnect AlertDialog
│       ├── SettingsSidecarTab.tsx       # Sidecar status table & restart action
│       ├── PluginsPanel.tsx             # Plugin table, registration collapsible form, remove AlertDialog
│       └── ErrorBoundary.tsx            # Render fault isolation Banner
├── test/
│   ├── fixtures/
│   │   └── perf-baseline-sidecar.ts     # Deterministic OPENAGENT_SIDECAR_ENTRY fixture (/health, /v1/providers, /v1/providers/fixture/models, /v1/chat/stream)
│   ├── workbench-layout.test.tsx        # Update token/layout assertions for consolidated openagentTheme, 56px header, and canonical radii
│   ├── chat-session.test.tsx            # Stream ordering, cancellation, EOF, navigation/resize continuity
│   ├── chat-streaming.test.tsx          # Incremental delta rendering & terminal state fixtures
│   ├── agent-run.test.tsx               # Agent turns, tool call states, denial/failure cues
│   └── provider-ui.test.tsx             # Settings, model picker, plugin, and sidecar diagnostics fixtures
└── src-tauri/
    ├── tauri.conf.json                  # Window defaults (1024×720 unmodified baseline) & bundle icon paths
    ├── icons/                           # Master-derived icon.ico, icon.icns, PNG sizes from Logo.svg
    └── src/                             # Rust shell supervision & vault (no UI logic; pre-merge cargo gates)

docs/
├── brand-design-reference.md            # Canonical CSS typography/shadow reference & refinement rules
├── frontend-architecture.md             # 33-concept catalog (FE01–FE17, AI01–AI16)
└── architecture-coverage.md             # Shared feature coverage matrix (#008-desktop-brand-foundation)
```

**Structure Decision:** Evolve the existing `apps/desktop` Astryx theme and component structure in place. Keep `apps/sidecar` and `packages/ai` untouched, placing the isolated deterministic performance fixture entrypoint strictly under test fixtures at `apps/desktop/test/fixtures/perf-baseline-sidecar.ts`.

## Complexity Tracking

> No Constitution Check exceptions or speculative abstractions are introduced.

| Violation | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| None | — | — |

## Frontend system design and decisions

Linked feature matrix record: [docs/architecture-coverage.md#008-desktop-brand-foundation](../../docs/architecture-coverage.md#008-desktop-brand-foundation) (20 Applicable concepts, 13 Not Applicable concepts).

### RADIO design summary

| Dimension | Decision, owners, contracts, and verification |
|---|---|
| **Requirements** | Deliver brand identity (`Logo.svg`), warm light semantic theme, typography refinement, and visual consistency across all existing desktop workflows (`Story 1–3`, `FR-001–008`, `NFR-001–003`). Measurable release criteria: `SC-001` (exact 13 primitives, spacing/radii, zero parallel token authorities, approved previews), `SC-002` (keyboard-only completion, `1280×720` & `1440×900`, `200%` text, `4.5:1`/`3:1` contrast, non-color cues, reduced motion), `SC-003` (zero behavioral drift, 10 navigation/resize cycles with zero leaked subscriptions or extra runs), `SC-004` (`candidate p95 ≤ min(100 ms, baseline p95 × 1.10)`, zero dropped keystrokes/freezes, zero execution commands from styling, zero exposed secrets), and `SC-005` (all 33 matrix rows verified + all pre-merge gates green). |
| **Architecture** | Unidirectional presentation dependency: `openagentTheme.ts` → generated `astryx-themes.ts` → `<Theme>` → React views. `chat-session.ts` remains sole presentation owner of drafts, stream transcript, and cancellation; `sidecar-client.ts` and `apps/sidecar` remain sole owners of transport and run execution; `src-tauri` owns bundle icons, child supervision, and `SecretStore`. Theme updates emit zero sidecar commands (`FE01`, `FE03`, `FE04`, `FE15`, `FE17`). |
| **Data Model** | Static presentation entities (`BrandAsset`, `DesignPrimitive`, `SemanticRole`, `FontSubstitutionRecord`, `SurfaceInventoryItem`) plus gate/evidence records (`PreviewApprovalRecord`, `PerformanceBaselineRecord`) defined in [data-model.md](data-model.md). Zero persisted user data or storage schema changes (`FE10` Not Applicable). |
| **Interface Design** | Boundary invariants, state coverage (`default`, `hover`, `focus-visible`, `active`, `selected`, `disabled`, `loading`, `error`), Astryx component composition, and shipped vs absent surface scope defined in [contracts/presentation.md](contracts/presentation.md). Focus containment/restoration, `Esc` stop/dismiss, bounded status announcements, and non-color indicators apply across every interactive surface (`FE02`, `FE06`, `FE08`, `FE14`, `AI01`, `AI03`–`AI06`, `AI08`, `AI15`). |
| **Optimizations** | Measure unmodified native baseline under identical release conditions (`1,000` deltas @ 16 ms + `100` keystrokes at `1280×720`) before UI edits per [baseline.md](baseline.md). Keep styling static/CSS-token-driven without per-delta React state allocations or speculative batching; only introduce targeted memoization if post-change native measurements breach `min(100 ms, baseline p95 × 1.10)` and back any change with ordering/cancellation regression tests (`FE05`, `FE13`, `FE16`, `AI02`). |

### Architecture decisions and alternatives

1. **Single theme authority via Astryx `defineTheme`:** Consolidate all palette, typography, radius (`1.5, 4, 8, 12 px`), `56px` shell header sizing, and selective elevation (`--shadow-subtle`, `--shadow-subtle-2`) tokens in `openagentTheme.ts`. Retire `SWISS_PALETTE`, `WORKBENCH_LAYOUT.minRadius`/`maxRadius`/`shadows`, `--radius-swiss`, and duplicate CSS color overrides from `design-tokens.ts` and `tokens.css`; align `WORKBENCH_LAYOUT.topBarHeight` and `--spacing-topbar` to `56px` (`3.5rem`) (or consume the Astryx theme header token directly) and replace hardcoded `rounded-[2px]` utilities in `ChatPanel.tsx`/`ChatView.tsx` with canonical radii. *Rejected alternative:* overriding `:root` CSS variables, keeping conflicting `48px` / `2px` constants in `design-tokens.ts`/`tokens.css`, or using raw Tailwind hex/arbitrary classes.
2. **Semantic contrast substitution without mutating canonical primitives:** Preserve all 13 primitives verbatim (`FR-003`) while binding interactive borders, `focus-visible` outlines (`≥ 3:1`), and body/muted text (`≥ 4.5:1`) to accessible semantic roles documented in [research.md](research.md) (e.g., restricting `Stone #cdcdc9` at `1.59:1` strictly to non-identifying decorative dividers). *Rejected alternative:* darkening the canonical primitive hex values or shipping low-contrast text/outlines.
3. **Licensed font substitutions without unauthorized bundling:** Apply canonical stacks and scale (`12, 14, 22, 26` px for compact desktop UI; `ss08`, `ss09`, `tnum` features) using documented licensed substitutes (`Inter`/system sans, `JetBrains Mono`/`Cascadia Mono`/system mono, `EB Garamond`/system serif) until proprietary `CursorGothic`/`berkeleyMono` redistribution rights exist. *Rejected alternative:* downloading/bundling unlicensed commercial fonts or applying `72px` display sizing to desktop controls.
4. **Master-derived brand assets with size-appropriate geometry:** Derive `src-tauri/icons/*` (`icon.ico`, `icon.icns`, PNGs) and the in-app brand component from `assets/Logo.svg`, defining explicit clear space and emblem-only vs lockup size thresholds so the smallest shipped icon remains legible. *Rejected alternative:* keeping `TerminalGlyph` or shrinking the full wordmark lockup to `16px`.
5. **Pre-implementation baseline gate over DOM approximation:** Hold all production UI edits behind the Windows profiling blocker resolution (`0xc5585011`) and clock-correlated native baseline capture rather than substituting `happy-dom` or Chromium HTML timings.

### Surface inventory (existing capabilities only)

| Surface / File | Astryx & brand composition | Required states & non-color cues | Verification focus |
|---|---|---|---|
| **Native Shell Icons** (`src-tauri/icons/*`, `tauri.conf.json`) | Master-derived `.ico`, `.icns`, PNGs from `assets/Logo.svg` | Crisp silhouette on light/dark OS taskbar & launcher | Smallest shipped size legibility (`16px`–`32px`), aspect ratio |
| **Root & ErrorBoundary** (`main.tsx`, `ErrorBoundary.tsx`) | `<Theme theme={themes[defaultThemeSlug]} mode="light">`, `Banner`, `Button`, `Stack` | Fault recovery state with explicit error text & `Try again` | Single `<Theme>` authority, `role="alert"`, focusable recovery |
| **Sidebar Rail** (`Sidebar.tsx`, `Icons.tsx`) | Brand mark (`Logo.svg` replacement for `TerminalGlyph`), `Button`, `Divider`, `Kbd`, `StatusDot`, `Text` | Hover, focus-visible, active, selected/session note, sidecar status text + dot | `56px`/aligned rail header, `Bone`/`Parchment` contrast, keyboard tab |
| **Chat Top Bar & Composer** (`ChatPanel.tsx`) | `IconButton`, `ChatComposer`, `ChatSendButton`, `SegmentedControl`, `Button` (`Stop`), `TextArea`, `Text` (`tabular-nums`) | Default, hover, focus-visible, active, streaming (`Stop` + `Esc`), disabled (preview/unconfigured) | Reachable `Stop`, focus restoration, `4px`/`12px` radius, `1px` border |
| **Transcript & Execution** (`ChatView.tsx`) | `Banner`, `Button`, `ChatToolCalls`, `CodeBlock`, `Heading`, `Markdown`, `Spinner`, `StatusDot`, `Text` | Empty/onboarding, loading, streaming, completed, cancelled, timed out, max turns, failed, tool allow/error | Region scroll without moving composer, long paths/code, non-color terminal cues |
| **Model Picker** (`ComposerModelPicker.tsx`) | `Popover`, `TextInput` (search), `List`/`ListItem`, `IconButton` (refresh), `StatusDot`, `Button` | Open/closed, search filter, empty, loading, selected (`aria-selected`), disabled | Arrow/Enter/Escape navigation, focus return to trigger/input |
| **Settings Shell & Tabs** (`SettingsView.tsx`, `SettingsModelsTab.tsx`, `PluginsPanel.tsx`, `SettingsSidecarTab.tsx`) | `Button`, `Divider`, `Kbd`, `List`/`ListItem`, `Selector`, `TextInput`, `InputGroup`, `SegmentedControl`, `CheckboxInput`, `Collapsible`, `Table`, `Banner`, `AlertDialog`, `StatusDot` | Default, hover, focus-visible, selected tab/provider, loading, error, validation warning, `AlertDialog` open/dismiss, restarting | Aligned labels/fields/buttons, draft preservation on return, `AlertDialog` focus trap & return, zero secret exposure |
| **Absent Surfaces** | *(None created)* | Explicit exclusions: workspace file tree, standalone editor, interactive terminal emulator, standalone diff viewer, multi-agent tab, dark theme, user avatar menu | Verify zero speculative UI or routes introduced (`FR-006`) |

### Mandatory native accessibility verification requirements

All native accessibility requirements from `NFR-001`, `SC-002`, and `FE14` remain **mandatory and non-waivable**:

1. **Keyboard-only end-to-end completion:** Verify complete navigation, sidebar toggle, model selection (`ComposerModelPicker`), prompt composition, streaming cancellation (`Esc` and `Stop`), settings navigation (`⌘,` / `Ctrl+,`), provider/plugin/sidecar actions, `AlertDialog` confirmation/dismissal, and return to chat using keyboard alone at both `1280×720` and `1440×900`.
2. **200% text scaling & reflow:** Verify zero horizontal page overflow, zero clipped essential controls, and reachable composer/stop controls at `200%` text size at both `1280×720` and `1440×900`, including with proprietary fonts unavailable (fallback stack active).
3. **Focus visibility, containment, and restoration:** Verify `≥ 3:1` `focus-visible` outlines across all surfaces (never clipped), focus containment inside open `AlertDialog` / `Popover` overlays, and deterministic focus restoration on close or Chat ↔ Settings return.
4. **Contrast & non-color semantics:** Verify actual rendered foreground/background pairs (`≥ 4.5:1` normal text, `≥ 3:1` large text) and UI/border/icon indicators (`≥ 3:1`), plus explicit textual/symbolic cues (`StatusDot` + label, `Banner`, icons) for every pending, streaming, completed, cancelled, interrupted, and denied/error state.
5. **Reduced motion & assistive technology (AT):** Verify `prefers-reduced-motion: reduce` suppresses nonessential animations (e.g., pulsing dots/transitions), and run a native screen-reader / assistive-technology inspection confirming accurate accessible names/roles/values and bounded status announcements without per-token speech floods.

### Mandatory architectural verification & pre-merge quality gates

All architectural and constitutional gates from Principles I–VII and `SC-003`–`SC-005` remain **mandatory and non-waivable**:

- **Astryx conformance:** Inspect `bunx @astryxdesign/cli component --list` and `component <Name>` before edits; zero raw HTML controls where Astryx primitives exist; zero competing UI libraries; layout-only Tailwind; `bunx @astryxdesign/cli doctor --built apps/desktop/dist` green.
- **Process, SDK, and secret isolation:** `bun run lint` verifies zero `@openagent/ai` imports in `apps/desktop`, ESM/ES6+ conformance, and zero secret leakage in diagnostics.
- **Offline deterministic regression suites:** `bun test packages/ai/test`, `bun test apps/sidecar/test`, and `bun test apps/desktop/test` pass with updated layout/token assertions plus new/extended tests covering navigation/resize continuity (10 cycles, zero extra runs or leaked subscriptions), theme-change zero-command isolation, non-color states, and inert generated markup (`AI15`).
- **Build & Rust shell gates:** `bun run typecheck`, `bun run --cwd apps/desktop build`, and in `apps/desktop/src-tauri`: `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test`.
- **Matrix closure (`SC-005`):** Update [docs/architecture-coverage.md#008-desktop-brand-foundation](../../docs/architecture-coverage.md#008-desktop-brand-foundation) with tested commit SHA, exact commands, and passing results for all 20 Applicable rows (and keep any unexecuted check open until verified).

## Vertical-Slice Delivery Outline (Ready for `/speckit-tasks`)

Task generation (`/speckit-tasks`) MUST sequence tasks strictly under the following gate structure:

1. **Phase 1 — Mandatory Blocking Pre-Implementation Gate Tasks (Must complete before any production UI edits):**
   - **T-GATE-01:** Resolve Windows profiling permission blocker (`0xc5585011` / `SeSystemProfilePrivilege` or validated QPC-correlated frame capture), wire isolated deterministic `OPENAGENT_SIDECAR_ENTRY` fixture, build unmodified release binary, run the 1,000-delta + 100-keystroke trace at `1280×720`, and record valid `baseline p95` + release ceiling `min(100 ms, baseline p95 × 1.10)` in [baseline.md](baseline.md).
   - **T-GATE-02:** Obtain and record explicit reviewer approval for both Chat and Settings visual previews ([preview.html](preview.html) and captures) in [visual-review.md](visual-review.md).
2. **Phase 2 — Slice 1: Branded Shell, Authoritative Theme & Navigation (P1 / Story 1):**
   - Inspect Astryx component contracts via CLI; consolidate tokens in `openagentTheme.ts` and regenerate `astryx-themes.ts`; retire `SWISS_PALETTE`, `minRadius`/`maxRadius`/`shadows`, and `--radius-swiss` while aligning `WORKBENCH_LAYOUT.topBarHeight` (`56px`) and `--spacing-topbar` (`3.5rem`) in `design-tokens.ts`/`tokens.css`; generate/verify `Logo.svg`-derived native icons in `src-tauri/icons/*` and in-app mark in `Icons.tsx`/`Sidebar.tsx`; refine `Sidebar` and `ChatPanel` header layout; update token/layout and shell tests; verify `typecheck`, `lint`, `build`, and `cargo` gates.
3. **Phase 3 — Slice 2: Streaming Chat, Execution States & Composer (P1 / Story 2):**
   - Refine `ChatView.tsx` and `ChatPanel.tsx` (`ChatComposer`, `SegmentedControl`, `ChatToolCalls`, `CodeBlock`, `Markdown`, `Banner`, `Stop`, run progress & terminal states) to match approved preview proportions and non-color semantics; verify stream ordering, cancellation, interrupted EOF, tool denial, inert markup, and 10 navigation/resize cycle invariants in deterministic tests.
4. **Phase 4 — Slice 3: Settings, Model Picker, Cross-Surface Native A11y & Release Performance Gate (P2 / Story 3 & SC-001–005):**
   - Refine `ComposerModelPicker`, `SettingsView`, `SettingsModelsTab`, `PluginsPanel`, `SettingsSidecarTab`, and `ErrorBoundary`; verify keyboard-only completion, `200%` scaling, contrast ratios, reduced motion, assistive-technology announcements, and packaged launcher icon on the native Tauri build; execute the post-implementation native performance capture confirming `candidate p95 ≤ min(100 ms, baseline p95 × 1.10)` with zero dropped keystrokes/freezes; run full pre-merge gates and update [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation).
