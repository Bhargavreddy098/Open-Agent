# Desktop Workbench & Tauri Shell

Verifies the React 19 + Astryx presentation workbench (`apps/desktop`) across Chat and Settings views, offline test isolation, Vite/StyleX production bundling, live browser preview safety, and Rust Tauri v2 shell gates (`apps/desktop/src-tauri`).

## Sub-features

- `workbench-geometry` enforces exclusive single-`main` Chat (`232px` sidebar, `48px` top bar, `<=768px` column) and Settings (`220px` rail + `<=640px` form with `Selector` dropdown) layouts without horizontal overflow or shadows.
- `astryx-exclusive-ui` ensures zero raw `<button>`, `<input>`, `<textarea>`, `<select>`, `<dialog>`, competing UI libraries, or `@openagent/ai` imports inside `apps/desktop/src`.
- `browser-preview-safety` renders a read-only `Browser preview` notice when outside Tauri (`__TAURI_INTERNALS__` absent) with disabled composer/native actions and zero network/IPC calls.
- `tauri-shell-safety` verifies Rust supervisor backoff/restart/token rotation, HTTPS-only `open_external_url`, `VaultServer` auth/CRUD, least-privilege capabilities, and zero `.unwrap()`/`.expect()`/`panic!` in production paths.

## How to get to it (user POV)

- Desktop users open the app in Chat view and toggle Settings via the footer `Settings` button (`Ctrl+,` / `⌘,`) or `Back to Chat` (`Esc`).
- Developers preview UI changes in a browser via `vite dev` (`Browser preview` mode).

## Driving it with Bun, Vite, Browser & Cargo

Preconditions:

- Dependencies installed at repo root; Rust/Cargo installed for `src-tauri` gates.

- **Run Astryx & boundary lint.** Run `bun run lint`. Exit code `0` confirms all Astryx and `@openagent/ai` isolation rules across `102+` files.
- **Run Desktop offline suite (preload required).** Run `bun run --cwd apps/desktop test`. Observe all 4 test files (`chat-session`, `chat-streaming`, `provider-ui`, `workbench-layout`) pass (`26 pass, 0 fail`).
- **Build production bundle.** Run `bun run --cwd apps/desktop build`. Observe clean Vite build producing `dist/index.html` and hashed CSS/JS assets.
- **Drive live browser preview.** Start `bun run --cwd apps/desktop dev -- --port 5173 --host 127.0.0.1 --strictPort`, open `http://127.0.0.1:5173/` in browser automation, verify `Chat` (`Browser preview` banner, `Set up a provider >`, disabled composer) -> click `Set up a provider` -> switch `Provider` selector (`OpenAI` -> `Anthropic`) -> visit `Plugins` & `Sidecar` tabs -> click `Back to Chat`. Confirm `1` `<main>`, zero horizontal overflow at `1280x720` and `1440x900`, zero console errors, and zero page errors; then stop the Vite dev server process.
- **Run Rust/Tauri quality gates.** Run:
  - `cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check`
  - `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings`
  - `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml`

## Gotchas

- Never run `bun test` from the repository root expecting `apps/desktop/test/*` preload (`apps/desktop/bunfig.toml` only activates when cwd is `apps/desktop`).
- Plain browser preview (`vite dev`) ignores live IPC/sidecar traffic by design; full Tauri IPC + keychain behavior is proved via `cargo test` (`lifecycle`, `provider_vault_ipc`), not browser preview.
- Default Vite dev server requests `/favicon.ico` and receives a benign browser 404; check that zero app/API requests fail with `>= 400`.
