# OpenAgent Desktop

Native Windows desktop client for OpenAgent, built in Rust on [GPUI Kit](https://crates.io/crates/gpui-kit) (`gpui-kit = "=1.0.0"`). It is the only desktop application in the repository since the Phase 9 cutover; the earlier React/Astryx/Vite/Tauri stack and its `src/`, `src-tauri/`, `test/` trees were removed.

## Using the workspace

The sidebar collapses to icons when space is limited. On wide windows, use the panel toggle beside OpenAgent to collapse or expand it. New chat clears the current conversation and draft. The app holds one conversation at a time.

Open **Models & providers** to choose a provider. Connect opens the form in **Connections**, where you can also manage existing connections and models. The composer holds model selection and Send/Stop. Every message runs through the agent lifecycle, so the assistant can answer directly or use tools when needed. Press Ctrl+/ to open model selection.

Open **Settings** with Ctrl+, to change appearance, check runtime health or review shortcuts. Escape dismisses the top dialog. Your conversation and draft stay in place while Settings is open.

## What the desktop owns

- `src/platform/host.rs` — `HostRuntime`, composing the loopback vault bridge, the supervised Bun sidecar connection, preferences, OS keychain access, and the validated URL opener.
- `src/platform/sidecar.rs` — `SidecarSupervisor` child-process lifecycle, readiness probing, health polling, backoff, and shutdown of the `apps/sidecar` Bun runtime.
- `src/platform/secrets/keychain.rs` — Windows Credential Manager persistence under service `dev.openagent.desktop` (account `provider:<providerId>`). Credentials never appear in UI state, preferences, or logs.
- `src/platform/secrets/vault.rs` — loopback HTTP vault bridge handing resolved credentials to the sidecar per session.
- `src/platform/browser.rs` — `https:`-only `ExternalUrlOpener`.
- `src/platform/secrets/` — `keychain.rs` (OS keychain), `vault.rs` (vault bridge), `token.rs` (session secrets).
- `src/platform/gateway/` — managed Bifrost gateway supervision, artifact verification, container ownership, and credentials.
- `src/transport/` — authenticated loopback HTTP/SSE client for the sidecar.
- `src/features/` — Conversation, Models & Providers, Settings and Connections views (GPUI Kit components only).
- `assets/` — app icon (`icons/icon.ico`, embedded by `build.rs`), brand mark, 23 provider SVGs, and `LICENSE.txt`.

Nothing under `apps/desktop` imports `@openagent/ai`, speaks provider HTTP, or runs container/sandbox logic; that stays in `apps/sidecar`. See [AGENTS.md](AGENTS.md) for the normative GPUI Kit/Rust guide reading list and [docs/frontend-architecture.md](../../docs/frontend-architecture.md) for the layer catalog.

## Build and run

Run from the repository root:

```powershell
cargo build  --manifest-path apps/desktop/native/Cargo.toml --locked
cargo run    --manifest-path apps/desktop/native/Cargo.toml --locked
cargo build  --manifest-path apps/desktop/native/Cargo.toml --locked --release
```

Building requires a Bun install for the sidecar (the release folder ships `sidecar/main.js`). The app locates the sidecar through `OPENAGENT_SIDECAR_ENTRY` or the packaged layout.

## Package for Windows

```powershell
bun run desktop:package
```

This runs `scripts/package-native-windows.ts` and writes a self-contained folder to `dist/native-windows/`:

- `openagent-native.exe` (release binary with embedded icon and version resource)
- `sidecar/main.js` (bundled Bun sidecar)
- `LAUNCH.txt` (upgrade/rollback/log guidance)

The release folder is whole-folder relocatable and independent of the working directory.

## Tests and gates

```powershell
cargo fmt    --manifest-path apps/desktop/native/Cargo.toml --all -- --check
cargo check  --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets
cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings
cargo test   --manifest-path apps/desktop/native/Cargo.toml --locked
bun run lint
bun run check:arch
```

Real Windows runtime evidence (fresh profile, existing profile, rollback drill, UIA activation) is produced by `docs/gpui-migration/evidence/run-phase-8-rehearsal.py`; the latest recorded run is `docs/gpui-migration/phase-8-report.md`.

## Historical records

`specs/003` through `specs/014`, `apps/desktop/specs/010-architecture-boundaries/`, and `docs/gpui-migration/phase-0..8-report.md` describe the retired legacy desktop or the migration phases that led here. They are kept for audit history and must not be used to re-introduce React, Astryx, Tauri, or WebView2 code.
