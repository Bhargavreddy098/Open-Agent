# Phase 2 — Native Windows App Feasibility

> **Status:** **`PASS`** (Phase 2 deliverables verified on `05c2c7a` working tree; **Phase 0 remains `OPEN`** under the owner-authorized limited deferral recorded in [phase-0-baseline.md](phase-0-baseline.md#64-authorized-limited-phase-0-deferral-2026-12-14). **Phase 3 has NOT been started.**)  
> **Plan Reference:** [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md)  
> **Scope:** Phase 2 only — a separate native Rust binary at `apps/desktop/native/` built on GPUI Kit alone, opening a real Windows window, taking keyboard input, moving focus, dismissing overlays, resizing, switching theme, and exposing accessible names without WebView2, Tauri, or a JS renderer. Legacy `apps/desktop/src`, `apps/desktop/src-tauri`, `apps/sidecar`, and `packages/ai` are untouched; the existing desktop app remains the default.

---

## 1. Phase Report Summary (Phase 2)

- **Phase Number & Status:** Phase 2 — **`PASS`**
- **Tested Revision:** `05c2c7a4f197ea5ec2fe8029b51dd24e91e00943d8130702a01f85ee093eb5ef` (`docs: consolidate AGENTS.md governance and architecture boundaries`) plus the uncommitted Phase 2 working-tree diff described in §3.
- **Phase 0 Limited Deferral Preserved:** All unresolved Phase 0 items in [phase-0-baseline.md](phase-0-baseline.md) and [docs/architecture-coverage.md](../architecture-coverage.md) remain explicitly marked **`OPEN`** (never `PASS`).
- **Normative Skills, Guides & Dependencies Read in Full:**
  - `.agents/skills/gpui-kit-design-guides/SKILL.md` & `references/design-guides.md` (complete)
  - `.agents/skills/gpui-kit/SKILL.md`, `references/coding-guides.md` (complete), `references/conventions.md`, `references/recipes.md`, `references/usage.md`, `references/gpui/test.md`
  - `rust-module-layout`, `rust-style-clippy`, `rust-testing`, `rust-code-review`, `rust-cargo-build`, `rust-dependencies`, `rust-stable`, `rust-workspace`
  - `AGENTS.md`, `apps/desktop/AGENTS.md`, `docs/architecture/layers.json`, `scripts/architecture/rules.ts`, `scripts/lint.ts`, `.github/workflows/ci.yml`
  - Pinned crate sources: `gpui-kit 1.0.0`, `gpui-component 1.0.0`, `gpui-base 1.0.0`, `gpui 0.3.0`, `gpui-kit-assets 1.0.0`

---

## 2. Native Crate & Dependency Pinning

| Item | Value |
|---|---|
| Manifest | `apps/desktop/native/Cargo.toml` |
| Package | `openagent-native` `0.1.0`, edition `2024`, `publish = false` |
| Binaries | `openagent-native` (`src/main.rs`); library `openagent_native` (`src/lib.rs`) |
| Direct UI dependency | `gpui-kit = "=1.0.0"` only (dev-dependency adds `test-support`; optional `driver` feature adds `gpui-kit/driver`) |
| Lockfile | `apps/desktop/native/Cargo.lock` (`852` packages locked, `rustc 1.100.1`, `x86_64-pc-windows-msvc`) |
| Transitive GPUI Kit internals | `gpui 0.3.0`, `gpui-base 1.0.0`, `gpui-component 1.0.0`, `gpui-kit-assets 1.0.0` — pulled transitively through `gpui-kit`, never declared directly |
| Toolchain | `cargo 1.100.1`, `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Packaging collision | None — binary name `openagent-native` differs from legacy `openagent-desktop`; `[lib]` name `openagent_native` differs from `openagent_desktop_lib` |

**Crate source vs local guides:** The `gpui-kit 1.0.0` crate source (fetched from crates.io) was read for the exact signatures used: `gpui_kit::application`, `gpui_kit::init`, `gpui_kit::open_window`, `gpui_kit::assets::Assets`, `gpui_kit::component::{ActiveTheme, Theme, ThemeMode, WindowExt, button::{Button, ButtonVariants}, input::{Input, InputEvent, InputState}, switch::Switch, h_flex, v_flex}`, `gpui_kit::test::{TestWindowExt, TestSupportExt}`, `gpui_kit::driver` (`GPUI_KIT_DRIVER=stdin`, `GPUI_KIT_DRIVER_SIZE`). No API was invented by analogy.

---

## 3. Changed & Created Files (Phase 2 Only)

- `apps/desktop/native/Cargo.toml` — package manifest, `gpui-kit = "=1.0.0"`, `driver` feature, `test-support` dev-dependency.
- `apps/desktop/native/Cargo.lock` — generated lockfile pinning the full dependency graph.
- `apps/desktop/native/src/main.rs` — binary entry calling `openagent_native::app::run()`.
- `apps/desktop/native/src/lib.rs` — module root (`app`, `features`, `platform`).
- `apps/desktop/native/src/app.rs` — `AppShell` root view + `run()` bootstrap (`application().with_assets(...).run(...)`, `init`, `open_window`).
- `apps/desktop/native/src/platform/mod.rs` — `main_window_options` (centered 1080×720, title `OpenAgent`, min 720×520, resizable).
- `apps/desktop/native/src/features/mod.rs` — feature module root.
- `apps/desktop/native/src/features/workspace/mod.rs` — `WorkspaceView`: Chat/Settings navigation, message input + transcript, dark-mode switch, About dialog, accessible status region.
- `apps/desktop/native/tests/ui.rs` — `8` UI integration tests (`#[gpui_kit::test]`) over the production view.
- `docs/gpui-migration/phase-2-report.md` — this report.
- `docs/gpui-migration/evidence/phase-2-native-window.png` — real-window screenshot captured via the GPUI Kit driver on Windows.
- `docs/architecture-coverage.md` — appended Phase 2 record.

**Not modified:** `apps/desktop/src/**`, `apps/desktop/src-tauri/**`, `apps/sidecar/**`, `packages/ai/**`, `scripts/**`, `package.json`, `skills-lock.json`. The existing desktop app remains the default.

---

## 4. Architecture & Design Decisions

- **Module layering (matches `scripts/architecture/rules.ts` `classifyNativeModuleLayer`):** `main` → `app` → `features::workspace`; `platform` → (no internal deps); `features` → `platform`/`contracts`/`transport` only when real consumers exist. No empty scaffolding: `contracts/` and `transport/` are intentionally absent until Phases 3–4 introduce real payloads and HTTP/SSE.
- **State ownership:** `WorkspaceView` is the single owner of `section`, `draft: Entity<InputState>`, `messages: Vec<Message>`, `next_message_id`, and `dark_mode`. `AppShell` owns only the `Entity<WorkspaceView>`. `Message.id` is a monotonic domain ID, never a list index, so appended rows keep stable `ElementId`s.
- **Behavior vs presentation:** interaction behavior comes from GPUI Kit components (`Button`, `Input`, `Switch`, `Dialog`); `WorkspaceView` supplies only theme tokens (`cx.theme().background/foreground/muted/muted_foreground/radius`) and rem-based layout (`p_4`, `gap_3`, `px_3`, `py_2`, `text_sm`, `text_xl`). No raw hex/rgb/hsla literals.
- **Keyboard/pointer/focus:** `Input` retains its own focus; `Button`/`Switch` are Tab stops; the `About…` dialog opens through `WindowExt::open_dialog` (Root owns focus trap and restoration) and dismisses on `Escape`.
- **Accessibility:** status region exposes `Role::Status` + `aria_label`; input has `aria_label("Message")`; switch has a visible label; buttons have accessible names.
- **Theme:** `Theme::change(ThemeMode::Dark/Light, None, cx)` switches the global theme; first launch uses GPUI Kit defaults (no legacy localStorage read/migration).
- **No secrets, no network, no process spawn:** Phase 2 touches no keychain, no sidecar, no `Command::new`. `DEP-DENY-10/11/12/13` remain satisfied.

---

## 5. Verification Evidence (Executed on `2026-12-15`)

| Gate / Suite | Command | Exit | Observed Result | Status |
|---|---|---:|---|---|
| Format check | `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --all -- --check` | `0` | clean | **PASS** |
| Compile check | `cargo check --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets` | `0` | `Finished dev profile` | **PASS** |
| Clippy (deny warnings) | `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings` | `0` | `0` warnings | **PASS** |
| Native test suite | `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked` | `0` | `8 passed; 0 failed` (`tests/ui.rs`) | **PASS** |
| Debug build (driver) | `cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver` | `0` | `Finished dev profile` | **PASS** |
| Repo lint + skills + arch | `bun run lint` | `0` | `Lint passed (199 TS files)`, `skills=31 guides=31 violations=0`, `fatal=0 advisory=2 filesAnalyzed=202 edgesAnalyzed=1032` | **PASS** |
| Architecture check | `bun run check:arch` | `0` | `fatal=0 advisory=2` (`2` pre-existing intra-layer cycles) | **PASS** |
| Governance fixtures | `bun test scripts/skills/skills.test.ts scripts/architecture/architecture.test.ts` | `0` | `21 pass, 0 fail` (`92` assertions) | **PASS** |
| Cargo metadata | `cargo metadata --no-deps --format-version 1 --manifest-path apps/desktop/native/Cargo.toml` | `0` | `openagent-native 0.1.0` resolved | **PASS** |

### UI integration tests (`apps/desktop/native/tests/ui.rs`, `8/8`)

| Test | Proves |
|---|---|
| `sends_a_message_and_clears_the_draft` | Click input, type, click Send → status `1 message(s) sent`, transcript present, empty state gone, draft cleared. |
| `ignores_empty_and_whitespace_submissions` | Empty Send and whitespace-only Enter add no message. |
| `enter_submits_and_keeps_prior_messages` | Enter submits; two messages retained in order. |
| `tab_moves_focus_between_controls` | Clicking the input focuses it; Tab moves focus away. |
| `settings_switch_toggles_dark_mode` | Nav switches to Settings; switch flips `dark_mode` and global `ThemeMode::Dark`. |
| `about_dialog_opens_and_escape_dismisses_it` | `About…` opens a `dialog`; `Escape` dismisses it. |
| `narrow_window_keeps_the_primary_controls_present` | At 720×520 the input, Send, and Settings nav remain present and inside the viewport. |
| `status_exposes_an_accessible_name` | Status region has `Role::Status` and label `No messages yet`. |

### Real Windows window (GPUI Kit driver, `GPUI_KIT_DRIVER=stdin`, `GPUI_KIT_DRIVER_SIZE=1000x700`)

Driven `openagent-native.exe` in a real Windows window; observed JSON replies:

- `windows` → `{"id":4294967297,"width":1000.0,"height":700.0,"visible":true}` — real window opened.
- `find label:Send` / `find label:Chat` / `find label:Settings` / `find label:Message` → each `count:1` with bounds — accessible names resolved.
- `click label:Message` → `key h e l l o` → `click label:Send` → `find label:'1 message(s) sent'` → `count:1`, `role:"status"` — keyboard input + submit worked.
- `click label:Settings` → `find label:'Dark mode'` → `click label:'Dark mode'` → `find role:switch` → `checked:true`, `focused:true` — switch toggled and held focus.
- `appearance light` / `appearance dark` → `{"ok":true,"appearance":"light"}` / `"dark"`.
- `resize 760 560` → `{"ok":true,"width":760.0,"height":560.0}`.
- `click label:'About…'` → `find role:dialog` → `count:1`, `role:"dialog"`, `label:"About OpenAgent"`; `key escape` → `find role:dialog` → `count:0` — overlay opened and dismissed.
- `screenshot` → `docs/gpui-migration/evidence/phase-2-native-window.png` (`1250×875` at scale `1.25`; dark theme, Settings selected, switch checked, About button visible).
- `quit` → clean exit (`DRIVER_EXIT=0`).

**No WebView2, Tauri, or JS renderer involved:** the binary links only `gpui-kit` (and its transitive GPUI crates); `cargo metadata` confirms no `tauri`, `wry`, `tao`, or `webview2-com` direct dependency.

---

## 6. Design & Coding Checklist Review

- **Task clear?** Yes — Chat is the default view with a visible input and Send; Settings holds Appearance and About.
- **Actions keep their promise?** Send submits non-empty text and clears the draft; empty/whitespace is ignored; the switch toggles theme; About opens a dismissible dialog.
- **Hierarchy restrained?** One title, one nav row, one status line, one primary surface; no decorative color or badges.
- **Structure exact?** Shared `p_4` inset, `gap_3` rhythm, `h_flex` header with `justify_between`; controls align on one spine.
- **Component system followed?** `Button`, `Input`, `Switch`, `Dialog`, `Icon` from `gpui_kit::component`; theme tokens only; no raw colors or pixel nudges.
- **Usable in every state?** Empty transcript state, focus-visible via component defaults, 720×520 minimum verified, Escape dismissal verified.
- **Tested in a real window?** Yes — driver run + screenshot above.
- **Known limitation (not a Phase 2 blocker):** the driver's `screenshot` works on Windows via the offscreen path in this build; live UIA screen-reader speech and `200%` text scaling remain Phase 7 verification items, not Phase 2 acceptance criteria.

---

## 7. Remaining Issues, Rollback & Next Eligible Phase

- **Remaining issues:** None blocking Phase 2. Phase 0 `OPEN` items remain `OPEN` under the limited deferral. Remote GitHub Actions run of the updated `ci.yml` native job is pending push (local equivalent commands all pass).
- **Safe Rollback:** Delete `apps/desktop/native/` and revert the Phase 2 append in `docs/architecture-coverage.md` plus `docs/gpui-migration/phase-2-report.md` and `docs/gpui-migration/evidence/phase-2-native-window.png`. No legacy, sidecar, AI SDK, or script files were modified, so no other rollback is needed. Do **not** run `git reset`/`git clean` — pre-existing uncommitted user changes must be preserved.
- **Next Eligible Phase:** **Phase 3 — Rust host, vault, Bun lifecycle** (`apps/desktop/native` sidecar supervision, vault, keychain continuity, authenticated health). **NOT started automatically.** Prerequisites: Phase 2 `PASS` (met); Phase 3 requires reading the Phase 2 report, `src-tauri/src/{lib,commands,supervisor,state,token,vault,keychain,browser,error}.rs`, and the `rust-concurrency`/`rust-http-client`/`rust-api-design` skills.
