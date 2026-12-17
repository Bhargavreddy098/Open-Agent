# AGENTS.md

Project-specific guidance for AI coding agents working under `apps/desktop`.

## Desktop scope (sole desktop since Phase 9)

- **`apps/desktop/native/`** is the only desktop application: a Rust + GPUI Kit crate (`Cargo.toml`, `src/`, `assets/`, `tests/`).
- The legacy React/Astryx/Vite/Tauri desktop (`src/`, `src-tauri/`) was deleted in Phase 9. Its specifications remain under `specs/` and `apps/desktop/specs/` as historical records — never implement against them.
- Retained static assets live in `apps/desktop/native/assets/` (`icons/icon.ico`, `openagent-mark.svg`, `providers/*.svg`, `LICENSE.txt`) and are embedded through `build.rs` and `src/platform/assets.rs`.
- Never place web files, React/Astryx code, Tauri crates, or standalone `gpui-component` dependencies in `apps/desktop/native/`.

## Process & Security Boundaries

- **Zero `@openagent/ai` Imports in the desktop**: Never import `@openagent/ai` (or `@openagent/ai/*`) from the desktop (enforced by `scripts/architecture/check.ts` `DEP-DENY-10` and the native crate boundary rules).
- **Zero Raw Secret Retention**: Never persist, cache, log, or display raw API keys, OAuth access/refresh tokens, or `clientSecret` values in UI state, preferences, or logs. The OS keychain service `dev.openagent.desktop` (account `provider:<providerId>`) stays the sole credential store, reached only through `src/platform/secrets/keychain.rs`.
- **Host Authority**: The desktop talks to `@openagent/ai` exclusively through the authenticated Bun sidecar (`apps/sidecar`) over the loopback HTTP/SSE transport, composed by `src/platform/host.rs` (vault bridge + `SidecarSupervisor`). External links launch only through the `https:`-validated `ExternalUrlOpener` in `src/platform/browser.rs`.

## Mandatory GPUI Kit & Rust Rules (`apps/desktop/native`)

1. **Read Normative Guides in Full Before Any Edit**:
   - Design Guides: `../../.agents/skills/gpui-kit-design-guides/SKILL.md` and `../../.agents/skills/gpui-kit-design-guides/references/design-guides.md` (mandatory before any visible UI, layout, spacing, color, interaction, overlay, or copy decision).
   - Coding Guides & Conventions: `../../.agents/skills/gpui-kit/SKILL.md`, `../../.agents/skills/gpui-kit/references/coding-guides.md`, `../../.agents/skills/gpui-kit/references/conventions.md`, `../../.agents/skills/gpui-kit/references/recipes.md`, `../../.agents/skills/gpui-kit/references/usage.md`, and relevant topic files under `../../.agents/skills/gpui-kit/references/gpui/` (`action.md`, `async.md`, `context.md`, `element.md`, `entity.md`, `event.md`, `focus-handle.md`, `global.md`, `layout-style.md`, `element-id.md`, `test.md`).
   - Rust Skills: `../../.agents/skills/rust-module-layout/SKILL.md`, `../../.agents/skills/rust-style-clippy/SKILL.md`, `../../.agents/skills/rust-testing/SKILL.md`, `../../.agents/skills/rust-code-review/SKILL.md`, plus `rust-cargo-build`, `rust-dependencies`, `rust-stable`, `rust-concurrency`, `rust-http-client`, `rust-api-design`, `rust-performance`, `rust-documentation`, and `rust-workspace`.
2. **Single UI Dependency & Forbidden Crates/Files**:
   - Depend on `gpui-kit` alone for UI (`use gpui_kit::*;`, `gpui_kit::component`, `gpui_kit::base`, `gpui_kit::assets`, `gpui_kit::platform`). Never declare standalone `gpui-component`, `gpui`, `gpui-base`, `tauri`, `wry`, `tao`, `webview2-com`, `iced`, `egui`, `slint`, `dioxus`, or `reqwest`/`hyper`/`bollard` in `apps/desktop/native/Cargo.toml`.
   - Zero web frontend files (`.ts`, `.tsx`, `.js`, `.jsx`, `.html`, `.css`, `package.json`) may exist under `apps/desktop/native/`.
3. **Architecture, Security & Verification**:
   - Keep capability-based modules (`contracts/`, `transport/`, `platform/`, `features/*/`, `app.rs`, `main.rs`) with acyclic downward dependencies (`contracts` leaf; `transport`/`platform` -> `contracts`; `features` -> `contracts`/`transport`/`platform`; `app` -> `features`), zero `.unwrap()`/`.expect()`/`panic!` in production paths, preserved `dev.openagent.desktop` keychain + `https:`-only URL opener, and zero secrets in UI state/logs/prefs.
   - Verify with `bun run lint`, `bun run check:skills`, `bun run check:arch`, `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --all -- --check`, `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings`, `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked`, design/coding checklists, and real Windows window + UIA verification.
4. **Official Component Policy**: Every user-facing surface uses the official GPUI Kit component for its job (`gpui_kit::component`: `Message`/`Bubble`, `Attachment`, `Marker`, `Alert`, `Collapsible`, `GroupBox`, `DescriptionList`, `HoverCard`, `Avatar`, `Tag`, `Skeleton`, `Empty`, `Form`/`Field`, `RadioGroup`, `Select`, `Kbd`, `StatusBar`, `Button`, `Input`, `Textarea`, `Popover`, `Clipboard`, `TextView`, `MessageScroller`, `Sidebar`, etc.). Raw `div`/`h_flex`/`v_flex` are structural only; never recreate an interactive control or a component's visual imitation. The authoritative inventory and documented exceptions live in `docs/gpui-migration/component-matrix.md`, enforced by `ARCH-NATIVE-COMPONENT-POLICY` in `scripts/architecture/rules.ts`.
5. **Release Packaging** `bun run desktop:package` rebuilds `dist/native-windows/` (`openagent-native.exe`, `sidecar/main.js`, `LAUNCH.txt`) via `scripts/package-native-windows.ts`. Re-run the Phase 8 rehearsal (`python docs/gpui-migration/evidence/run-phase-8-rehearsal.py`) after any release-affecting change.

## Accessibility, Performance & Evidence Standards

1. **Accessibility by Default (WCAG 2.2 AA)**: Target `>= 4.5:1` text contrast, `>= 3:1` UI boundaries and non-overlapping focus-visible outlines, non-color status cues, keyboard-only operation, `200%` text scale without clipping, and reduced-motion handling. Every interactive element must expose its click action through the accessibility tree (a GPUI element only advertises `Action::Click` when it has its own listener — see `src/features/chat/chat_view.rs`).
2. **Performance & Rendering Stability**: Prevent avoidable layout shifts, unnecessary remounts, duplicate requests, leaked subscriptions/timers, and unexpected scroll jumps. Keep technical blocks bounded and scrollable, animate only `transform` and `opacity`, and pause off-screen loops.
3. **Actual Desktop Runtime & Evidence-Based Verification**: Unit tests and UIA scripts are necessary but not sufficient. Verify delivered desktop changes in the real Windows runtime: build with `cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --release`, stage via `bun run scripts/package-native-windows.ts --skip-build`, and drive the window (see `docs/gpui-migration/evidence/uia-driver.ps1` and `run-phase-8-rehearsal.py`). Record exact revision, command, scope, and any environmental blockers as open items.
4. **Feature Modules & Responsibility Boundaries (Core VIII)**: Colocate feature code under `src/features/<feature>/` with an explicit `mod.rs` surface; keep contracts/schemas, pure session/state logic, and views cleanly organized without unnecessary micro-file splitting, and never deep-import another module's internals.
5. **Human-Style Rust Standard (Mandatory & Strict)**: Follow the `Mandatory Human-Style Coding Standard` in the root `AGENTS.md`: short flat functions, descriptive names, early-return `if` guards, `match` over sprawling `if / else if` chains, no nested ternaries, explicit error handling over `.unwrap()`/`.expect()`, and comments only for non-obvious *why*. Add a regression test with every behavioral fix.
